use crate::app::*;
use crate::content::Content;
use crate::defense::Defense;
use crate::tabs::{Fields, Files, People, Plan as Tasks, Upkeep};
use crate::world::World;
use gpui::{AnyElement, ClipboardItem, Div, FontWeight, KeyDownEvent, ListAlignment, ListState, Role, SharedString, Window, div, list, prelude::*, px, rgb};
use lc_gestion::content::Kind as ContentKind;
use lc_gestion::manager::{Line, View};
use lc_gestion::metrics::KEEP;
use lc_gestion::model::{AlertKind, NetworkMode, Status};
use lc_gestion::p2p::Share;
use lc_gestion::playit::{Phase, Playit};
use lc_gestion::process::Stream;
use lc_gestion::system;
use lc_interface::chart::chart;
use lc_interface::i18n::{date_time, days_since, t, tf};
use lc_interface::input::{InputEvent, TextInput};
use lc_interface::widgets::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Overview,
    Console,
    Players,
    Content,
    Plugins,
    AntiCheat,
    World,
    Files,
    Settings,
    Schedule,
    Manage,
}

pub struct Console {
    pub lines: Vec<Line>,
    pub list: ListState,
    next: u64,
    cmd: Input,
    past: Vec<String>,
    at: Option<usize>,
}

pub struct Panel {
    pub tab: Tab,
    seen: (Status, usize),
    pub console: Console,
    pub share: Option<Share>,
    net: (Vec<String>, bool),
    hook: Input,
    hook_on: (bool, bool),
    pub people: People,
    pub files: Files,
    pub fields: Fields,
    pub plan: Tasks,
    pub world: World,
    pub upkeep: Upkeep,
    pub content: Content,
    pub defense: Defense,
}

impl Panel {
    pub fn new(v: &View, cx: &mut Cx) -> Self {
        let cmd = watch(cx.new(|cx| TextInput::new("commande", 0, "", cx).max(1000).mono()), cx);
        cx.subscribe(&cmd, |me: &mut Server, _, e: &InputEvent, cx| if matches!(e, InputEvent::Submit) { me.command(cx) }).detach();
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        let d = v.cfg.discord.as_ref();
        Self {
            tab: Tab::Overview, seen: (v.status, v.players.len()), console: Console { lines: vec![], list, next: 0, cmd, past: vec![], at: None }, share: None, net: (vec![], false),
            hook: watch(cx.new(|cx| TextInput::new("webhook", 0, "", cx).masked()), cx), hook_on: d.map_or((true, true), |d| (d.players, d.status)),
            people: People::new(cx), files: Files::default(), fields: Fields::new(v, cx), plan: Tasks::new(v, cx), world: World::new(cx), upkeep: Upkeep::new(v, cx), content: Content::new(v, ContentKind::Mod, cx), defense: Defense::new(cx),
        }
    }
}

impl Server {
    pub fn p(&mut self) -> &mut Panel {
        self.panel.as_mut().expect("page d'un serveur")
    }

    pub fn follow_server(&mut self, status: Status, players: usize, cx: &mut Cx) {
        self.read_console();
        let p = self.p();
        if p.seen != (status, players) {
            let same = p.seen.0 == status;
            p.seen = (status, players);
            if !same || p.tab == Tab::Players { self.reload(cx); }
        }
    }

    fn read_console(&mut self) {
        let id = self.id();
        let next = self.p().console.next;
        let new = self.core.m.lines(&id, next);
        let c = &mut self.p().console;
        let Some(last) = new.last() else { return };
        c.next = last.seq + 1;
        let n = c.lines.len();
        c.list.splice(n..n, new.len());
        c.lines.extend(new);
        let extra = c.lines.len().saturating_sub(3000);
        if extra > 0 {
            c.lines.drain(..extra);
            c.list.splice(0..extra, 0);
        }
    }

    pub fn reload(&mut self, cx: &mut Cx) {
        if self.panel.is_none() { return; }
        self.read_console();
        match self.p().tab {
            Tab::Overview => {
                self.load_share(cx);
                self.read(cx, async { Ok((system::private_ips(), system::on_public_network().await)) }, |me, r, _| if let (Some(p), Ok(n)) = (&mut me.panel, r) { p.net = n });
            }
            Tab::Console => {}
            Tab::Players => self.load_people(cx),
            Tab::Content | Tab::Plugins => self.load_content(false, cx),
            Tab::AntiCheat => self.load_defense(cx),
            Tab::World => self.load_world(cx),
            Tab::Files => self.load_files(cx),
            Tab::Settings => self.load_fields(cx),
            Tab::Schedule => self.load_plan(cx),
            Tab::Manage => self.load_upkeep(cx),
        }
    }

    pub fn load_share(&mut self, cx: &mut Cx) {
        let Some((id, name, p2p)) = self.view().map(|v| (v.cfg.id.clone(), v.cfg.name.clone(), v.cfg.network == NetworkMode::P2p)) else { return };
        if !p2p { return; }
        let s = self.core.p2p.clone();
        self.read(cx, async move { s.share(&id, &name) }, |me, r, cx| match r {
            Ok(s) => if let Some(p) = &mut me.panel { p.share = Some(s) },
            Err(e) => me.fail(e, cx),
        });
    }

    pub fn unsaved(&self, cx: &gpui::App) -> bool {
        self.panel.as_ref().is_some_and(|p| match p.tab {
            Tab::Files => p.files.dirty(cx),
            Tab::Settings => p.fields.dirty(cx),
            Tab::Schedule => self.view().is_some_and(|v| p.plan.dirty(v, cx)),
            _ => false,
        })
    }

    pub fn open_tab(&mut self, tab: Tab, cx: &mut Cx) {
        if self.panel.as_ref().is_none_or(|p| p.tab == tab) { return; }
        self.leave(cx, move |me, cx| {
            let Some(v) = me.view().cloned() else { return };
            let kind = if tab == Tab::Plugins { ContentKind::Plugin } else { ContentKind::Mod };
            let (files, fields, plan, content) = (Files::default(), Fields::new(&v, cx), Tasks::new(&v, cx), Content::new(&v, kind, cx));
            let p = me.p();
            (p.tab, p.files, p.fields, p.plan, p.content) = (tab, files, fields, plan, content);
            me.reload(cx);
            if matches!(tab, Tab::Content | Tab::Plugins) { me.load_content(true, cx); me.search(0, cx); }
        });
    }

    pub fn server(&mut self, wide: bool, window: &mut Window, cx: &mut Cx) -> Div {
        let Some(v) = self.view().cloned() else { return div() };
        let Some(p) = self.panel.as_ref() else { return div() };
        let (tab, id) = (p.tab, v.cfg.id.clone());
        let modded = v.cfg.kind.mods();
        let tabs = [
            (Tab::Overview, "Aperçu"), (Tab::Console, "Console"), (Tab::Players, "Joueurs"), (Tab::Content, if modded { "Mods" } else { "Plugins" }), (Tab::Plugins, "Plugins"), (Tab::AntiCheat, "Anti-cheat"),
            (Tab::World, "Monde"), (Tab::Files, "Fichiers"), (Tab::Settings, "Réglages"), (Tab::Schedule, "Planning"), (Tab::Manage, "Gestion"),
        ];
        let bar = div().flex_none().mx(px(22.)).p(px(4.)).bg(rgb(flank())).border_1().border_color(rgb(edge())).rounded(px(24.)).flex().flex_wrap().gap(px(2.)).when(lc_interface::i18n::rtl(), |d| d.flex_row_reverse()).children(
            tabs.into_iter().filter(|(k, _)| *k != Tab::Plugins || modded).map(|(k, name)| {
                let on = k == tab;
                stop(div().id(name)).id(("onglet", k as usize)).role(Role::Tab).aria_label(t(name)).aria_selected(on).px(px(13.)).py(px(5.)).rounded(px(18.)).font_weight(FontWeight::SEMIBOLD).cursor_pointer().bg(rgb(if on { ACCENT } else { flank() })).text_color(rgb(if on { WHITE } else { soft() })).border_1().border_color(rgb(if on { ACCENT } else { flank() }))
                    .focus_visible(|s| s.border_color(rgb(FOCUS))).when(!on, |d| d.hover(|s| s.bg(rgb(flank_hi())).text_color(rgb(fore())))).on_click(cx.listener(move |me, _, _, cx| me.open_tab(k, cx))).child(text(t(name)))
            }),
        );
        let body: AnyElement = match tab {
            Tab::Console => self.console(&v, cx).into_any_element(),
            Tab::Files if self.p().files.open.is_some() => self.file_editor(&v, cx).into_any_element(),
            _ => {
                let inner = match tab {
                    Tab::Overview => self.overview(&v, wide, cx),
                    Tab::Players => self.people(&v, wide, cx),
                    Tab::Content if v.cfg.content_dir().is_none() => self.no_plugins(&v, cx),
                    Tab::Content => self.content(&v, cx),
                    Tab::Plugins => self.hybrid(&v, cx),
                    Tab::AntiCheat => self.defense(&v, cx),
                    Tab::World => self.world(&v, cx),
                    Tab::Files => self.files(&v, cx),
                    Tab::Settings => self.fields(&v, wide, cx),
                    Tab::Schedule => self.plan(&v, cx),
                    _ => self.manage(&v, cx),
                };
                scroller(("onglet", tab as usize)).child(inner).into_any_element()
            }
        };
        let _ = window;
        let step = v.progress.as_ref().filter(|_| v.busy || !matches!(v.status, Status::Running | Status::Stopped | Status::Crashed)).map(|(s, ratio)| div().flex_none().px(px(22.)).pt(px(12.)).child(hint(s.clone()).mb(px(6.))).child(progress(*ratio, false)));
        div().size_full().flex().flex_col().child(self.top(&v, id, cx)).children(self.alerts(&v, cx)).child(bar).children(step).child(body)
    }

    fn top(&self, v: &View, id: String, cx: &mut Cx) -> Div {
        let on = matches!(v.status, Status::Running | Status::Starting);
        let busy = v.busy || !stopped(v);
        let net = if v.network_pending == Some(true) { NetworkMode::Lan } else { v.cfg.network };
        let net = match net { NetworkMode::Localhost => t("ce PC uniquement"), NetworkMode::Lan => t("Wi-Fi local"), NetworkMode::Playit => "playit.gg".into(), NetworkMode::P2p => t("LocalChunk P2P (code)") };
        let who = match v.status {
            Status::Running if v.players.is_empty() => t(" Personne de connecté."),
            Status::Running => tf(" Connectés : {0}.", &[&v.players.join(", ")]),
            _ => SharedString::default(),
        };
        let loader = v.cfg.loader_version.as_ref().map(|l| format!(" ({l})")).unwrap_or_default();
        let meta = tf("{0} {1}{2}, Java {3}, {4} Go de RAM, port {5}, {6}.{7}", &[v.cfg.kind.label(), &v.cfg.mc_version, &loader, &v.cfg.java_major.to_string(), &gb(v.cfg.ram_mb), &v.cfg.port.to_string(), &net, &who]);
        let tone = match v.status { Status::Running => Tone::Good, Status::Crashed => Tone::Warn, _ => Tone::Plain };
        let (a, b, c) = (id.clone(), id.clone(), id);
        row().px(px(22.)).pt(px(18.)).pb(px(14.)).gap(px(8.))
            .child(grow().mr(px(8.)).child(row().gap(px(12.)).child(title("page", 2, v.cfg.name.clone()).text_size(px(21.)).line_height(px(28.)).truncate()).child(tag("etat", status_label(v.status), tone))).child(muted("page-aide", meta).text_size(px(13.)).mt(px(4.))))
            .child(self.btn("demarrer", t("Démarrer"), Kind::Primary, !on && !busy && !v.orphan, cx, move |me, _, cx| me.start(a.clone(), false, cx)))
            .child(self.btn("arreter", t("Arrêter"), Kind::Plain, on, cx, move |me, _, cx| me.stop(b.clone(), cx)))
            .child(self.btn("redemarrer", t("Redémarrer"), Kind::Plain, v.status == Status::Running && !v.busy, cx, move |me, _, cx| {
                let (m, id) = (me.core.m.clone(), c.clone());
                me.run("", cx, async move { m.restart(&id).await }, |me, r, cx| if let Err(e) = r { me.fail(e, cx) });
            }))
    }

    fn alerts(&self, v: &View, cx: &mut Cx) -> Vec<Div> {
        let mut out = vec![];
        let wrap = |d: Div| div().flex_none().px(px(22.)).child(d);
        for (i, a) in v.cfg.security_alerts.iter().enumerate() {
            let what = match a.kind {
                AlertKind::NewOp => "Un opérateur peut tout faire sur le serveur. Si tu ne l'as pas ajouté toi-même, retire-le.",
                AlertKind::ContentChanged => "Si tu n'as pas ajouté ou modifié ces fichiers toi-même, restaure un backup (onglet Monde) : un mod ou plugin malveillant peut en modifier d'autres.",
                AlertKind::Tampered => "Réinstalle la version depuis l'onglet Gestion, ou restaure un backup. N'accepte que si tu as remplacé ce fichier toi-même.",
            };
            let op = a.kind == AlertKind::NewOp;
            let answer = |me: &mut Server, alert: String, trust: bool, cx: &mut Cx| {
                let (m, id) = (me.core.m.clone(), me.id());
                me.act(cx, if trust { SharedString::default() } else { t("Opérateur retiré.") }, async move { m.resolve_alert(&id, &alert, trust).await });
            };
            let (x, y) = (a.id.clone(), a.id.clone());
            out.push(wrap(error().child(div().font_weight(FontWeight::SEMIBOLD).child(text(format!("{} ({})", t("Alerte de sécurité"), date_time(&a.at))))).child(text(a.message.clone()))
                .when(!a.detail.is_empty(), |d| d.child(hint(a.detail.iter().take(8).cloned().collect::<Vec<_>>().join(", ")).mt(px(4.)))).child(hint(t(what)).mt(px(4.)))
                .child(row().mt(px(8.)).when(op, |d| d.child(self.btn(("alerte-non", i), t("Retirer cet opérateur"), Kind::Danger, true, cx, move |me, _, cx| answer(me, x.clone(), false, cx))))
                    .child(self.btn(("alerte-oui", i), if op { t("C'est moi, c'est normal") } else { t("C'est moi : accepter") }, Kind::Plain, true, cx, move |me, _, cx| answer(me, y.clone(), true, cx))))));
        }
        if v.orphan {
            let id = v.cfg.id.clone();
            out.push(wrap(warn().child(text(t("Ce serveur tourne encore en arrière-plan depuis une session précédente de l'application (elle s'est peut-être fermée brutalement)."))).child(hint(t("Tu peux forcer son arrêt : les modifications du monde depuis la dernière sauvegarde automatique (≈ 5 min) peuvent être perdues.")).mt(px(4.)))
                .child(row().mt(px(8.)).child(self.btn("orphelin", t("Forcer l'arrêt"), Kind::Danger, true, cx, move |me, _, cx| { let (m, id) = (me.core.m.clone(), id.clone()); me.act(cx, "", async move { m.kill_orphan(&id) }) })))));
        }
        out
    }

    fn overview(&self, v: &View, wide: bool, cx: &mut Cx) -> Div {
        let Some(p) = &self.panel else { return div() };
        let id = v.cfg.id.clone();
        let go = t("Go");
        let mine = |f: &dyn Fn(&(f32, u64)) -> f32| self.history.iter().map(|s| s.servers.get(&id).map(f)).collect::<Vec<_>>();
        let last = self.history.last().and_then(|s| s.servers.get(&id));
        let cpu = card().child(chart(t("CPU utilisé par ce serveur (% du PC)"), last.map_or("—".into(), |l| format!("{:.0} %", l.0)), mine(&|s| s.0), 100.0, KEEP, curve_cpu()));
        let ram = card().child(chart(tf("RAM utilisée par ce serveur (sur {0} Go attribués)", &[&gb(v.cfg.ram_mb)]), last.map_or("—".into(), |l| format!("{:.1} {go}", l.1 as f32 / 1024.0)), mine(&|s| s.1 as f32), v.cfg.ram_mb as f32 * 1.15, KEEP, curve_ram()));
        let ports = (!v.ports.is_empty()).then(|| {
            let list: Vec<String> = v.ports.iter().map(|p| format!("{} {}{}", p.proto, p.port, if p.address.is_loopback() { t(" (ce PC uniquement)") } else { SharedString::default() })).collect();
            warn().child(text(format!("{} {}.", t("Ce serveur ouvre d'autres ports que celui de Minecraft :"), list.join(", "))))
                .child(hint(t("C'est souvent un plugin ou un mod (carte web, chat vocal, statistiques). Ces ports ne sont PAS ouverts dans le pare-feu ni dans playit : personne d'autre ne peut les joindre tant que tu ne le décides pas. Vérifie que tu sais quel plugin les ouvre.")).mt(px(4.)))
        });
        div().child(pair(wide, self.connection(v, p, cx), self.access(v, cx))).children(ports).child(pair(wide, cpu, ram)).child(self.discord(v, p, cx))
    }

    fn address(&self, i: usize, value: String, name: &str, cx: &mut Cx) -> Div {
        let copy = value.clone();
        row().mb(px(6.)).child(grow().font_family(FONTS.2).text_size(px(15.)).bg(rgb(sand())).rounded(px(12.)).px(px(10.)).py(px(5.)).truncate().child(value)).child(hint(t(name)).w(px(110.)).flex_none())
            .child(self.btn(("copier", i), t("Copier"), Kind::Plain, true, cx, move |me, _, cx| me.copy(copy.clone(), tf("Adresse copiée : {0}", &[&copy]), cx)))
    }

    fn connection(&self, v: &View, p: &Panel, cx: &mut Cx) -> Div {
        const MODES: [NetworkMode; 4] = [NetworkMode::P2p, NetworkMode::Lan, NetworkMode::Localhost, NetworkMode::Playit];
        let on = matches!(v.status, Status::Running | Status::Starting);
        let (net, port) = (v.cfg.network, v.cfg.port);
        let playit = self.core.m.settings().playit_enabled && Playit::available();
        let mut options = vec![(t("LocalChunk P2P : amis n'importe où (avec un code, sans serveur tiers)"), true), (t("Local : appareils de mon Wi-Fi (IP privée)"), true), (t("Ce PC uniquement"), true)];
        if Playit::available() || net == NetworkMode::Playit {
            options.push((tf("Local + playit.gg (amis hors de mon Wi-Fi){0}", &[&if playit { SharedString::default() } else { t(" (à activer dans les Paramètres)") }]), playit));
        }
        let mode = self.select("reseau", t("Qui peut rejoindre ?"), MODES.iter().position(|m| *m == net).unwrap_or(0), options, !self.working(&v.cfg.id), cx, move |me, i, _, cx| {
            let (m, id) = (me.core.m.clone(), me.id());
            me.act(cx, if on { t("Mode de connexion changé : il s'applique au prochain redémarrage.") } else { t("Mode de connexion changé.") }, async move { m.set_network(&id, MODES[i]).await });
        });
        let mut rows = vec![];
        match net {
            NetworkMode::Localhost => rows.push(self.address(0, format!("localhost:{port}"), "Depuis ce PC", cx)),
            NetworkMode::P2p => rows.push(self.address(0, format!("127.0.0.1:{port}"), "Pour toi, sur ce PC", cx)),
            _ => {
                let one = cfg!(unix) && net == NetworkMode::Lan;
                rows.extend(p.net.0.iter().take(if one { 1 } else { 2 }).enumerate().map(|(i, ip)| self.address(i + 1, format!("{ip}:{port}"), "Depuis ton Wi-Fi", cx)));
                if !one { rows.push(self.address(0, format!("localhost:{port}"), "Depuis ce PC", cx)); }
            }
        }
        let small = |d: Div| d.mt(px(8.)).mb_0().text_size(px(13.));
        let modded = if v.cfg.kind.mods() { t(" Serveur moddé : les joueurs doivent avoir le même loader et les mods marqués « à installer aussi chez les joueurs ».") } else { SharedString::default() };
        let first = if v.whitelist { t(" Le joueur doit d'abord être dans la whitelist (onglet Joueurs).") } else { SharedString::default() };
        let how: SharedString = if net == NetworkMode::P2p { format!("{}{first}{modded}", tf("tes amis ouvrent LocalChunk Client, entrent le code, puis rejoignent l'adresse affichée par le client dans Minecraft Java {0}.", &[&v.cfg.mc_version])).into() } else { tf("dans Minecraft Java {0}, Multijoueur › Ajouter un serveur › colle l'adresse ci-dessus.{1}{2}", &[
            &v.cfg.mc_version, &first, &modded,
        ]) };
        card().child(heading("t-connexion", t("Connexion")).mb(px(6.))).child(label(t("Qui peut rejoindre ?")).mt_0()).child(mode)
            .children(v.network_pending.map(|open| small(warn()).child(text(if open { t("Toujours accessible depuis ton réseau local : ce serveur a démarré en mode Wi-Fi local. Redémarre-le pour appliquer le nouveau mode.") } else { t("Redémarre le serveur pour appliquer les changements.") }))))
            .child(label(t("Adresse à donner aux joueurs"))).children(rows)
            .when(net == NetworkMode::Playit, |d| d.child(self.tunnel(v, cx))).when(net == NetworkMode::P2p, |d| d.children(p.share.as_ref().map(|s| self.share(v, s, cx))))
            .when(net == NetworkMode::Lan && p.net.0.is_empty(), |d| d.child(small(warn()).child(text(t("Aucune connexion Wi-Fi ou Ethernet détectée.")))))
            .when(net == NetworkMode::Lan && p.net.1, |d| d.child(small(warn()).child(text(t("Ton réseau Windows est réglé sur « Public » : les autres appareils ne pourront pas se connecter."))).child(hint(t("Si tu es chez toi, passe ce réseau en « Privé » (Paramètres Windows › Réseau et Internet › Wi-Fi › ton réseau). Ne le fais pas sur un Wi-Fi public.")).mt(px(4.)))))
            .child(div().mt(px(8.)).text_size(px(12.5)).child(text(format!("{} {how}", t("Pour rejoindre :")))))
            .when(net == NetworkMode::Lan && cfg!(unix), |d| d.child(hint(tf("Si un pare-feu est actif sur ce PC (ufw, firewalld), autorise le port TCP {0} pour ton réseau local uniquement. Le mode LocalChunk P2P n'en a pas besoin.", &[&port.to_string()])).mt(px(6.))))
            .when(net == NetworkMode::Lan && cfg!(windows), |d| d.child(hint(t("Au premier démarrage, Windows te demande l'autorisation (administrateur) de créer une règle de pare-feu limitée à ce serveur, ce port et aux réseaux privés.")).mt(px(6.))))
    }

    fn access(&self, v: &View, cx: &mut Cx) -> Div {
        let forced = v.cfg.network == NetworkMode::Playit && v.whitelist;
        let set = |me: &mut Server, on: bool, cx: &mut Cx| {
            let (m, id) = (me.core.m.clone(), me.id());
            me.act(cx, if on { t("Whitelist activée.") } else { t("Whitelist désactivée.") }, async move { m.set_whitelist(&id, on).await });
        };
        let alone = v.cfg.network == NetworkMode::Localhost && v.network_pending != Some(true);
        let why = if forced { "Obligatoire en mode playit (serveur ouvert sur Internet). Ajoute les joueurs dans l'onglet Joueurs." } else if v.whitelist { "Seuls les joueurs ajoutés peuvent entrer. Ajoute-les dans l'onglet Joueurs (même serveur éteint)." } else { "Désactivée : n'importe quel joueur qui connaît l'adresse peut entrer." };
        let names = if v.players.is_empty() { String::new() } else { format!(" : {}", v.players.join(", ")) };
        let days = v.cfg.last_backup_at.as_deref().and_then(days_since);
        let old = days.is_none_or(|d| d > 7);
        let age = match days { None => t("jamais"), Some(d) if d < 1 => t("aujourd'hui"), Some(d) => tf("il y a {0} jour(s)", &[&d.to_string()]) };
        let id = v.cfg.id.clone();
        card().child(heading("t-acces", t("Accès")).mb(px(8.)))
            .child(self.check("whitelist", v.whitelist, !forced && !self.working(&v.cfg.id), t("Whitelist (liste des joueurs autorisés)"), cx, move |me, on, w, cx| {
                if on { return set(me, true, cx); }
                me.ask(Ask::new(t("Désactiver la whitelist ?"), t("Désactiver"), move |me, _, _, cx| set(me, false, cx)).danger().say(Look::Normal, t("Tout joueur qui connaît l'adresse du serveur pourra entrer et modifier ton monde."))
                    .say(Look::Muted, if alone { t("Le serveur est accessible uniquement depuis ce PC : le risque est très faible.") } else { t("Le serveur est accessible depuis ton Wi-Fi : le risque reste limité aux appareils de ton réseau.") }), w, cx);
            }))
            .child(hint(t(why)).mt(px(6.)).mb(px(12.)))
            .child(text(format!("{} {}", v.players.len(), tf("joueur(s) connecté(s){0}", &[&names]))))
            .when(!v.cfg.pending_whitelist.is_empty(), |d| d.child(hint(format!("{} {}", t("Ajoutés à la whitelist au prochain démarrage :"), v.cfg.pending_whitelist.join(", "))).mt(px(6.))))
            .child(row().mt(px(10.)).text_size(px(12.5)).child(div().when(old, |d| d.text_color(rgb(amber()))).child(text(format!("{} {age}", t("Dernier backup :")))))
                .when(old, |d| d.child(self.btn("backup-vite", t("Faire un backup"), Kind::Plain, !v.busy && !self.working(&id), cx, move |me, _, cx| me.backup(String::new(), cx)))))
    }

    fn share(&self, v: &View, s: &Share, cx: &mut Cx) -> Div {
        let renew = |me: &mut Server, title: &str, why: &str, w: &mut Window, cx: &mut Cx| {
            let a = Ask::new(t(title), t("Nouveau code"), |me, _, _, cx| {
                let (p, m, id) = (me.core.p2p.clone(), me.core.m.clone(), me.id());
                me.act(cx, t("Nouveau code créé : l'ancien ne marche plus."), async move { p.regenerate(&m, &id).await });
            });
            me.ask(a.say(Look::Normal, t(why)), w, cx);
        };
        let (state, tone) = if s.online { if s.accepting { ("En ligne", Tone::Good) } else { ("Fermé aux nouveaux", Tone::Warn) } } else if s.starting { ("Connexion au réseau…", Tone::Warn) } else { ("Hors ligne (démarre le serveur)", Tone::Plain) };
        let (link, code) = (s.link.clone(), s.code.clone());
        let short = lc_coeur::code::Invite::parse(&s.link).and_then(|i| i.host).map(|h| lc_coeur::code::short_key(&h)).unwrap_or_default();
        let ban = |me: &mut Server, k: lc_coeur::host::Key, on: bool, cx: &mut Cx| {
            let (p, id) = (me.core.p2p.clone(), me.id());
            me.act(cx, if on { t("Appareil banni.") } else { t("Appareil débanni.") }, async move { p.ban(&id, k, on) });
        };
        let peers: Vec<_> = s.peers.iter().enumerate().map(|(i, x)| {
            let k = x.key;
            row().mt(px(4.)).text_size(px(12.5)).child(grow().child(text(format!("{} ({})", x.name.clone().map_or_else(|| t("Sans nom"), Into::into), x.short))))
                .child(self.btn(("sortir", i), t("Déconnecter"), Kind::Plain, true, cx, move |me, _, cx| { me.core.p2p.kick(&me.id(), &k); me.done(t("Appareil déconnecté."), cx) }))
                .child(self.btn(("bannir", i), t("Bannir"), Kind::Danger, true, cx, move |me, w, cx| { ban(me, k, true, cx); renew(me, "Créer aussi un nouveau code ?", "L'appareil est banni, mais cette personne connaît encore le code : elle pourrait revenir avec une autre identité. Un nouveau code l'en empêche ; les joueurs connectés seront déconnectés et tu devras leur renvoyer le lien. Retire aussi son pseudo de la whitelist.", w, cx) }))
        }).collect();
        let banned: Vec<_> = s.banned.iter().enumerate().map(|(i, (k, name))| { let k = *k; self.btn(("debannir", i), format!("{name} ✕"), Kind::Link, true, cx, move |me, _, cx| ban(me, k, false, cx)) }).collect();
        div().child(row().mt(px(10.)).child(tag("p2p", t(state), tone)).child(hint(format!("{} {short}", t("Identité du serveur :"))).flex_1()))
            .child(label(t("Lien d'invitation (conseillé)")))
            .child(row().child(hint(t("Le lien contient l'identité de ton serveur : personne ne peut se faire passer pour lui. Envoie-le en message privé.")).flex_1().min_w_0()).child(self.btn("copier-lien", t("Copier le lien"), Kind::Primary, true, cx, move |me, _, cx| me.copy(link.clone(), tf("{0} copié.", &[&t("Lien")]), cx))))
            .child(label(t("Code à donner à tes amis")))
            .child(row().child(say("code", code.clone()).flex_1().font_family(FONTS.2).text_size(px(26.)).line_height(px(36.)).bg(rgb(INK)).text_color(rgb(LILAC)).font_weight(FontWeight::BOLD).rounded(px(16.)).px(px(14.)).py(px(4.))).child(self.btn("copier-code", t("Copier"), Kind::Plain, true, cx, move |me, _, cx| me.copy(code.clone(), tf("{0} copié.", &[&t("Code")]), cx))))
            .when(!v.whitelist, |d| d.child(warn().mt(px(8.)).mb_0().text_size(px(12.5)).child(text(t("La whitelist est désactivée : toute personne qui obtient le code peut entrer. Réactive-la dans « Accès »."))) ))
            .child(row().flex_wrap().mt(px(8.)).gap(px(14.)).child(self.btn("nouveau-code", t("Nouveau code…"), Kind::Plain, true, cx, move |me, w, cx| renew(me, "Générer un nouveau code ?", "L'ancien code ne fonctionnera plus, et les joueurs connectés en P2P seront déconnectés.", w, cx)))
                .child(self.check("accepter", s.accepting, true, t("Accepter de nouveaux joueurs"), cx, |me, on, _, cx| { let (p, id) = (me.core.p2p.clone(), me.id()); me.act(cx, "", async move { p.set_accepting(&id, on) }) })))
            .child(self.check("masquer", s.hidden, true, t("Masquer mon adresse IP (passe par un relais chiffré, jeu moins réactif)"), cx, |me, on, w, cx| {
                    let set = move |me: &mut Server, cx: &mut Cx| { let (p, m, id) = (me.core.p2p.clone(), me.core.m.clone(), me.id()); me.act(cx, if on { t("Adresse IP masquée aux joueurs.") } else { t("Connexion directe : les joueurs peuvent voir ton adresse IP.") }, async move { p.set_hidden(&m, &id, on).await }) };
                    if !me.panel.as_ref().and_then(|p| p.share.as_ref()).is_some_and(|s| !s.peers.is_empty()) { return set(me, cx); }
                    me.ask(Ask::new(t("Changer le mode de connexion ?"), t("Changer"), move |me, _, _, cx| set(me, cx)).say(Look::Normal, t("Les joueurs connectés en P2P seront déconnectés quelques secondes.")), w, cx);
                }).mt(px(8.)))
            .children(s.warnings.iter().map(|w| warn().mt(px(8.)).mb_0().text_size(px(12.5)).child(text(w.clone()))))
            .when(!peers.is_empty(), |d| d.child(label(t("Appareils connectés en P2P"))).children(peers))
            .when(!banned.is_empty(), |d| d.child(row().flex_wrap().mt(px(6.)).text_size(px(12.5)).child(hint(tf("Appareils bannis :{0}", &[" "]))).children(banned)))
            .child(hint(if s.hidden { t("Adresse IP masquée aux joueurs.").to_string() } else { format!("{} {}{}", t("Tes amis installent"), t("LocalChunk Client"), t(", collent le code, puis ajoutent l'adresse affichée dans Minecraft. Connexion directe et chiffrée entre vos PC ; le réseau P2P public sert seulement à vous mettre en relation.")) }).mt(px(6.)))
    }

    fn tunnel(&self, v: &View, cx: &mut Cx) -> Div {
        let p = self.core.playit.subscribe().borrow().clone();
        if !p.linked { return warn().mb_0().child(text(t("Aucun compte playit lié. Va dans Paramètres › playit.gg pour le lier."))); }
        if p.phase != Phase::Running {
            let bad = matches!(p.phase, Phase::BadKey | Phase::Limit | Phase::Error | Phase::Blocked);
            let why = p.message.map_or_else(|| if v.status == Status::Running { t("connexion…") } else { t("il s'ouvrira au démarrage du serveur.") }, Into::into);
            return if bad { warn() } else { info() }.mb_0().child(text(tf("Tunnel playit : {0}", &[&why])));
        }
        let mine = p.tunnels.iter().find(|x| x.1 == v.cfg.port);
        if let Some((a, _, None)) = mine { return self.address(9, a.clone(), "Depuis Internet", cx); }
        let port = v.cfg.port;
        info().mb_0().map(|d| match mine {
            Some((_, _, Some(why))) => d.child(text(tf("Le tunnel de ce serveur est désactivé par playit{0}.", &[&if why.is_empty() { String::new() } else { format!(" ({why})") }]))),
            _ => d.child(text(t("Aucun tunnel playit ne pointe encore vers ce serveur. Crée-le sur playit.gg (une seule fois) :"))).children([
                t("ouvre tes tunnels sur playit.gg (bouton ci-dessous) ;").to_string(), format!("{} {}{} {} ;", t("ajoute un tunnel de type"), t("Minecraft Java"), t(", sur l'agent"), t("LocalChunk")),
                format!("{} 127.0.0.1{} {port} ;", t("adresse locale"), t(", port local")), t("reviens ici : l'adresse publique s'affiche toute seule.").to_string(),
            ].into_iter().enumerate().map(|(i, s)| row().items_start().text_size(px(12.5)).child(div().flex_none().child(format!("{}.", i + 1))).child(grow().child(text(s)))))
        }).child(row().mt(px(6.)).child(self.btn("playit", t("Ouvrir playit.gg"), Kind::Plain, true, cx, |_, _, cx| cx.open_url("https://playit.gg/account/tunnels"))))
    }

    fn discord(&self, v: &View, p: &Panel, cx: &mut Cx) -> Div {
        let cur = v.cfg.discord.as_ref();
        let busy = self.working(&v.cfg.id);
        let typed = !p.hook.read(cx).text().trim().is_empty();
        let on = p.hook_on;
        let dirty = typed || cur.is_some_and(|c| (c.players, c.status) != on);
        let known = cur.is_some();
        let url = |me: &Server, cx: &Cx| me.panel.as_ref().map(|p| p.hook.read(cx).text().trim().to_owned()).filter(|u| !u.is_empty());
        card().child(heading("t-discord", t("Notifications Discord")).mb(px(8.))).child(hint(t("Envoie un message dans un salon Discord quand un joueur arrive ou part (avec le nombre de connectés) et quand le serveur s'allume ou s'arrête.")).mb(px(8.)))
            .child(match &v.webhook {
                Some(u) => row().mb(px(8.)).child(tag("discord-ok", t("Connecté"), Tone::Good)).child(hint(u.clone()).flex_1().min_w_0().truncate()),
                None => hint(t("Dans Discord : Paramètres du salon › Intégrations › Webhooks › Nouveau webhook › Copier l'URL du webhook, puis colle-la ici.")).mb(px(8.)),
            })
            .child(label(if known { t("Changer d'URL de webhook (facultatif)") } else { t("URL du webhook") }).mt_0()).child(self.show(&p.hook, t("URL du webhook"), "https://discord.com/api/webhooks/…", cx))
            .child(self.check("d-joueurs", on.0, true, t("Arrivées et départs des joueurs (avec le nombre de connectés)"), cx, |me, v, _, _| me.p().hook_on.0 = v).mt(px(10.)))
            .child(self.check("d-etat", on.1, true, t("Serveur allumé, arrêté ou planté"), cx, |me, v, _, _| me.p().hook_on.1 = v).mt(px(6.)))
            .child(row().mt(px(10.)).child(self.btn("d-test", t("Envoyer un test"), Kind::Plain, !busy && (known || typed), cx, move |me, _, cx| {
                    let (m, id, u) = (me.core.m.clone(), me.id(), url(me, cx));
                    me.act(cx, t("Message de test envoyé : regarde ton salon Discord."), async move { m.test_discord(&id, u.as_deref()).await });
                }))
                .when(known, |d| d.child(self.btn("d-non", t("Déconnecter"), Kind::Plain, !busy, cx, move |me, _, cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, t("Notifications Discord désactivées."), async move { m.set_discord(&id, Some(""), on.0, on.1).await }) })))
                .child(grow())
                .child(self.btn("d-ok", t("Enregistrer"), Kind::Primary, !busy && dirty && (known || typed), cx, move |me, _, cx| {
                    let (m, id, u, on) = (me.core.m.clone(), me.id(), url(me, cx), me.p().hook_on);
                    let key = id.clone();
                    me.run(&key, cx, async move { m.set_discord(&id, u.as_deref(), on.0, on.1).await }, |me, r, cx| match r {
                        Ok(()) => { if let Some(p) = &me.panel { p.hook.clone().update(cx, |i, cx| i.set_text("", cx)); } me.done(t("Notifications Discord enregistrées."), cx) }
                        Err(e) => me.fail(e, cx),
                    });
                })))
    }

    fn command(&mut self, cx: &mut Cx) {
        let Some(p) = &mut self.panel else { return };
        let text = p.console.cmd.read(cx).text().to_owned();
        if text.trim().is_empty() { return; }
        let id = self.id();
        match self.core.m.command(&id, &text) {
            Ok(()) => {
                let c = &mut self.p().console;
                c.past.retain(|x| *x != text);
                c.past.insert(0, text);
                c.past.truncate(50);
                c.at = None;
                c.list.scroll_to_end();
                c.cmd.clone().update(cx, |i, cx| i.set_text("", cx));
            }
            Err(e) => self.fail(e, cx),
        }
    }

    fn recall(&mut self, up: bool, cx: &mut Cx) {
        let c = &mut self.p().console;
        c.at = match (c.at, up) { (None, true) => Some(0), (Some(i), true) => Some(i + 1), (Some(i), false) if i > 0 => Some(i - 1), _ => None }.map(|i| i.min(c.past.len().saturating_sub(1))).filter(|_| !c.past.is_empty());
        let s = c.at.map(|i| c.past[i].clone()).unwrap_or_default();
        c.cmd.clone().update(cx, |i, cx| i.set_text(&s, cx));
    }

    fn console(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(p) = &self.panel else { return div() };
        let on = matches!(v.status, Status::Running | Status::Starting);
        let c = &p.console;
        let out = div().flex_1().min_h_0().bg(rgb(INK)).text_color(rgb(CREAM)).rounded(px(18.)).font_family(FONTS.2).text_size(px(12.5)).px(px(12.)).py(px(10.)).text_left().map(|d| {
            if c.lines.is_empty() { return d.child(hint(t("La console est vide. Démarre le serveur pour voir ses messages ici.")).text_color(rgb(MIST))); }
            let row = cx.processor(|me: &mut Server, i: usize, _, _| {
                let Some(l) = me.panel.as_ref().and_then(|p| p.console.lines.get(i)) else { return div().into_any_element() };
                let color = match l.stream {
                    Stream::App => 0x9ff5d6,
                    Stream::Err => 0xff9c92,
                    _ if l.text.contains("ERROR") || l.text.contains("Exception") => 0xff9c92,
                    _ if l.text.contains("WARN") => 0xffd093,
                    _ => CREAM,
                };
                div().w_full().text_color(rgb(color)).child(SharedString::from(if l.text.is_empty() { " ".into() } else { l.text.clone() })).into_any_element()
            });
            d.child(list(c.list.clone(), row).size_full())
        });
        let ask = if on { t("Commande (ex : list, whitelist add Pseudo, say Bonjour) (↑ et ↓ : commandes précédentes)") } else { t("Le serveur est éteint") };
        let field = grow().when(!on, |d| d.opacity(0.5)).on_key_down(cx.listener(|me, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() { "up" => me.recall(true, cx), "down" => me.recall(false, cx), _ => {} })).child(self.show(&c.cmd, t("Console"), ask, cx));
        div().flex_1().min_h_0().px(px(22.)).pt(px(14.)).pb(px(18.)).flex().flex_col().child(out)
            .child(row().mt(px(10.)).child(field).child(self.btn("envoyer", t("Envoyer"), Kind::Primary, on, cx, |me, _, cx| me.command(cx))).child(self.btn("copier-console", t("Copier"), Kind::Plain, !c.lines.is_empty(), cx, |me, _, cx| {
                let all = me.p().console.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(all));
                me.done(tf("{0} copié.", &[&t("Console")]), cx);
            })))
            .when(v.whitelist, |d| d.child(hint(format!("{} {}.", t("Rappel : la whitelist est active. Pour te connecter, tape"), t("whitelist add TonPseudo"))).mt(px(6.))))
    }
}
