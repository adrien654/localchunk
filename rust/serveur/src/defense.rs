//! Onglet Anti-cheat : protections, anti-xray, GrimAC, CoreProtect.
use crate::app::*;
use crate::tabs::when;
use gpui::{Div, SharedString, Window, div, prelude::*, px, rgb};
use lc_gestion::anticheat::{GrimMode, Protections};
use lc_gestion::content::Kind as What;
use lc_gestion::manage::{Act, AntiCheat};
use lc_gestion::manager::View;
use lc_gestion::model::{ServerType, Status};
use lc_interface::i18n::{t, tf};
use lc_interface::widgets::*;

const TIMES: [&str; 6] = ["30m", "1h", "6h", "1d", "3d", "1w"];
const MODES: [GrimMode; 3] = [GrimMode::Alert, GrimMode::Kick, GrimMode::Ban];

pub struct Defense {
    state: Option<AntiCheat>,
    saved: Protections,
    want: Protections,
    afk: Input,
    grim: usize,
    threshold: Input,
    user: Input,
    time: usize,
    out: Option<Vec<String>>,
}

impl Defense {
    pub fn new(cx: &mut Cx) -> Self {
        Self { state: None, saved: Protections::default(), want: Protections::default(), afk: input("afk", "15", 4, cx), grim: 0, threshold: input("seuil", "50", 4, cx), user: input("co-pseudo", "", 16, cx), time: 1, out: None }
    }
    /// Protections choisies à l'écran.
    fn chosen(&self, cx: &gpui::App) -> Protections {
        let min = self.afk.read(cx).text().trim().parse::<u32>().unwrap_or(15).clamp(1, 1440);
        Protections { afk_minutes: if self.want.afk_minutes > 0 { min } else { 0 }, ..self.want.clone() }
    }
}

fn badge_of(live: bool, waiting: bool, label: SharedString, id: &'static str) -> gpui::Stateful<Div> {
    if live { tag(id, label, Tone::Good) } else if waiting { tag(id, t("En attente de redémarrage"), Tone::Warn) } else { tag(id, t("Inactif"), Tone::Plain) }
}

impl Server {
    pub fn load_defense(&mut self, cx: &mut Cx) {
        let (m, id) = (self.core.m.clone(), self.id());
        self.read(cx, async move { Ok((m.anticheat(&id)?, m.protections(&id)?)) }, |me, r, cx| match r {
            Ok((a, p)) => {
                let Some(d) = me.panel.as_mut().map(|p| &mut p.defense) else { return };
                if let Some(g) = a.grim_mode { d.grim = MODES.iter().position(|m| *m == g).unwrap_or(0); }
                d.state = Some(a);
                // Des cases modifiées mais pas encore enregistrées restent comme l'utilisateur les a mises.
                if d.want == d.saved {
                    let afk = d.afk.clone();
                    if p.afk_minutes > 0 { let n = p.afk_minutes.to_string(); afk.update(cx, |i, cx| i.set_text(&n, cx)); }
                    let d = &mut me.p().defense;
                    (d.saved, d.want) = (p.clone(), p);
                }
            }
            Err(e) => me.fail(e, cx),
        });
    }

    /// Avertissement avant d'installer : c'est du code exécuté sur ce PC.
    fn ask_tool(&mut self, name: &'static str, project: &'static str, extra: SharedString, w: &mut Window, cx: &mut Cx) {
        let kind = self.view().map(|v| if v.cfg.kind.plugins() || (v.cfg.hybrid.is_some() && project != "ledger") { What::Plugin } else { What::Mod });
        let mut a = Ask::new(tf("Installer {0} ?", &[name]), t("Installer"), move |me, _, _, cx| {
            let (m, id) = (me.core.m.clone(), me.id());
            me.act(cx, tf("{0} installé : démarre le serveur.", &[name]), async move { m.install_content(&id, project, kind).await });
        })
        .say(Look::Warn, t("C'est du code qui va s'exécuter sur ton PC, avec tes droits. Il vient de Modrinth et son empreinte SHA-512 est vérifiée, mais son contenu ne peut pas être inspecté."))
        .say(Look::Normal, t("Un backup complet est fait avant l'installation."));
        if !extra.is_empty() { a = a.say(Look::Warn, extra); }
        self.ask(a, w, cx);
    }

    fn protections(&self, v: &View, d: &Defense, cx: &mut Cx) -> Div {
        let p = &d.want;
        let row_of = |id: &'static str, on: bool, name: &str, why: &str, cx: &mut Cx, set: fn(&mut Protections, bool)| {
            self.check(id, on, true, format!("{} : {}", t(name), t(why)), cx, move |me, on, _, _| set(&mut me.p().defense.want, on)).mt(px(8.)).into_any_element()
        };
        let mut rows = vec![
            row().mt(px(8.)).child(self.check("p-afk", p.afk_minutes > 0, true, format!("{} : {}", t("Anti-AFK"), t("expulse un joueur inactif après (minutes)")), cx, |me, on, _, _| me.p().defense.want.afk_minutes = u32::from(on)).flex_none()).child(div().w(px(80.)).child(self.show(&d.afk, t("Minutes"), "15", cx))).into_any_element(),
            row_of("p-vol", p.anti_fly, "Anti-vol (fly)", "expulse un joueur qui vole sans y être autorisé (à décocher pour les mods de jetpack)", cx, |p, on| p.anti_fly = on),
            row_of("p-chat", p.secure_chat, "Chat signé obligatoire", "empêche l'usurpation de messages", cx, |p, on| p.secure_chat = on),
            row_of("p-liste", p.hide_players, "Cacher la liste des joueurs", "les scanners de serveurs ne voient pas qui est connecté", cx, |p, on| p.hide_players = on),
        ];
        if let Some(on) = p.packet_limiter { rows.push(row_of("p-paquets", on, "Limiteur de paquets", "bloque le spam de paquets (crash, macros) — Paper", cx, |p, on| p.packet_limiter = Some(on))); }
        if let Some(on) = p.item_obfuscation { rows.push(row_of("p-objets", on, "Masquage des objets", "cache enchantements/durabilité des objets des autres joueurs (anti-ESP) — Paper", cx, |p, on| p.item_obfuscation = Some(on))); }
        if let Some(on) = p.anti_seed { rows.push(row_of("p-seed", on, "Anti-seed-cracking", "structures placées avec des seeds aléatoires (nouveaux chunks seulement) — Paper", cx, |p, on| p.anti_seed = Some(on))); }
        let changed = d.chosen(cx) != d.saved;
        card().child(heading("t-protections", t("Protections (décochables)"))).children(rows)
            .when(v.cfg.kind.plugins() && p.packet_limiter.is_none(), |x| x.child(hint(t("Les options Paper apparaîtront après un premier démarrage du serveur.")).mt(px(8.))))
            .child(row().mt(px(10.)).child(self.btn("p-ok", t("Enregistrer"), Kind::Primary, changed && !self.working(&v.cfg.id), cx, |me, _, cx| {
                let (m, id, want) = (me.core.m.clone(), me.id(), me.p().defense.chosen(cx));
                me.p().defense.want = me.p().defense.saved.clone();
                me.act(cx, t("Protections enregistrées (appliquées au prochain démarrage)."), async move { m.set_protections(&id, want).await });
            })))
    }

    pub fn defense(&self, v: &View, cx: &mut Cx) -> Div {
        let Some((d, s)) = self.panel.as_ref().and_then(|p| Some((&p.defense, p.defense.state.as_ref()?))) else { return hint(t("Chargement…")) };
        let free = stopped(v) && !v.busy && !self.working(&v.cfg.id);
        let hybrid = v.cfg.hybrid.as_ref();
        let supported = v.cfg.kind.plugins() || hybrid.is_some();
        let mut page = div().child(self.protections(v, d, cx));
        if let Some(h) = hybrid {
            page = page.child(warn().child(text(tf("Serveur hybride ({0}) : GrimAC et CoreProtect peuvent fonctionner, mais leur compatibilité avec les mods n'est pas garantie. CoreProtect n'enregistre pas toujours les blocs modifiés par des mods (machines, explosions moddées…). L'anti-xray de Paper n'est pas disponible.", &[crate::content::hybrid_name(h.kind)]))));
        }
        if !s.risky.is_empty() {
            page = page.child(warn().child(text(tf("Ces mods modifient les mouvements ou les combats : un anti-cheat risque de signaler à tort des joueurs honnêtes (faux positifs) : {0}. Garde les sanctions en « alertes uniquement ».", &[&s.risky.join(", ")]))));
        }
        if !supported { return self.other_tools(v, page, free, cx); }
        if s.xray { page = page.child(self.xray(v, s, free, cx)); }
        page.child(self.grim(v, d, s, free, cx)).child(self.grim_log(v, s, cx)).child(self.core_protect(v, d, s, free, cx))
    }

    /// Serveur sans plugins : ce qui existe à la place.
    fn other_tools(&self, v: &View, page: Div, free: bool, cx: &mut Cx) -> Div {
        let why = match v.cfg.kind {
            ServerType::Vanilla => t("Le serveur Vanilla n'a ni anti-xray ni plugins : passe-le sur Paper (onglet Plugins) pour activer ces protections."),
            ServerType::Fabric => t("Serveur Fabric : l'anti-xray de Paper n'existe pas ici. Alternatives possibles ci-dessous."),
            k => tf("Serveur {0} : aucun anti-cheat fiable n'existe en mod pour ce loader. La seule option est d'activer les plugins (serveur hybride).", &[k.label()]),
        };
        let has = |p: &str| v.cfg.content_snapshot.as_ref().is_some_and(|h| h.keys().any(|k| k.rsplit('/').next().unwrap_or("").to_lowercase().starts_with(p)));
        let tool = |name: SharedString, text_of: &str, on: bool| card().child(row().child(title(name.clone(), 3, name).text_size(px(16.)).flex_1()).when(on, |d| d.child(tag("installe", t("Installé"), Tone::Good)))).child(hint(t(text_of)).my(px(6.)));
        let fabric = v.cfg.kind == ServerType::Fabric;
        page.child(info().child(text(why))).when(fabric, |x| {
            let (a, b) = (has("grim"), has("ledger"));
            x.child(tool(t("GrimAC pour Fabric"), "Même anti-cheat que sur Paper, en version mod. Uniquement en version alpha (pas encore stable) sur Modrinth : à tester avec prudence, en alertes seules.", a).when(!a, |d| d.child(row().child(self.btn("grim-mod", t("Installer…"), Kind::Plain, free, cx, |me, w, cx| me.ask_tool("GrimAC", "grimac", t("Version alpha : pas encore stable."), w, cx))))))
                .child(tool(t("Ledger (équivalent de CoreProtect)"), "Mod côté serveur qui enregistre qui pose ou casse chaque bloc, avec retour arrière (commandes /ledger en jeu).", b).when(!b, |d| d.child(row().child(self.btn("ledger", t("Installer…"), Kind::Plain, free, cx, |me, w, cx| me.ask_tool("Ledger", "ledger", SharedString::default(), w, cx))))))
        })
        .when(v.cfg.kind.mods(), |x| x.child(tool(t("Activer les plugins (serveur hybride)"), "Permet d'utiliser GrimAC et CoreProtect en plugins, avec tes mods. Compatibilité non garantie : test obligatoire sur une copie du monde (onglet Plugins).", false).child(hint(t("Va dans l'onglet Plugins de ce serveur.")))))
    }

    fn xray(&self, v: &View, s: &AntiCheat, free: bool, cx: &mut Cx) -> Div {
        let mode = s.overworld.unwrap_or(0);
        let one = |id: &'static str, n: u8, label: &str, said: SharedString, cx: &mut Cx| self.btn(id, t(label), if mode == n && n > 0 { Kind::Primary } else { Kind::Plain }, free && mode != n, cx, move |me, _, cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, said.clone(), async move { m.set_xray(&id, n).await }) });
        card().child(row().mb(px(8.)).child(heading("t-xray", t("Anti-xray (intégré à Paper)")).flex_1()).child(badge_of(mode > 0 && s.xray_live, mode > 0, tf("Actif (vérifié), mode {0}", &[&mode.to_string()]), "xray")))
            .map(|c| if s.worlds {
                c.child(row().flex_wrap().child(one("xray-1", 1, "Mode 1, léger (recommandé)", tf("Anti-xray mode {0} configuré : redémarre le serveur.", &["1"]), cx)).child(one("xray-2", 2, "Mode 2, renforcé", tf("Anti-xray mode {0} configuré : redémarre le serveur.", &["2"]), cx)).child(one("xray-0", 0, "Désactiver", t("Anti-xray désactivé."), cx)))
                    .child(hint(tf("Le mode 2 est plus efficace mais consomme plus de CPU. {0}", &[&if stopped(v) { SharedString::default() } else { t("Arrête le serveur pour changer ce réglage.") }])).mt(px(6.)))
            } else {
                c.child(info().mb_0().child(text(t("Démarre le serveur une première fois (puis arrête-le) : Paper crée alors les fichiers de configuration du monde."))))
            })
    }

    fn grim(&self, v: &View, d: &Defense, s: &AntiCheat, free: bool, cx: &mut Cx) -> Div {
        let head = card().child(row().mb(px(8.)).child(heading("t-grim", t("GrimAC (vol, vitesse, killaura, portée)")).flex_1()).child(badge_of(s.grim_live, s.grim.is_some(), t("Actif (vérifié)"), "grim")));
        if s.grim.is_none() { return head.child(row().child(self.btn("grim-installer", t("Installer GrimAC"), Kind::Primary, free, cx, |me, w, cx| me.ask_tool("GrimAC", "grimac", SharedString::default(), w, cx)))); }
        let Some(mode) = s.grim_mode else { return head.child(info().mb_0().child(text(t("Démarre le serveur une fois : GrimAC crée alors sa configuration, que tu pourras régler ici.")))) };
        let loaded = v.cfg.last_plugins.iter().any(|p| p.eq_ignore_ascii_case("GrimAC"));
        let now = match mode { GrimMode::Alert => t("alertes uniquement"), GrimMode::Kick => t("expulsion automatique"), GrimMode::Ban => t("bannissement automatique") };
        let pick = d.grim;
        let limit = d.threshold.read(cx).text().trim().parse::<u32>().ok().filter(|n| (5..=1000).contains(n));
        let apply = move |me: &mut Server, cx: &mut Cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, t("Sanctions GrimAC enregistrées : redémarre le serveur."), async move { m.set_grim(&id, MODES[pick], limit.unwrap_or(50)).await }) };
        head.child(div().text_size(px(12.5)).mb(px(8.)).child(text(format!("{} {}{} {now}.", t("Plugin"), if v.cfg.last_ready_at.is_none() { t("pas encore démarré") } else if loaded { t("chargé au dernier démarrage") } else { t("pas chargé au dernier démarrage (regarde la console)") }, tf(". Sanctions actuelles :{0}", &[""])))))
            .child(row().flex_wrap().child(div().w(px(290.)).child(self.select("grim-mode", t("Sanctions"), pick, vec![(t("Alertes uniquement (recommandé)"), true), (t("Expulser automatiquement"), true), (t("Bannir automatiquement"), true)], true, cx, |me, i, _, _| me.p().defense.grim = i)))
                .when(pick > 0, |r| r.child(hint(t("à partir de"))).child(div().w(px(80.)).child(self.show(&d.threshold, t("alertes"), "50", cx))).child(hint(t("alertes"))))
                .child(self.btn("grim-ok", t("Appliquer"), Kind::Plain, free && limit.is_some(), cx, move |me, w, cx| {
                    if pick != 2 { return apply(me, cx); }
                    me.ask(Ask::new(t("Bannissement automatique ?"), t("Activer le ban automatique"), move |me, _, _, cx| apply(me, cx)).danger()
                        .say(Look::Normal, t("Un anti-cheat peut se tromper (faux positifs avec une mauvaise connexion ou certains mods côté joueur). Un joueur innocent pourrait être banni sans que tu sois là. Les alertes seules sont recommandées.")), w, cx);
                })))
    }

    fn grim_log(&self, v: &View, s: &AntiCheat, cx: &mut Cx) -> Div {
        let on = v.status == Status::Running && !self.working(&v.cfg.id);
        let punish = |me: &mut Server, act: Act, who: String, why: SharedString, said: SharedString, cx: &mut Cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, said, async move { m.player(&id, act, &who, &why).await }) };
        let rows: Vec<_> = s.alerts.iter().take(100).enumerate().map(|(i, a)| {
            let (p1, p2, c1, c2) = (a.player.clone(), a.player.clone(), a.check.clone(), a.check.clone());
            line(i == 0).text_size(px(13.)).child(col(135.).text_color(rgb(ASH)).child(when(&a.at))).child(col(150.).font_weight(gpui::FontWeight::SEMIBOLD).child(a.player.clone())).child(grow().child(a.check.clone()))
                .child(self.btn(("grim-kick", i), t("Kick"), Kind::Plain, on, cx, move |me, _, cx| punish(me, Act::Kick, p1.clone(), tf("Triche suspectée ({0})", &[&c1]), tf("{0} expulsé.", &[&p1]), cx)))
                .child(self.btn(("grim-ban", i), t("Ban"), Kind::Danger, on, cx, move |me, _, cx| punish(me, Act::Ban, p2.clone(), tf("Triche ({0})", &[&c2]), tf("{0} banni.", &[&p2]), cx)))
        }).collect();
        card().child(row().mb(px(8.)).child(heading("t-journal", tf("Journal des alertes ({0})", &[&s.alerts.len().to_string()])).flex_1()).when(!rows.is_empty(), |d| d.child(self.btn("vider", t("Vider"), Kind::Plain, true, cx, |me, _, cx| { let (m, id) = (me.core.m.clone(), me.id()); me.act(cx, t("Journal vidé."), async move { m.clear_grim(&id) }) }))))
            .when(rows.is_empty(), |d| d.child(hint(t("Aucune alerte.")))).children(rows)
    }

    fn core_protect(&self, v: &View, d: &Defense, s: &AntiCheat, free: bool, cx: &mut Cx) -> Div {
        let head = card().child(row().mb(px(8.)).child(heading("t-coreprotect", t("CoreProtect (historique des blocs et retour arrière)")).flex_1()).child(badge_of(s.core_live, s.core_protect.is_some(), t("Actif (chargé au dernier démarrage)"), "coreprotect")));
        if s.core_protect.is_none() { return head.child(row().child(self.btn("cp-installer", t("Installer CoreProtect"), Kind::Primary, free, cx, |me, w, cx| me.ask_tool("CoreProtect", "coreprotect", SharedString::default(), w, cx)))); }
        let user = d.user.read(cx).text().trim().to_owned();
        let on = v.status == Status::Running && (3..=16).contains(&user.len()) && !self.working("coreprotect");
        let ask = |me: &mut Server, undo: bool, cx: &mut Cx| {
            let (m, id, d) = (me.core.m.clone(), me.id(), &me.p().defense);
            let (user, time) = (d.user.clone(), TIMES[d.time]);
            let user = user.read(cx).text().trim().to_owned();
            // Tout le monde : un retour arrière limité à un rayon n'a pas de centre depuis la console.
            let from = id.clone();
            me.run("coreprotect", cx, async move { m.core_protect(&id, undo, &user, time, "#global").await }, move |me, r, cx| match r { _ if me.id() != from => {} Ok(l) => if let Some(p) = &mut me.panel { p.defense.out = Some(l) }, Err(e) => me.fail(e, cx) });
        };
        let span = |s: &str| tf("dernières {0}", &[&s.replace('m', " min").replace('h', " h").replace('d', " j").replace('w', " sem.")]);
        let who = user.clone();
        head.child(row().flex_wrap().child(div().w(px(200.)).child(self.show(&d.user, t("Pseudo du joueur"), t("Pseudo du joueur"), cx))).child(div().w(px(170.)).child(self.select("cp-temps", t("Période"), d.time, TIMES.iter().map(|s| (span(s), true)).collect(), true, cx, |me, i, _, _| me.p().defense.time = i)))
                .child(self.btn("cp-voir", t("Voir l'historique"), Kind::Plain, on, cx, move |me, _, cx| ask(me, false, cx)))
                .child(self.btn("cp-annuler", t("Annuler ses modifications…"), Kind::Danger, on, cx, move |me, w, cx| {
                    me.ask(Ask::new(tf("Annuler les modifications de {0} ?", &[&who]), t("Annuler ses modifications"), move |me, _, _, cx| ask(me, true, cx)).danger()
                        .say(Look::Normal, tf("Tous les blocs posés ou cassés par {0} pendant cette période, partout dans le monde, seront remis comme avant.", &[&who])), w, cx);
                })))
            .when(v.status != Status::Running, |x| x.child(hint(t("Le serveur doit être allumé.")).mt(px(6.))))
            .children(d.out.as_ref().map(|l| div().id("cp-reponse").mt(px(8.)).h(px(220.)).overflow_y_scroll().bg(rgb(0x121418)).rounded(px(3.)).p(px(10.)).font_family(FONTS.2).text_size(px(12.5)).text_left().map(|x| if l.is_empty() { x.child(t("Aucune réponse.")) } else { x.children(l.iter().map(|s| div().child(s.clone()))) })))
    }
}
