//! Onglets Mods et Plugins : Modrinth, serveurs hybrides, passage d'un Vanilla à Paper.
use crate::app::*;
use gpui::{Div, SharedString, Window, div, prelude::*, px, rgb};
use lc_gestion::backups::bytes;
use lc_gestion::content::{self, Hit, Installed, Kind as What, Side};
use lc_gestion::hybrid::Offer;
use lc_gestion::manage::Plan;
use lc_gestion::manager::View;
use lc_gestion::model::{HybridKind, ServerType};
use lc_interface::i18n::{date_time, t, tf};
use lc_interface::input::InputEvent;
use lc_interface::widgets::*;

const PAGE: usize = 20;

pub struct Content {
    kind: What,
    installed: Option<Vec<Installed>>,
    query: Input,
    asked: String,
    hits: Vec<Hit>,
    total: Option<u64>,
    offset: usize,
    error: Option<SharedString>,
    offers: Option<Vec<Offer>>,
}

impl Content {
    pub fn new(v: &View, kind: What, cx: &mut Cx) -> Self {
        let kind = if v.cfg.kind.plugins() { What::Plugin } else { kind };
        let query = input("recherche", "", 100, cx);
        cx.subscribe(&query, |me: &mut Server, _, e: &InputEvent, cx| if matches!(e, InputEvent::Submit) { me.search(0, cx) }).detach();
        Self { kind, installed: None, query, asked: String::new(), hits: vec![], total: None, offset: 0, error: None, offers: None }
    }
}

pub fn hybrid_name(k: HybridKind) -> &'static str {
    lc_gestion::hybrid::name(k)
}

impl Server {
    fn kind_of_content(&self) -> Option<What> {
        self.panel.as_ref().map(|p| p.content.kind)
    }

    /// `updates` : interroge aussi Modrinth pour les nouvelles versions.
    pub fn load_content(&mut self, updates: bool, cx: &mut Cx) {
        let (m, id, kind) = (self.core.m.clone(), self.id(), self.kind_of_content());
        let Some(v) = self.view().cloned() else { return };
        if kind == Some(What::Plugin) && v.cfg.kind.mods() && v.cfg.hybrid.is_none() {
            let id = id.clone();
            return self.read(cx, async move { m.hybrid_offers(&id).await }, |me, r, cx| match r { Ok(o) => if let Some(p) = &mut me.panel { p.content.offers = Some(o) }, Err(e) => me.fail(e, cx) });
        }
        if v.cfg.content_dir().is_none() { return; }
        self.read(cx, async move { m.installed(&id, kind, updates).await }, |me, r, cx| match r { Ok(l) => if let Some(p) = &mut me.panel { p.content.installed = Some(l) }, Err(e) => me.fail(e, cx) });
    }

    pub fn search(&mut self, offset: usize, cx: &mut Cx) {
        let (m, id, kind) = (self.core.m.clone(), self.id(), self.kind_of_content());
        let Ok(target) = m.target(&id, kind) else { return };
        let Some(q) = self.panel.as_ref().map(|p| p.content.query.read(cx).text().trim().to_owned()) else { return };
        self.p().content.asked = q.clone();
        let sent = q.clone();
        self.run("recherche", cx, async move { content::search(&target, &q, offset).await }, move |me, r, _| {
            if me.id() != id { return; }
            let Some(c) = me.panel.as_mut().map(|p| &mut p.content).filter(|c| c.asked == sent) else { return };
            match r { Ok((h, n)) => (c.hits, c.total, c.offset, c.error) = (h, Some(n), offset, None), Err(e) => c.error = Some(e.message.into()) }
        });
    }

    fn ask_install(&mut self, project: String, word: &'static str, w: &mut Window, cx: &mut Cx) {
        let (m, id, kind) = (self.core.m.clone(), self.id(), self.kind_of_content());
        let handle = w.window_handle();
        let (key, from) = (id.clone(), id.clone());
        self.run(&key, cx, async move { m.plan(&id, &project, kind).await }, move |me, r, cx| match r {
            // La question porte sur le serveur d'où elle vient, jamais sur celui ouvert entre-temps.
            _ if me.id() != from => {}
            Ok(p) => { let a = me.install_question(&p, word, kind); cx.defer(move |cx| { let _ = handle.update(cx, |view, w, cx| if let Ok(me) = view.downcast::<Server>() { me.update(cx, |me, cx| me.ask(a, w, cx)) }); }) }
            Err(e) => me.fail(e, cx),
        });
    }

    fn install_question(&self, p: &Plan, word: &'static str, kind: Option<What>) -> Ask {
        let (c, title) = (&p.main, p.main.title.clone());
        let project = c.project.clone();
        let mut a = Ask::new(tf("Installer {0} ?", &[&c.title]), t("Installer"), move |me, _, _, cx| {
            let (m, id, project) = (me.core.m.clone(), me.id(), project.clone());
            me.act(cx, tf("{0} installé. Démarre le serveur pour l'utiliser.", &[&title]), async move { m.install_content(&id, &project, kind).await });
        })
        .say(Look::Warn, format!("{} {}", t("C'est du code qui va s'exécuter sur ton PC, avec tes droits."), tf("Installe uniquement des {0}s populaires et maintenus, que tu connais.", &[word])))
        .say(Look::Normal, format!("{} {}{}{}", t("Version"), c.version, if c.alpha { t(" (pas stable)") } else { SharedString::default() }, tf(", {0}. Empreinte SHA-512 vérifiée au téléchargement.", &[&bytes(c.size)])))
        .say(Look::Normal, match c.side {
            Side::Server => t("Serveur uniquement"),
            Side::Both => format!("{} : {}", t("À installer aussi chez les joueurs"), tf("Tes amis devront installer le même {0} dans leur jeu pour se connecter.", &[word])).into(),
            Side::Optional => t("Facultatif chez les joueurs"),
            Side::Unknown => t("Côté joueurs : à vérifier"),
        });
        if !p.deps.is_empty() { a = a.say(Look::Muted, tf("Installés aussi (dépendances requises) : {0}.", &[&p.deps.iter().map(|d| format!("{} {}", d.title, d.version)).collect::<Vec<_>>().join(", ")])); }
        if !p.missing.is_empty() { a = a.say(Look::Error, t("Dépendances introuvables pour cette version : installation impossible.")); }
        if !p.conflicts.is_empty() { a = a.say(Look::Error, tf("Incompatible avec : {0}.", &[&p.conflicts.join(", ")])); }
        if !p.risks.is_empty() { a = a.say(Look::Warn, format!("{}\n{}", t("Prudence :"), p.risks.join("\n"))); }
        if let Some(n) = c.downloads { a = a.say(Look::Muted, format!("{} {}", thousands(n), tf("téléchargements{0}.", &[&c.updated.as_deref().map(|u| tf(", mis à jour le {0}", &[&date_time(u)])).unwrap_or_default()]))); }
        (a.danger, a.blocked) = (c.alpha, !p.missing.is_empty() || !p.conflicts.is_empty());
        a
    }

    pub fn content(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(c) = self.panel.as_ref().map(|p| &p.content) else { return div() };
        let plugin = c.kind == What::Plugin;
        let (word, kind) = (if plugin { "plugin" } else { "mod" }, Some(c.kind));
        let (off, busy) = (stopped(v), self.working(&v.cfg.id) || v.busy);
        let free = off && !busy;
        let toggle = move |me: &mut Server, file: String, on: bool, said: SharedString, cx: &mut Cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, said, async move { m.toggle_content(&id, &file, on, kind).await }) };
        let suspects: Vec<_> = v.suspects.iter().enumerate().map(|(i, s)| {
            let (file, label) = (s.file.clone(), s.label.clone());
            row().mt(px(6.)).child(grow().child(text(s.label.clone())).child(hint(format!("« {} »", s.evidence)))).child(self.btn(("suspect", i), t("Désactiver"), Kind::Plain, !busy, cx, move |me, _, cx| toggle(me, file.clone(), false, tf("{0} désactivé. Redémarre le serveur.", &[&label]), cx)))
        }).collect();
        let rows: Vec<_> = c.installed.iter().flatten().enumerate().map(|(i, x)| {
            let name = x.label().to_owned();
            let (f1, f2, f3, n1, n2) = (x.file.clone(), x.file.clone(), x.file.clone(), name.clone(), name.clone());
            let enabled = x.enabled;
            let origin = if x.project.is_none() { t(", pas sur Modrinth (origine inconnue)") } else { SharedString::default() };
            line(i == 0).flex_wrap().child(grow().min_w(px(220.)).child(row().flex_wrap().gap(px(6.)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).when(!enabled, |d| d.opacity(0.5)).child(name)).children(x.version.clone().map(hint)).when(!enabled, |d| d.child(tag(("inactif", i), t("désactivé"), Tone::Plain)))).child(hint(format!("{}, {}{origin}", x.file, bytes(x.size)))))
                .child(side(("cote", i), x.side)).child(acts()
                    .children(x.update.as_ref().map(|u| self.btn(("maj", i), tf("Mettre à jour vers {0}{1}", &[&u.version, &if u.alpha { t(" (pas stable)") } else { SharedString::default() }]), Kind::Primary, free, cx, move |me, _, cx| {
                        let (m, id, f) = (me.core.m.clone(), me.id(), f1.clone());
                        me.act(cx, tf("{0} mis à jour.", &[&n1]), async move { m.update_content(&id, &f, kind).await });
                    })))
                    .child(self.btn(("activer", i), if enabled { t("Désactiver") } else { t("Activer") }, Kind::Plain, free, cx, move |me, _, cx| toggle(me, f2.clone(), !enabled, if enabled { t("Désactivé.") } else { t("Réactivé.") }, cx)))
                    .child(self.btn(("retirer", i), t("Retirer"), Kind::Danger, free, cx, move |me, w, cx| {
                        let f = f3.clone();
                        me.ask(Ask::new(tf("Retirer {0} ?", &[&n2]), t("Retirer"), move |me, _, _, cx| { let (m, id, f) = (me.core.m.clone(), me.id(), f.clone()); me.act(cx, t("Retiré."), async move { m.remove_content(&id, &f, kind).await }) }).danger()
                            .say(Look::Normal, format!("{} {}", t("Un backup complet est fait avant."), if plugin { t("Le dossier de données du plugin est conservé.") } else { t("Les objets ou blocs ajoutés par ce mod peuvent disparaître du monde.") })), w, cx);
                    })))
        }).collect();
        let dir = v.cfg.dir.join(c.kind.dir());
        let mine = card().child(row().child(heading("t-installes", format!("{} ({})", if plugin { t("Plugins installés") } else { t("Mods installés") }, c.installed.as_ref().map_or("…".into(), |l| l.len().to_string()))).flex_1()).child(self.btn("dossier-contenu", t("Ouvrir le dossier"), Kind::Plain, true, cx, move |_, _, cx| { let _ = std::fs::create_dir_all(&dir); cx.open_with_system(&dir) }))
                .child(self.btn("mises-a-jour", t("Vérifier les mises à jour"), Kind::Plain, !busy, cx, |me, _, cx| me.load_content(true, cx))))
            .when(c.installed.as_ref().is_some_and(Vec::is_empty), |d| d.child(hint(tf("Aucun {0} pour l'instant.", &[word])).mt(px(8.)))).child(div().mt(px(6.)).children(rows));
        let place: SharedString = match v.cfg.hybrid.as_ref().filter(|_| plugin) { Some(h) if h.kind == HybridKind::Youer => t("Youer (API Paper)"), Some(_) => t("Arclight (API Bukkit/Spigot)"), None => v.cfg.kind.label().into() };
        let hits: Vec<_> = c.hits.iter().enumerate().map(|(i, h)| {
            let project = h.id.clone();
            line(false).items_start().child(grow().child(row().flex_wrap().gap(px(6.)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(h.title.clone())).child(hint(tf("par {0}, {1} téléchargements", &[&h.author, &thousands(h.downloads)])))).child(hint(h.description.clone())))
                .child(side(("cote-r", i), h.side)).child(self.btn(("installer", i), t("Installer…"), Kind::Plain, free, cx, move |me, w, cx| me.ask_install(project.clone(), word, w, cx)))
        }).collect();
        let (offset, total) = (c.offset, c.total.unwrap_or(0));
        let more = card().child(heading("t-ajouter", tf("Ajouter un {0} (Modrinth, filtré pour {1} {2})", &[word, &place, &v.cfg.mc_version])).mb(px(8.)))
            .child(row().child(grow().child(self.show(&c.query, tf("Rechercher un {0}…", &[word]), tf("Rechercher un {0}…", &[word]), cx))).child(self.btn("chercher", t("Rechercher"), Kind::Primary, !self.working("recherche"), cx, |me, _, cx| me.search(0, cx))))
            .children(c.error.clone().map(|e| error().mt(px(8.)).mb_0().child(text(e))))
            .children(c.total.map(|n| hint(tf("{0} résultat(s){1}", &[&thousands(n), &if c.asked.is_empty() { t(", les plus téléchargés d'abord") } else { SharedString::default() }])).my(px(8.)))).children(hits)
            .when(c.total.is_some(), |d| d.child(row().mt(px(8.)).child(self.btn("precedents", t("Précédents"), Kind::Plain, offset > 0, cx, move |me, _, cx| me.search(offset.saturating_sub(PAGE), cx))).child(self.btn("suivants", t("Suivants"), Kind::Plain, ((offset + PAGE) as u64) < total, cx, move |me, _, cx| me.search(offset + PAGE, cx)))));
        div().when(!suspects.is_empty(), |d| d.child(warn().child(text(format!("{} {}", t("Le serveur a planté."), t("Cause probable d'après les logs :")))).children(suspects)))
            .when(!off, |d| d.child(info().child(text(tf("Arrête le serveur pour ajouter, mettre à jour ou retirer des {0}s : un backup est fait automatiquement avant chaque changement.", &[word]))))).child(mine).child(more)
    }

    /// Un Vanilla n'accepte pas de plugins : proposer Paper.
    pub fn no_plugins(&self, v: &View, cx: &mut Cx) -> Div {
        let (off, mc) = (stopped(v), v.cfg.mc_version.clone());
        card().child(heading("t-paper", t("Activer les plugins")).mb(px(8.))).child(text(format!("{} {} {}", t("Le serveur Vanilla n'accepte pas de plugins. Pour en utiliser (et activer l'anti-cheat), passe-le sur"), t("Paper"), t(": même version de Minecraft, même monde, compatible avec les plugins Bukkit/Spigot/Paper."))))
            .child(row().mt(px(10.)).child(self.btn("paper", tf("Passer sur Paper {0}…", &[&mc]), Kind::Primary, off && !v.busy && !self.working(&v.cfg.id), cx, move |me, w, cx| {
                let mc = mc.clone();
                me.ask(Ask::new(t("Passer ce serveur sur Paper ?"), t("Passer sur Paper"), move |me, _, _, cx| { let (m, id, mc) = (me.core.m.clone(), me.id(), mc.clone()); me.act(cx, t("Serveur passé sur Paper."), async move { m.change_version(&id, ServerType::Paper, &mc, None).await }) })
                    .say(Look::Normal, t("Un backup complet est fait avant. Au premier démarrage, Paper réorganise le monde (Nether et End dans des dossiers séparés) : c'est normal.")), w, cx);
            }))).when(!off, |d| d.child(hint(t("Arrête d'abord le serveur.")).mt(px(6.))))
    }

    pub fn hybrid(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(c) = self.panel.as_ref().map(|p| &p.content) else { return div() };
        let off = stopped(v);
        let free = off && !v.busy && !self.working(&v.cfg.id);
        if let Some(h) = &v.cfg.hybrid {
            return div().child(card().child(row().child(heading("t-hybride", tf("Plugins activés avec {0} {1}", &[hybrid_name(h.kind), &h.version])).flex_1()).child(self.btn("hybride-non", t("Désactiver les plugins…"), Kind::Plain, free, cx, |me, w, cx| {
                me.ask(Ask::new(t("Désactiver les plugins ?"), t("Désactiver"), |me, _, _, cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, t("Plugins désactivés : le serveur redevient un serveur moddé classique."), async move { m.disable_hybrid(&id).await }) })
                    .say(Look::Normal, t("Le serveur repart avec son loader d'origine. Le dossier plugins/ est conservé mais ignoré. Backup complet avant.")), w, cx);
            })))).child(self.content(v, cx));
        }
        let test = self.core.m.hybrid_test(&v.cfg.id);
        let offers: Vec<_> = c.offers.iter().flatten().enumerate().map(|(i, o)| {
            let inner = div().bg(rgb(DEEPSLATE)).rounded(px(4.)).px(px(16.)).py(px(12.)).mt(px(10.));
            let b = match o { Ok(b) => b, Err((k, why)) => return inner.opacity(0.6).child(text(hybrid_name(*k))).child(hint(format!("{} {why}", t("Impossible :")))) };
            let (k1, k2, name) = (b.key.clone(), b.key.clone(), format!("{} {}", b.name(), b.version));
            let result = test.as_ref().filter(|(k, _)| *k == b.key).map(|(_, ok)| *ok);
            let n = name.clone();
            inner.child(row().child(grow().child(row().child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name)).when(!b.stable, |d| d.child(tag(("pre", i), if b.kind == HybridKind::Youer { t("build quotidien") } else { t("pré-version") }, Tone::Warn)))))
                    .child(self.btn(("tester", i), t("Tester sur une copie"), Kind::Plain, free, cx, move |me, w, cx| {
                        let key = k1.clone();
                        me.ask(Ask::new(tf("Tester {0} ?", &[&n]), t("Lancer le test"), move |me, _, _, cx| { let (m, id, key) = (me.core.m.clone(), me.id(), key.clone()); me.act(cx, t("Test terminé : regarde le résultat."), async move { m.test_hybrid(&id, &key).await.map(|_| ()) }) })
                            .say(Look::Normal, tf("L'application copie ton serveur (monde compris) dans un dossier de travail, y installe {0} et le démarre, accessible depuis ce PC uniquement. Ton vrai serveur n'est pas touché ; la copie est supprimée après.", &[&n]))
                            .say(Look::Warn, format!("{n} {}", t("est du code exécuté sur ton PC, et il télécharge au premier démarrage des bibliothèques (loader et Minecraft) : tout ne peut pas être vérifié par l'application. Le premier démarrage peut prendre plusieurs minutes."))), w, cx);
                    }))
                    .child(self.btn(("hybride", i), t("Activer"), Kind::Primary, free && result == Some(true), cx, move |me, _, cx| { let (m, id, key) = (me.core.m.clone(), me.id(), k2.clone()); me.act(cx, t("Plugins activés. Démarre le serveur."), async move { m.enable_hybrid(&id, &key).await }) })))
                .children(result.map(|ok| if ok { info().child(text(t("Test réussi : le serveur démarre avec tes mods sur une copie du monde."))) } else { error().child(text(t("Test échoué : le serveur n'a pas démarré. N'active pas cet hybride. Le détail est dans la console."))) }.mt(px(8.)).mb_0().text_size(px(12.5))))
        }).collect();
        card().child(heading("t-hybride", t("Activer les plugins (serveur hybride)")).mb(px(8.)))
            .child(div().text_size(px(13.)).child(text(format!("{} {} {} {} {}", t("Un serveur hybride fait tourner tes"), t("mods"), t("et des"), t("plugins"), t("Bukkit/Spigot/Paper en même temps (anti-cheat, protection, outils d'administration). C'est moins stable qu'un serveur Paper ou qu'un serveur moddé seul : certaines combinaisons mod + plugin plantent ou corrompent des données.")))))
            .when(!off, |d| d.child(info().mt(px(10.)).mb_0().child(text(t("Arrête le serveur : le test copie le monde, qui doit être dans un état cohérent."))))).when(c.offers.is_none(), |d| d.child(hint(t("Vérification des versions officielles…")).mt(px(8.)))).children(offers)
    }
}
