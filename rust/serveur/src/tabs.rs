use crate::app::*;
use gpui::{App, Div, Entity, PathPromptOptions, Role, SharedString, div, prelude::*, px, rgb};
use lc_gestion::backups::bytes;
use lc_gestion::manage::{Act, Field, FieldKind, FileEntry, Players};
use lc_gestion::manager::{Manager, View};
use lc_gestion::model::{NetworkMode, ScheduleTask, Status, TaskKind};
use lc_gestion::text::{Error, Result};
use lc_gestion::versions::{self, VersionOption};
use lc_interface::editor::{Editor, EditorEvent};
use lc_interface::i18n::{date_time, t, tf};
use lc_interface::input::TextInput;
use lc_interface::widgets::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn valid_name(n: &str) -> bool {
    (3..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub struct People {
    list: Option<Players>,
    name: Input,
    reason: Input,
}

impl People {
    pub fn new(cx: &mut Cx) -> Self {
        Self { list: None, name: input("pseudo", "", 16, cx), reason: input("raison", "", 100, cx) }
    }
}

#[derive(Default)]
pub struct Files {
    dir: String,
    list: Option<Result<Vec<FileEntry>>>,
    pub open: Option<OpenFile>,
}

pub struct OpenFile {
    rel: String,
    editor: Entity<Editor>,
    original: String,
    editable: bool,
}

impl Files {
    pub fn dirty(&self, cx: &App) -> bool {
        self.open.as_ref().is_some_and(|o| o.editable && o.editor.read(cx).text() != o.original)
    }
}

pub struct Fields {
    list: Vec<(&'static Field, String)>,
    picked: HashMap<&'static str, String>,
    typed: HashMap<&'static str, Input>,
    loaded: bool,
    port: Input,
}

impl Fields {
    pub fn new(v: &View, cx: &mut Cx) -> Self {
        Self { list: vec![], picked: HashMap::new(), typed: HashMap::new(), loaded: false, port: input("port", &v.cfg.port.to_string(), 5, cx) }
    }
    fn value(&self, f: &Field, saved: &str, cx: &App) -> String {
        self.typed.get(f.key).map(|i| i.read(cx).text().to_owned()).or_else(|| self.picked.get(f.key).cloned()).unwrap_or_else(|| saved.into())
    }
    fn changes(&self, cx: &App) -> Vec<(String, String)> {
        self.list.iter().map(|(f, old)| (f.key.to_owned(), self.value(f, old, cx), old)).filter(|(_, v, old)| v != *old).map(|(k, v, _)| (k, v)).collect()
    }
    pub fn dirty(&self, cx: &App) -> bool {
        !self.changes(cx).is_empty()
    }
}

pub struct Plan {
    tasks: Vec<(ScheduleTask, Input)>,
}

impl Plan {
    pub fn new(v: &View, cx: &mut Cx) -> Self {
        Self { tasks: v.cfg.schedule.iter().map(|k| (k.clone(), input("heure", &k.time, 5, cx))).collect() }
    }
    fn now(&self, cx: &App) -> Vec<ScheduleTask> {
        self.tasks.iter().map(|(k, i)| ScheduleTask { time: i.read(cx).text().trim().into(), ..k.clone() }).collect()
    }
    pub fn dirty(&self, v: &View, cx: &App) -> bool {
        let key = |l: &[ScheduleTask]| l.iter().map(|k| (k.kind == TaskKind::Restart, k.days.clone(), k.time.clone(), k.enabled)).collect::<Vec<_>>();
        key(&self.now(cx)) != key(&v.cfg.schedule)
    }
}

pub struct Upkeep {
    name: Input,
    copy: Input,
    pub ram: u64,
    versions: Vec<VersionOption>,
    at: usize,
}

impl Upkeep {
    pub fn new(v: &View, cx: &mut Cx) -> Self {
        let copy: String = tf("{0} (copie)", &[&v.cfg.name]).chars().take(40).collect();
        Self { name: input("nom", &v.cfg.name, 40, cx), copy: input("copie", &copy, 40, cx), ram: v.cfg.ram_mb.div_ceil(1024), versions: vec![], at: 0 }
    }
}

pub fn max_ram_gb() -> u64 {
    (Manager::ram_limits().1 / 1024).max(1)
}

pub fn choose(folder: bool, cx: &mut Cx, then: impl FnOnce(&mut Server, PathBuf, &mut Cx) + 'static) {
    let ask = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(p))) = ask.await else { return };
        let Some(p) = p.into_iter().next() else { return };
        let _ = this.update(cx, |me, cx| then(me, p, cx));
    })
    .detach();
}

fn icon(file: &Path) -> Result<Vec<u8>> {
    let bad = |h: &str| Error::new(t("Image illisible."), t(h));
    if std::fs::metadata(file)?.len() > 10 << 20 { return Err(bad("Choisis une image PNG ou JPEG.")); }
    let mut r = image::ImageReader::open(file)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8192), Some(8192));
    r.limits(limits);
    let img = r.decode().map_err(|_| bad("Choisis une image PNG ou JPEG."))?.resize_to_fill(64, 64, image::imageops::FilterType::Lanczos3);
    let mut out = std::io::Cursor::new(vec![]);
    img.to_rgba8().write_to(&mut out, image::ImageFormat::Png).map_err(Error::technical)?;
    Ok(out.into_inner())
}

impl Server {
    pub fn load_people(&mut self, cx: &mut Cx) {
        let (m, id) = (self.core.m.clone(), self.id());
        self.read(cx, async move { m.players(&id) }, |me, r, cx| match r { Ok(l) => if let Some(p) = &mut me.panel { p.people.list = Some(l) }, Err(e) => me.fail(e, cx) });
    }

    fn player(&mut self, act: Act, name: &str, ok: SharedString, cx: &mut Cx) {
        let (m, id, name) = (self.core.m.clone(), self.id(), name.to_owned());
        let field = self.p().people.reason.clone();
        let reason = field.read(cx).text().to_owned();
        self.act(cx, ok, async move { m.player(&id, act, &name, &reason).await });
        field.update(cx, |i, cx| i.set_text("", cx));
    }

    pub fn people(&self, v: &View, wide: bool, cx: &mut Cx) -> Div {
        let Some(p) = self.panel.as_ref().map(|p| &p.people) else { return div() };
        let on = v.status == Status::Running;
        let busy = self.working(&v.cfg.id);
        let name = p.name.read(cx).text().trim().to_owned();
        let ok = valid_name(&name) && !busy;
        let l = p.list.clone().unwrap_or_default();
        let act = |id: &'static str, label: &str, kind: Kind, on: bool, act: Act, said: SharedString, cx: &mut Cx| { let n = name.clone(); self.btn(id, t(label), kind, on, cx, move |me, _, cx| me.player(act, &n, said.clone(), cx)) };
        let n = name.clone();
        let form = card().child(heading("t-joueur", t("Action sur un joueur")).mb(px(8.)))
            .child(row().child(grow().child(self.show(&p.name, t("Pseudo Minecraft (ex : Steve)"), t("Pseudo Minecraft (ex : Steve)"), cx))).child(grow().child(self.show(&p.reason, t("Raison (kick / ban, facultatif)"), t("Raison (kick / ban, facultatif)"), cx))))
            .when(!name.is_empty() && !valid_name(&name), |d| d.child(hint(t("Un pseudo fait 3 à 16 caractères : lettres, chiffres et « _ ».")).mt(px(4.)).text_color(rgb(red()))))
            .child(row().flex_wrap().mt(px(10.))
                .child(act("ajouter", "Ajouter à la whitelist", Kind::Primary, ok, Act::Allow, tf(if on { "{0} ajouté à la whitelist." } else { "{0} sera ajouté à la whitelist au prochain démarrage." }, &[&name]), cx))
                .child(act("expulser", "Expulser (kick)", Kind::Plain, ok && on, Act::Kick, tf("{0} expulsé.", &[&name]), cx))
                .child(act("bannir", "Bannir", Kind::Danger, ok && on, Act::Ban, tf("{0} banni.", &[&name]), cx))
                .child(self.btn("operateur", t("Rendre opérateur…"), Kind::Plain, ok && on, cx, move |me, w, cx| {
                    let who = n.clone();
                    me.ask(Ask::new(tf("Rendre {0} opérateur ?", &[&n]), t("Rendre opérateur"), move |me, _, _, cx| me.player(Act::Op, &who, tf("{0} est maintenant opérateur.", &[&who]), cx)).danger()
                        .say(Look::Normal, t("Un opérateur peut tout faire sur le serveur : se donner des objets, changer le mode de jeu, bannir des joueurs, arrêter le serveur. Ne le donne qu'à une personne de totale confiance.")), w, cx);
                })));
        let list = |id: &'static str, head: SharedString, names: Vec<(String, SharedString)>, empty: SharedString, label: &str, act: Act, said: &'static str, cx: &mut Cx| {
            card().child(heading(id, head).mb(px(8.))).when(names.is_empty(), |d| d.child(hint(empty))).children(names.into_iter().enumerate().map(|(i, (n, shown))| {
                row().py(px(4.)).child(grow().truncate().child(shown)).child(self.btn((id, i), t(label), Kind::Plain, !busy, cx, move |me, _, cx| me.player(act, &n, tf(said, &[&n]), cx)))
            }))
        };
        let plain = |l: &[String]| l.iter().map(|n| (n.clone(), SharedString::from(n.clone()))).collect::<Vec<_>>();
        let mut allowed = plain(&l.allowed);
        allowed.extend(l.pending.iter().map(|n| (n.clone(), tf("{0} (au prochain démarrage)", &[n]))));
        let wait = if l.pending.is_empty() { SharedString::default() } else { tf(" + {0} en attente", &[&l.pending.len().to_string()]) };
        let online = list("t-connectes", tf("Connectés ({0})", &[&l.online.len().to_string()]), plain(&l.online), if on { t("Personne pour l'instant.") } else { t("Serveur éteint.") }, "Kick", Act::Kick, "{0} expulsé.", cx);
        let allow = list("t-whitelist", format!("Whitelist ({}){wait}", l.allowed.len()).into(), allowed, if v.whitelist { t("Vide : personne ne peut entrer.") } else { t("Vide (whitelist désactivée).") }, "Retirer", Act::Disallow, "{0} retiré de la whitelist.", cx);
        let ops = list("t-ops", tf("Opérateurs ({0})", &[&l.ops.len().to_string()]), plain(&l.ops), t("Personne (recommandé)."), "Retirer", Act::Deop, "{0} n'est plus opérateur.", cx);
        let bans = l.banned.iter().map(|(n, why)| (n.clone(), if why.is_empty() { n.clone().into() } else { format!("{n} · {why}").into() })).collect();
        let bans = list("t-bannis", tf("Bannis ({0})", &[&l.banned.len().to_string()]), bans, t("Personne."), "Débannir", Act::Pardon, "{0} débanni.", cx)
            .when(v.cfg.network == NetworkMode::Playit, |d| d.child(hint(t("Mode playit : les bannissements se font par compte (pseudo), pas par adresse IP, car tous les joueurs passent par la même adresse."))));
        div().when(!on, |d| d.child(info().child(text(t("Serveur éteint : les joueurs ajoutés à la whitelist le seront automatiquement au prochain démarrage (le serveur retrouve alors leur compte Minecraft). Pour opérer, expulser ou bannir, démarre le serveur."))))).child(form).child(pair(wide, online, allow)).child(pair(wide, ops, bans))
    }

    pub fn load_files(&mut self, cx: &mut Cx) {
        let (m, id, dir) = (self.core.m.clone(), self.id(), self.p().files.dir.clone());
        let from = dir.clone();
        self.read(cx, async move { m.files(&id, &dir) }, move |me, r, _| if let Some(p) = me.panel.as_mut().filter(|p| p.files.dir == from) { p.files.list = Some(r) });
    }

    fn enter(&mut self, dir: String, cx: &mut Cx) {
        let f = &mut self.p().files;
        (f.dir, f.list) = (dir, None);
        self.load_files(cx);
    }

    fn open_file(&mut self, rel: String, editable: bool, cx: &mut Cx) {
        let (m, id, r) = (self.core.m.clone(), self.id(), rel.clone());
        self.read(cx, async move { m.read_file(&id, &r) }, move |me, r, cx| match r {
            Ok(content) => {
                let original = content.replace("\r\n", "\n");
                let editor = cx.new(|cx| Editor::new(&original, !editable, cx));
                cx.subscribe(&editor, |me: &mut Server, _, e: &EditorEvent, cx| match e { EditorEvent::Changed => cx.notify(), EditorEvent::Save => me.save_file(cx) }).detach();
                if let Some(p) = &mut me.panel { p.files.open = Some(OpenFile { rel, editor, original, editable }); }
            }
            Err(e) => me.fail(e, cx),
        });
    }

    fn save_file(&mut self, cx: &mut Cx) {
        if !self.panel.as_ref().is_some_and(|p| p.files.dirty(cx)) { return; }
        let on = self.view().is_some_and(|v| v.alive);
        let Some(o) = &self.p().files.open else { return };
        let (rel, text) = (o.rel.clone(), o.editor.read(cx).text());
        let (m, id, now, saved) = (self.core.m.clone(), self.id(), text.clone(), rel.clone());
        let key = id.clone();
        self.run(&key, cx, async move { m.write_file(&id, &rel, text).await }, move |me, r, cx| match r {
            Ok(()) => {
                if let Some(o) = me.panel.as_mut().and_then(|p| p.files.open.as_mut()).filter(|o| o.rel == saved) { o.original = now; }
                me.toast(Tone::Good, t("Fichier enregistré."), if on { t("La plupart des réglages ne s'appliquent qu'au prochain redémarrage.") } else { SharedString::default() }, cx);
            }
            Err(e) => me.fail(e, cx),
        });
    }

    pub fn file_editor(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(o) = self.panel.as_ref().and_then(|p| p.files.open.as_ref()) else { return div() };
        let dirty = self.panel.as_ref().is_some_and(|p| p.files.dirty(cx));
        div().flex_1().min_h_0().px(px(22.)).pt(px(14.)).pb(px(18.)).flex().flex_col().gap(px(8.))
            .child(row().child(self.btn("retour", t("Retour"), Kind::Plain, true, cx, |me, _, cx| me.leave(cx, |me, cx| { me.p().files.open = None; me.load_files(cx); })))
                .child(grow().truncate().font_family(FONTS.2).text_size(px(13.)).child(o.rel.clone())).when(!o.editable, |d| d.child(tag("lecture", t("lecture seule"), Tone::Plain)))
                .when(o.editable, |d| d.child(self.btn("enregistrer", t("Enregistrer"), Kind::Primary, dirty && !self.working(&v.cfg.id), cx, |me, _, cx| me.save_file(cx)))))
            .child(div().flex_1().min_h_0().text_left().child(o.editor.clone()))
    }

    pub fn files(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(f) = self.panel.as_ref().map(|p| &p.files) else { return div() };
        let parts: Vec<&str> = f.dir.split('/').filter(|p| !p.is_empty()).collect();
        let dir = v.cfg.dir.clone();
        let mut path = vec![quiet("racine", v.cfg.name.clone(), v.cfg.name.clone()).on_click(cx.listener(|me, _, _, cx| me.enter(String::new(), cx))).into_any_element()];
        for (i, p) in parts.iter().enumerate() {
            let to = parts[..=i].join("/");
            path.push(div().text_color(rgb(soft())).child("/").into_any_element());
            path.push(quiet(("dossier", i), (*p).to_owned(), (*p).to_owned()).on_click(cx.listener(move |me, _, _, cx| me.enter(to.clone(), cx))).into_any_element());
        }
        let up = (!parts.is_empty()).then(|| parts[..parts.len() - 1].join("/"));
        let square = |c: u32| div().w(px(11.)).h(px(11.)).flex_none().rounded(px(4.)).bg(rgb(c));
        let entry = |id: usize, name: String, color: u32| line(id == 0).id(("fichier", id)).role(Role::Button).aria_label(name.clone()).child(square(color)).child(grow().truncate().child(name));
        let base = usize::from(up.is_some());
        let rows: Vec<_> = f.list.iter().flat_map(|r| r.as_ref().ok()).flatten().enumerate().map(|(i, e)| {
            let rel = if f.dir.is_empty() { e.name.clone() } else { format!("{}/{}", f.dir, e.name) };
            let (is_dir, editable) = (e.dir, e.editable);
            let d = entry(i + base, e.name.clone(), if e.dir { ORANGE } else if e.editable { LIVE } else { GREY }).child(col(90.).text_color(rgb(soft())).child(if e.dir { String::new() } else { bytes(e.size) }));
            if !(e.dir || e.viewable) { return d; }
            stop(d).cursor_pointer().hover(|s| s.bg(rgb(sand()))).focus_visible(|s| s.bg(rgb(sand_hi()))).on_click(cx.listener(move |me, _, _, cx| if is_dir { me.enter(rel.clone(), cx) } else { me.open_file(rel.clone(), editable, cx) }))
        }).collect();
        card().child(row().flex_wrap().mb(px(10.)).gap(px(4.)).children(path).child(grow()).child(self.btn("explorer", t("Ouvrir le dossier"), Kind::Plain, true, cx, move |_, _, cx| cx.open_with_system(&dir))))
            .map(|d| match &f.list { None => d.child(hint(t("Chargement…"))), Some(Err(e)) => d.child(problem("fichiers-erreur", e)), Some(Ok(_)) => d.child(head([grow().child(text(t("Nom"))), col(90.).child(text(t("Taille")))])) })
            .children(up.map(|to| stop(entry(0, "..".into(), ORANGE)).cursor_pointer().hover(|s| s.bg(rgb(sand()))).on_click(cx.listener(move |me, _, _, cx| me.enter(to.clone(), cx))))).children(rows)
    }

    pub fn load_fields(&mut self, cx: &mut Cx) {
        let (m, id) = (self.core.m.clone(), self.id());
        self.read(cx, async move { m.fields(&id) }, |me, r, cx| {
            let l = match r { Ok(l) => l, Err(e) => return me.fail(e, cx) };
            let Some(old) = me.panel.as_ref().map(|p| &p.fields) else { return };
            if old.loaded && old.dirty(cx) { return; }
            let typed = l.iter().filter_map(|(f, v)| match f.kind { FieldKind::Text(max) => Some((f.key, input(f.key, v, max, cx))), FieldKind::Int(..) => Some((f.key, input(f.key, v, 6, cx))), _ => None }).collect();
            let f = &mut me.p().fields;
            (f.list, f.typed, f.loaded) = (l, typed, true);
            f.picked.clear();
        });
    }

    pub fn fields(&self, v: &View, wide: bool, cx: &mut Cx) -> Div {
        let Some(f) = self.panel.as_ref().map(|p| &p.fields).filter(|f| f.loaded) else { return hint(t("Chargement…")) };
        let busy = self.working(&v.cfg.id);
        let on = v.status == Status::Running;
        let one = |i: usize, cx: &mut Cx| {
            let (x, saved) = &f.list[i];
            let key = x.key;
            let now = f.value(x, saved, cx);
            let d = match x.kind {
                FieldKind::Bool => div().mt(px(14.)).child(self.check(key, now == "true", true, t(x.label), cx, move |me, on, _, _| { me.p().fields.picked.insert(key, on.to_string()); })),
                FieldKind::Enum(o) => div().child(label(t(x.label))).child(self.select(key, t(x.label), o.iter().position(|(k, _)| *k == now).unwrap_or(0), o.iter().map(|(_, l)| (t(l), true)).collect(), true, cx, move |me, i, _, _| { me.p().fields.picked.insert(key, o[i].0.into()); })),
                _ => div().child(label(t(x.label))).children(f.typed.get(key).map(|i| self.show(i, t(x.label), "", cx))),
            };
            d.when(!x.help.is_empty(), |d| d.child(hint(t(x.help)).mt(px(2.))))
        };
        let half: Vec<Div> = (0..f.list.len()).map(|i| one(i, cx)).collect();
        let n = half.len().div_ceil(2);
        let mut half = half.into_iter();
        let (a, b) = (div().children(half.by_ref().take(n).collect::<Vec<_>>()), div().children(half.collect::<Vec<_>>()));
        let game = card().child(row().child(heading("t-jeu", t("Jeu (server.properties)")).flex_1()).child(self.btn("enregistrer", t("Enregistrer"), Kind::Primary, !busy && f.dirty(cx), cx, move |me, _, cx| {
                let (m, id, c) = (me.core.m.clone(), me.id(), me.p().fields.changes(cx));
                let key = id.clone();
                me.run(&key, cx, async move { m.set_fields(&id, c).await }, move |me, r, cx| match r {
                    Ok(()) => { if let Some(p) = &mut me.panel { p.fields.loaded = false; } me.done(if on { t("Réglages enregistrés : redémarre le serveur pour les appliquer.") } else { t("Réglages enregistrés.") }, cx); me.load_fields(cx) }
                    Err(e) => me.fail(e, cx),
                });
            })))
            .when(f.list.len() < 5, |d| d.child(info().mt(px(10.)).mb_0().child(text(t("Démarre le serveur une première fois : Minecraft génère alors tous ses réglages, qui apparaîtront ici."))))).child(pair(wide, a, b));
        let port = f.port.read(cx).text().parse::<u16>().ok();
        let ports = card().child(heading("t-port", t("Port")).mb(px(8.))).child(row().child(div().w(px(130.)).child(self.show(&f.port, t("Port"), "25565", cx))).child(self.btn("port-ok", t("Changer"), Kind::Plain, !busy && stopped(v) && port.is_some_and(|p| p >= 1024 && p != v.cfg.port), cx, move |me, _, cx| {
                let (m, id) = (me.core.m.clone(), me.id());
                if let Some(p) = port { me.act(cx, t("Port modifié."), async move { m.set_port(&id, p).await }) }
            }))).child(hint(t("Serveur arrêté uniquement. Si tu utilises playit, mets aussi à jour le port local de ton tunnel sur playit.gg. Avec le mode Local, Windows redemandera l'autorisation du pare-feu.")).mt(px(6.)));
        let has = v.cfg.dir.join("server-icon.png").is_file();
        let icons = card().child(heading("t-icone", t("Icône")).mb(px(8.))).child(hint(if has { t("Une icône est définie.") } else { t("Aucune icône.") }).mb(px(8.))).child(row().child(self.btn("icone", t("Choisir une image…"), Kind::Plain, !busy, cx, |_, _, cx| choose(false, cx, |me, p, cx| {
            let (m, id) = (me.core.m.clone(), me.id());
            me.act(cx, t("Icône modifiée (visible après redémarrage)."), async move { m.set_icon(&id, &icon(&p)?) });
        }))));
        let yes = |b: bool| if b { "true" } else { "false" };
        let listen = if v.cfg.network == NetworkMode::Lan { t("(toutes les cartes réseau)") } else { "127.0.0.1".into() };
        let locked: Vec<(&str, SharedString)> = vec![("Mode en ligne (comptes officiels)", "true".into()), ("RCON (contrôle à distance)", "false".into()), ("Query", "false".into()), ("Blocs de commande", "false".into()), ("Adresse d'écoute", listen), ("Port", v.cfg.port.to_string().into()), ("Whitelist", yes(v.whitelist).into()), ("Whitelist appliquée", yes(v.whitelist).into()), ("Gestion à distance (1.21.9+)", "false".into())];
        div().child(game).child(pair(wide, ports, icons)).child(card().child(heading("t-impose", t("Réglages de sécurité (imposés par l'application)")).mb(px(4.))).children(locked.into_iter().enumerate().map(|(i, (k, x))| line(i == 0).child(grow().child(text(t(k)))).child(div().font_family(FONTS.2).text_size(px(13.)).child(x)))))
    }

    pub fn load_plan(&mut self, cx: &mut Cx) {
        let Some(v) = self.view().cloned() else { return };
        if !self.p().plan.dirty(&v, cx) { let n = Plan::new(&v, cx); self.p().plan = n; }
    }

    pub fn plan(&self, v: &View, cx: &mut Cx) -> Div {
        const DAYS: [&str; 7] = ["Dim", "Lun", "Mar", "Mer", "Jeu", "Ven", "Sam"];
        let Some(p) = self.panel.as_ref().map(|p| &p.plan) else { return div() };
        let rows: Vec<_> = p.tasks.iter().enumerate().map(|(i, (k, time))| {
            let days: Vec<_> = DAYS.iter().enumerate().map(|(d, name)| { let d = d as u8; self.check(("jour", d as usize), k.days.contains(&d), true, t(name), cx, move |me, on, _, _| { let l = &mut me.p().plan.tasks[i].0.days; l.retain(|x| *x != d); if on { l.push(d); l.sort_unstable(); } }).flex_none().gap(px(4.)).text_size(px(12.5)) }).collect();
            let last = k.last_run.as_ref().map(|d| tf("Dernière fois : {0}, {1}", &[d, k.last_result.as_deref().unwrap_or("")]));
            line(i == 0).id(("tache", i)).flex_wrap()
                .child(self.check("active", k.enabled, true, t("Active"), cx, move |me, on, _, _| me.p().plan.tasks[i].0.enabled = on).flex_none())
                .child(div().w(px(170.)).child(self.select(format!("tache-{i}"), t("Type"), usize::from(k.kind == TaskKind::Backup), vec![(t("Redémarrage"), true), (t("Backup"), true)], true, cx, move |me, n, _, _| me.p().plan.tasks[i].0.kind = if n == 0 { TaskKind::Restart } else { TaskKind::Backup })))
                .child(div().w(px(80.)).child(self.show(time, t("Heure (HH:MM)"), "04:00", cx))).children(days).child(grow().children(last.map(hint)))
                .child(self.btn("supprimer", t("Supprimer"), Kind::Plain, true, cx, move |me, _, cx| { me.p().plan.tasks.remove(i); cx.notify(); }))
        }).collect();
        let add = |me: &mut Server, kind: TaskKind, at: &str, cx: &mut Cx| {
            let k = ScheduleTask { id: String::new(), kind, days: (0..7).collect(), time: at.into(), enabled: true, last_run: None, last_result: None };
            let i = input("heure", at, 5, cx);
            me.p().plan.tasks.push((k, i));
            cx.notify();
        };
        div().child(info().child(text(t("Les tâches s'exécutent uniquement quand l'application est ouverte. Avant un redémarrage programmé, les joueurs sont prévenus 60 secondes avant."))))
            .child(card().when(rows.is_empty(), |d| d.child(hint(t("Aucune tâche programmée.")))).children(rows).child(row().mt(px(10.))
                .child(self.btn("plus-backup", t("+ Backup quotidien"), Kind::Plain, true, cx, move |me, _, cx| add(me, TaskKind::Backup, "04:00", cx))).child(self.btn("plus-redemarrage", t("+ Redémarrage quotidien"), Kind::Plain, true, cx, move |me, _, cx| add(me, TaskKind::Restart, "05:00", cx)))
                .child(grow()).child(self.btn("enregistrer", t("Enregistrer"), Kind::Primary, !self.working(&v.cfg.id) && p.dirty(v, cx), cx, |me, _, cx| { let (m, id, l) = (me.core.m.clone(), me.id(), me.p().plan.now(cx)); me.act(cx, t("Planning enregistré."), async move { m.set_schedule(&id, l).await }) }))))
    }

    pub fn load_upkeep(&mut self, cx: &mut Cx) {
        let Some(v) = self.view().cloned() else { return };
        self.read(cx, versions::list_minecraft(v.cfg.kind), move |me, r, _| {
            let l: Vec<VersionOption> = r.unwrap_or_default().into_iter().filter(|o| o.stable).collect();
            let at = l.iter().position(|o| o.id == v.cfg.mc_version);
            if let Some(p) = &mut me.panel { p.upkeep.versions = l.into_iter().take(at.map_or(20, |i| i + 1)).collect(); p.upkeep.at = at.unwrap_or(0); }
        });
    }

    fn import(&mut self, pack: bool, cx: &mut Cx) {
        choose(false, cx, move |me, file, cx| {
            let (m, id) = (me.core.m.clone(), me.id());
            if pack { me.act(cx, t("Server pack importé. Regarde la console pour le détail."), async move { m.import_pack(&id, file).await.map(|_| ()) }) } else { me.act(cx, t("Map importée."), async move { m.import_map(&id, file).await }) }
        });
    }

    pub fn manage(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(p) = self.panel.as_ref().map(|p| &p.upkeep) else { return div() };
        let (busy, off) = (self.working(&v.cfg.id) || v.busy, stopped(v));
        let label_of = v.cfg.kind.label();
        let name = p.name.read(cx).text().trim().to_owned();
        let copy = p.copy.read(cx).text().trim().to_owned();
        let (ram, can_name, can_copy) = (p.ram, !name.is_empty() && name != v.cfg.name, !copy.is_empty());
        let rename = card().child(heading("t-nom", t("Renommer")).mb(px(8.))).child(row().child(grow().child(self.show(&p.name, t("Nom du serveur"), "", cx))).child(self.btn("renommer", t("Renommer"), Kind::Plain, !busy && can_name, cx, move |me, _, cx| { let (m, id, n) = (me.core.m.clone(), me.id(), name.clone()); me.act(cx, t("Serveur renommé."), async move { m.rename(&id, &n).await }) })));
        let memory = card().child(heading("t-ram", t("Mémoire (RAM)")).mb(px(8.))).child(row().gap(px(14.)).child(grow().child(self.slider("ram", t("Mémoire (RAM)"), ram, max_ram_gb(), cx, |me, n, _| me.p().upkeep.ram = n))).child(col(60.).font_weight(gpui::FontWeight::SEMIBOLD).child(format!("{ram} {}", t("Go"))))
            .child(self.btn("ram-ok", t("Appliquer"), Kind::Plain, !busy && ram * 1024 != v.cfg.ram_mb, cx, move |me, _, cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, t("RAM modifiée. Elle s'applique au prochain démarrage."), async move { m.set_ram(&id, ram * 1024).await }) })));
        let twin = card().child(heading("t-copie", t("Dupliquer")).mb(px(8.))).child(row().child(grow().child(self.show(&p.copy, t("Dupliquer"), "", cx))).child(self.btn("dupliquer", t("Dupliquer"), Kind::Plain, !busy && off && can_copy, cx, move |me, _, cx| {
            let (m, id, n) = (me.core.m.clone(), me.id(), copy.clone());
            let key = id.clone();
            me.run(&key, cx, async move { m.duplicate(&id, &n).await }, |me, r, cx| match r { Ok(new) => { me.done(t("Serveur dupliqué (avec son monde, sur un nouveau port)."), cx); me.list = me.core.m.list(); me.go(Page::Server(new), cx) } Err(e) => me.fail(e, cx) });
        }))).when(!off, |d| d.child(hint(t("Arrête le serveur pour le dupliquer")).mt(px(6.))));
        let same = p.versions.get(p.at).is_none_or(|o| o.id == v.cfg.mc_version);
        let to = p.versions.get(p.at).map_or(v.cfg.mc_version.clone(), |o| o.id.clone());
        let title_to = tf("Passer en {0} {1} ?", &[label_of, &to]);
        let options = p.versions.iter().map(|o| (format!("{}{}", o.id, if o.id == v.cfg.mc_version { t(" (actuelle)") } else { SharedString::default() }).into(), true)).collect();
        let kind = v.cfg.kind;
        let version = card().child(heading("t-version", t("Version de Minecraft")).mb(px(8.))).child(row().child(grow().child(self.select("version", t("Version de Minecraft"), p.at, options, true, cx, |me, i, _, _| me.p().upkeep.at = i))).child(self.btn("version-ok", if same { tf("Mettre à jour {0}", &[label_of]) } else { tf("Passer en {0}", &[&to]) }, Kind::Plain, !busy && off, cx, move |me, w, cx| {
                let to = to.clone();
                me.ask(Ask::new(title_to.clone(), t("Changer de version"), move |me, _, _, cx| { let (m, id, to) = (me.core.m.clone(), me.id(), to.clone()); me.act(cx, t("Version changée. Démarre le serveur pour vérifier."), async move { m.change_version(&id, kind, &to, None).await }) })
                    .say(Look::Normal, t("Les fichiers du serveur sont téléchargés depuis la source officielle (empreinte vérifiée). Le monde sera converti au premier démarrage.")), w, cx);
            }))).child(hint(tf("Impossible de revenir à une version plus ancienne. {0}", &[&if v.cfg.content_dir().is_some() { t("Vérifie que tes mods/plugins existent pour la nouvelle version.") } else { SharedString::default() }])).mt(px(6.)));
        let what = tf("Ce qui est copié : mods, config, plugins, kubejs, defaultconfigs, resourcepacks, scripts… Jamais copiés : scripts de lancement (.bat, .sh), exécutables, jars du serveur, server.properties, eula. Le pack doit correspondre au type et à la version de ce serveur ({0} {1}).", &[label_of, &v.cfg.mc_version]);
        let import = card().child(heading("t-import", t("Importer")).mb(px(8.))).child(hint(t("Serveur arrêté. Un backup complet est fait juste avant ; si l'import se passe mal, restaure « Avant import » dans l'onglet Monde. Les archives sont vérifiées (zip slip, zip bomb, liens) avant toute copie.")).mb(px(8.)))
            .child(row().flex_wrap().child(self.btn("map", t("Importer une map (.zip)…"), Kind::Plain, !busy && off, cx, |me, _, cx| me.import(false, cx))).child(self.btn("pack", t("Importer un server pack (.zip)…"), Kind::Plain, !busy && off, cx, move |me, w, cx| {
                me.ask(Ask::new(t("Importer un server pack ?"), t("Choisir le fichier…"), |me, _, _, cx| me.import(true, cx)).danger().say(Look::Strong, t("Un server pack contient des mods ou plugins : c'est du code qui s'exécutera sur ton PC avec tes droits."))
                    .say(Look::Normal, t("Importe uniquement un pack venant d'une source de confiance (par exemple la page officielle du modpack sur CurseForge ou Modrinth).")).say(Look::Muted, what.clone()), w, cx);
            })));
        let dir = v.cfg.dir.clone();
        let folder = card().child(heading("t-dossier", t("Dossier")).mb(px(8.))).child(row().child(grow().font_family(FONTS.2).text_size(px(12.5)).text_color(rgb(soft())).child(dir.display().to_string())).child(self.btn("ouvrir", t("Ouvrir le dossier"), Kind::Plain, true, cx, move |_, _, cx| cx.open_with_system(&dir))));
        let cage = card().child(heading("t-isolation", t("Isolation des mods et plugins")).mb(px(8.)))
            .child(self.check("isoler", !v.cfg.unconfined, !busy && off, t("Isoler les mods et plugins de mon PC (recommandé)"), cx, |me, on, w, cx| {
                let set = move |me: &mut Server, cx: &mut Cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, if on { t("Isolation activée.") } else { t("Isolation désactivée.") }, async move { m.set_confined(&id, on).await }) };
                if on { return set(me, cx); }
                me.ask(Ask::new(t("Désactiver l'isolation ?"), t("Désactiver"), move |me, _, _, cx| set(me, cx)).danger().say(Look::Strong, t("Les mods et plugins de ce serveur auront accès à tous tes fichiers et pourront lancer des programmes. Continue seulement si tu leur fais confiance.")), w, cx);
            }))
            .when(cfg!(windows), |d| d.child(self.check("isoler-fort", v.cfg.deeply(), !busy && off && !v.cfg.unconfined, t("Isolation poussée (facultatif, pour un serveur ouvert à des inconnus)"), cx, |me, on, _, cx| {
                let (m, id) = (me.core.m.clone(), me.id());
                me.act(cx, if on { t("Isolation poussée activée.") } else { t("Isolation poussée désactivée.") }, async move { m.set_deep(&id, on).await });
            }).mt(px(8.))).child(hint(t("Le serveur n'a plus accès à ton réseau local, aux autres programmes ni aux autres disques de ce PC. Il garde Internet. Le jeu en Wi-Fi local est coupé, et un plugin qui ouvre son propre port (carte web, chat vocal) ne marchera pas.")).mt(px(4.)).mb(px(8.))))
            .when(!v.cfg.deeply(), |d| d.child(hint(t("Un mod piégé ne peut pas ouvrir tes documents, tes mots de passe ou tes autres serveurs, ni lancer un programme. Il peut encore utiliser Internet et voir le nom des fichiers et dossiers placés à côté de ceux du serveur.")).mt(px(6.))))
            .when(cfg!(windows) && !v.cfg.deeply(), |d| d.child(hint(t("Sous Windows, les fichiers et dossiers partagés entre tous les comptes du PC, souvent ceux d'un second disque, restent accessibles.")).mt(px(4.))))
            .when(!off, |d| d.child(hint(t("Arrête le serveur pour changer ce réglage")).mt(px(6.))));
        let me_name = v.cfg.name.clone();
        let remove = card().bg(rgb(rose())).child(heading("t-supprimer", t("Supprimer le serveur")).mb(px(6.))).child(hint(t("Un backup complet est fait juste avant (et épinglé), puis le dossier part dans la corbeille de Windows. Les backups existants sont conservés.")).mb(px(10.)))
            .child(row().child(self.btn("supprimer", t("Supprimer…"), Kind::Danger, !busy && off, cx, move |me, w, cx| {
                let i = watch(cx.new(|cx| TextInput::new("confirmation", 0, "", cx).max(40).modal()), cx);
                i.update(cx, |i, _| i.labels(t("Pour confirmer, recopie le nom du serveur :"), me_name.clone().into()));
                let mut a = Ask::new(tf("Supprimer « {0} » ?", &[&me_name]), t("Faire le backup puis supprimer"), |me, _, _, cx| {
                    let (m, id) = (me.core.m.clone(), me.id());
                    let key = id.clone();
                    me.run(&key, cx, async move { m.remove(&id).await }, |me, r, cx| match r { Ok(()) => me.done(t("Serveur supprimé. Son dernier état est gardé dans les backups (épinglé)."), cx), Err(e) => me.fail(e, cx) });
                }).danger().say(Look::Normal, t("Pour confirmer, recopie le nom du serveur :"));
                a.text = Some((i, Some(me_name.clone())));
                me.ask(a, w, cx);
            }))).when(!off, |d| d.child(hint(t("Arrête le serveur pour le supprimer")).mt(px(6.))));
        div().child(rename).child(memory).child(twin).child(version).child(import).child(cage).child(folder).child(remove)
    }
}

pub fn when(iso: &str) -> SharedString {
    date_time(iso).into()
}

