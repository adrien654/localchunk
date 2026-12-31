use crate::app::*;
use crate::tabs::choose;
use gpui::{Div, SharedString, div, prelude::*, px, rgb};
use lc_coeur::presence::Presence;
use lc_coeur::update::{self, Ready, Status, Updater};
use lc_gestion::fs_safe::{read_json, write_json};
use lc_gestion::playit::{self, Phase, Playit};
use lc_gestion::{err, startup, system};
use lc_gestion::text::Result;
use lc_interface::i18n::{t, tf};
use lc_interface::theme::Choice;
use lc_interface::widgets::*;
use std::path::Path;

const PROJECT: &str = "https://github.com/adrien654/localchunk";
const NOTICES: &str = "https://github.com/adrien654/localchunk/blob/main/THIRD_PARTY_NOTICES.txt";

pub fn language(data: &Path) -> String {
    let kept = read_json::<serde_json::Value>(&data.join("language.json")).ok().flatten().and_then(|v| v["lang"].as_str().map(str::to_owned));
    kept.unwrap_or_else(|| sys_locale::get_locale().unwrap_or_default())
}

pub fn keep_language(data: &Path, lang: &str) -> Result<()> {
    write_json(&data.join("language.json"), &serde_json::json!({ "lang": lang }))
}

const WELCOME: &str = "welcome.json";

pub fn first_time(data: &Path) -> bool {
    !data.join(WELCOME).is_file()
}

pub struct Prefs {
    pub update: Updater,
    presence: Presence,
    wanted: bool,
}

impl Prefs {
    pub fn load(data: &Path) -> Self {
        Self { update: Updater::new("serveur", env!("CARGO_PKG_VERSION"), data.into()), presence: Presence::new(data.into()), wanted: false }
    }
}

impl Server {
    pub fn start_updates(&mut self, cx: &mut Cx) {
        let mut seen = self.prefs.update.subscribe();
        if !self.welcome { self.go_online(); }
        cx.spawn(async move |this, cx| while seen.changed().await.is_ok() { if this.update(cx, |_, cx| cx.notify()).is_err() { return; } }).detach();
    }

    fn go_online(&self) {
        if !cfg!(feature = "essai") {
            self.core.rt.spawn(self.prefs.update.clone().run());
            self.core.rt.spawn(self.prefs.presence.clone().run());
        }
    }

    pub fn end_welcome(&mut self, cx: &mut Cx) {
        if !self.welcome { return; }
        self.welcome = false;
        if let Err(e) = write_json(&self.core.m.0.paths.data.join(WELCOME), &serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })) { self.fail(e, cx); }
        self.go_online();
        cx.notify();
    }

    pub fn welcome_view(&self, cx: &mut Cx) -> Div {
        let s = self.core.m.settings();
        let busy = self.working("parametres");
        let empty = self.list.is_empty();
        let part = |d: Div| d.py(px(12.)).border_t_1().border_color(rgb(sand()));
        let body = div().flex().flex_col()
            .child(row().gap(px(16.)).mb(px(10.)).child(logo(72.)).child(hint(t("Quelques réglages pour commencer. Tu pourras tous les changer plus tard dans les Paramètres.")).flex_1().min_w_0().text_size(px(14.))))
            .child(part(row()).child(grow().child(text(t("Langue")))).child(div().w(px(220.)).child(self.languages("langue-debut", cx))))
            .child(part(div()).child(text(t("Dossier des backups"))).child(row().mt(px(6.)).child(grow().font_family(FONTS.2).text_size(px(12.5)).truncate().child(s.backups_root.display().to_string())).child(self.backups_button("debut-backups", !busy, cx)))
                .child(hint(t("Un disque dur externe est idéal : si ton PC tombe en panne, tes mondes sont ailleurs. L'application te prévient si le disque n'est pas branché ou s'il manque de place.")).mt(px(6.))))
            .child(part(div()).flex().flex_col().gap(px(10.)).child(self.notify_check("debut-notifications", s.notifications, !busy, cx)).child(self.auto_check("debut-maj", cx)).child(self.presence_check("debut-profil", cx)))
            .child(hint(t("Pour jouer ensemble, l'hôte et les joueurs doivent tous avoir la version 2 de LocalChunk.")).mt(px(4.)))
            .child(row_end().mt(px(18.)).child(self.btn("debut-ok", t("Commencer"), if empty { Kind::Plain } else { Kind::Primary }, true, cx, |me, _, cx| me.end_welcome(cx)))
                .when(empty, |d| d.child(self.btn("debut-creer", t("Créer mon premier serveur"), Kind::Primary, true, cx, |me, w, cx| { me.end_welcome(cx); me.open_wizard(w, cx) }))));
        self.dialog(t("Bienvenue"), body)
    }

    fn backups_button(&self, id: &'static str, on: bool, cx: &mut Cx) -> gpui::Stateful<Div> {
        self.btn(id, t("Changer…"), Kind::Plain, on, cx, |_, _, cx| choose(true, cx, |me, p, cx| {
            let m = me.core.m.clone();
            me.run("parametres", cx, async move { m.set_backups_root(p).await }, |me, r, cx| match r { Ok(()) => me.toast(Tone::Good, t("Dossier des backups modifié."), t("Les nouveaux backups iront là. Les anciens restent dans l'ancien dossier."), cx), Err(e) => me.fail(e, cx) });
        }))
    }
    fn notify_check(&self, id: &'static str, on: bool, enabled: bool, cx: &mut Cx) -> gpui::Stateful<Div> {
        self.check(id, on, enabled, t(if cfg!(windows) { "Notifications Windows" } else { "Notifications" }), cx, |me, on, _, cx| {
            let m = me.core.m.clone();
            me.run("parametres", cx, async move { m.set_notifications(on).await }, move |me, r, cx| match r { Ok(()) => me.done(if on { t("Notifications activées.") } else { t("Notifications désactivées.") }, cx), Err(e) => me.fail(e, cx) });
        })
    }
    fn startup_check(&self, id: &'static str, cx: &mut Cx) -> gpui::Stateful<Div> {
        self.check(id, startup::on(crate::STARTUP), true, t("Ouvrir LocalChunk au démarrage du PC (fenêtre réduite)"), cx, |me, on, _, cx| match startup::set(crate::STARTUP, on) {
            Ok(()) => me.done(if on { t("Lancement au démarrage activé.") } else { t("Lancement au démarrage désactivé.") }, cx),
            Err(e) => me.fail(err!("Le lancement au démarrage n'a pas pu être modifié : {0}", e; "Réessaie."), cx),
        })
    }
    fn auto_check(&self, id: &'static str, cx: &mut Cx) -> gpui::Stateful<Div> {
        let on = self.prefs.update.subscribe().borrow().auto;
        self.check(id, on, true, t("Mises à jour automatiques (téléchargées en arrière-plan, installées à la fermeture de l'application)"), cx, |me, on, _, cx| if let Err(e) = me.prefs.update.set_auto(on) { me.fail(e, cx) })
    }
    fn presence_check(&self, id: &'static str, cx: &mut Cx) -> gpui::Stateful<Div> {
        self.check(id, self.prefs.presence.on(), true, t("Afficher LocalChunk sur mon profil Discord"), cx, |me, on, _, cx| if let Err(e) = me.prefs.presence.set(on) { me.fail(e, cx) })
    }

    pub fn update_waiting(&self) -> bool {
        let auto = self.prefs.update.subscribe().borrow().auto;
        self.prefs.update.ready().is_some() && (auto || self.prefs.wanted)
    }
    pub fn take_update(&self) -> Option<Ready> {
        self.prefs.update.ready().filter(|_| self.update_waiting())
    }

    pub fn settings(&self, cx: &mut Cx) -> Div {
        let s = self.core.m.settings();
        let busy = self.working("parametres");
        let set = |me: &mut Server, ok: SharedString, cx: &mut Cx, job: std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send>>| me.run("parametres", cx, job, move |me, r, cx| match r { Ok(()) => if !ok.is_empty() { me.done(ok, cx) }, Err(e) => me.fail(e, cx) });
        let root = s.backups_root.clone();
        let keep = [3usize, 5, 10, 20, 30, 50, 100];
        let mut counts: Vec<usize> = keep.to_vec();
        if !counts.contains(&s.retention) { counts.push(s.retention); counts.sort_unstable(); }
        let at = counts.iter().position(|n| *n == s.retention).unwrap_or(0);
        let options = counts.iter().map(|n| (tf("{0} backups", &[&n.to_string()]), true)).collect();
        let backups = card().child(heading("t-backups", t("Dossier des backups")).mb(px(8.))).child(row().child(grow().font_family(FONTS.2).text_size(px(12.5)).child(root.display().to_string()))
                .child(self.backups_button("b-changer", !busy, cx))
                .child(self.btn("b-ouvrir", t("Ouvrir"), Kind::Plain, true, cx, move |_, _, cx| { let _ = std::fs::create_dir_all(&root); cx.open_with_system(&root) })))
            .child(hint(t("Un disque dur externe est idéal : si ton PC tombe en panne, tes mondes sont ailleurs. L'application te prévient si le disque n'est pas branché ou s'il manque de place.")).mt(px(6.)));
        let notes = card().child(self.startup_check("demarrage", cx)).child(hint(t("Tes serveurs ne démarrent pas tout seuls : tu gardes le choix de les ouvrir.")).mt(px(4.)).mb(px(10.))).child(self.notify_check("notifications", s.notifications, !busy, cx));
        let profile = card().child(self.presence_check("profil", cx)).child(hint(t("Affiche seulement le nom LocalChunk, le logo et le temps écoulé. Le nom des serveurs, les codes et les joueurs ne sont jamais montrés.")).mt(px(4.)));
        let retention = card().child(heading("t-retention", t("Rétention des backups")).mb(px(8.))).child(row().gap(px(14.)).child(grow().text_size(px(12.5)).child(text(t("Nombre de backups gardés par serveur (les plus anciens sont supprimés automatiquement ; les backups épinglés ne sont jamais supprimés)."))))
            .child(div().w(px(150.)).child(self.select("retention", t("Rétention des backups"), at, options, !busy, cx, move |me, i, _, cx| { let (m, n) = (me.core.m.clone(), counts[i]); set(me, t("Rétention modifiée."), cx, Box::pin(async move { m.set_retention(n).await })) }))));
        let folder = card().child(heading("t-serveurs", t("Dossier des serveurs")).mb(px(6.))).child(div().font_family(FONTS.2).text_size(px(12.5)).child(self.core.m.0.paths.servers.display().to_string()));
        let ram = hint(tf("Version {0}. {1} Go de RAM, dont {2} Go toujours réservés à Windows.", &[env!("CARGO_PKG_VERSION"), &format!("{:.0}", system::total_ram_mb() as f32 / 1024.0), &(system::RESERVED_RAM_MB / 1024).to_string()]));
        div().size_full().flex().flex_col().child(self.heading(t("Paramètres"), t("Réglages de l'application (valables pour tous les serveurs)"))).child(
            scroller("parametres-contenu")
                .child(card().child(heading("t-langue", if lc_interface::i18n::current().0 == "en" { t("Langue") } else { format!("{} · Language", t("Langue")).into() }).mb(px(8.))).child(row().child(grow().child(hint(t("Langue de l'application")))).child(div().w(px(220.)).child(self.languages("langue-2", cx)))))
                .child(self.appearance(cx)).child(self.about(cx)).when(Playit::available(), |d| d.child(self.playit(s.playit_enabled, busy, cx))).child(backups).child(notes).child(profile).child(retention).child(folder)
                .child(card().child(heading("t-apropos", t("À propos")).mb(px(6.))).child(ram)),
        )
    }

    fn appearance(&self, cx: &mut Cx) -> Div {
        let at = Choice::ALL.iter().position(|c| c.0 == self.theme.choice).unwrap_or(0);
        let options = Choice::ALL.iter().map(|c| (t(c.1), true)).collect();
        card().child(heading("t-theme", t("Thème")).mb(px(8.))).child(row().child(grow().child(hint(t("Apparence de l'application")))).child(div().w(px(220.)).child(self.select("theme", t("Thème"), at, options, true, cx, |me, i, _, cx| {
            let kept = me.theme.set(Choice::ALL[i].0);
            me.theme.apply(cx);
            if let Err(e) = kept { me.fail(e.into(), cx); }
        }))))
    }

    fn about(&self, cx: &mut Cx) -> Div {
        let u = self.prefs.update.subscribe().borrow().clone();
        let tone = match u.status { Status::UpToDate => Tone::Good, Status::Ready => Tone::Warn, _ => Tone::Plain };
        let state: SharedString = match (&u.status, &u.available) { (Status::Ready, Some(v)) => tf("Version {0} prête", &[v]), _ => update::label(u.status).into() };
        let waiting = matches!(u.status, Status::Checking | Status::Downloading);
        let page = u.page.clone();
        card().child(row().child(heading("t-version-app", tf("LocalChunk {0}{1}", &[env!("CARGO_PKG_VERSION"), if u.portable { " (portable)" } else { "" }])).flex_1()).child(tag("maj", state, tone)))
            .when(u.portable && cfg!(windows), |d| d.child(hint(tf("Version portable : l'application et ses données restent sur ce PC. Sur un PC partagé, supprime ces dossiers après usage : {0}", &["%APPDATA%\\LocalChunk Serveur"])).mt(px(6.))))
            .when(u.status == Status::Downloading, |d| d.child(div().mt(px(8.)).child(progress(u.progress, false))))
            .children(u.page.as_ref().zip(u.available.as_ref()).map(|(_, v)| info().mt(px(8.)).mb_0().text_size(px(12.5)).child(text(tf("La version {0} est disponible. Installe le nouveau paquet .deb (ton système demandera ton mot de passe).", &[v])))))
            .children(u.notes.as_ref().zip(u.available.as_ref()).map(|(n, v)| div().mt(px(8.)).text_size(px(12.5)).child(text(tf("Nouveautés de la {0} :", &[v]))).child(lines(n))))
            .child(self.auto_check("maj-auto", cx).mt(px(10.)))
            .child(row().mt(px(10.)).child(self.btn("maj-chercher", t("Vérifier maintenant"), Kind::Plain, !waiting && !cfg!(feature = "essai"), cx, |me, _, _| { let u = me.prefs.update.clone(); me.core.rt.spawn(async move { u.check(true).await }); }))
                .when(u.status == Status::Ready, |d| d.child(self.btn("maj-installer", t("Redémarrer et mettre à jour"), Kind::Primary, true, cx, |me, _, cx| { me.prefs.wanted = true; me.shutdown(true, cx) })))
                .children(page.map(|p| self.btn("maj-page", t("Télécharger la nouvelle version"), Kind::Primary, true, cx, move |_, _, cx| cx.open_url(&p)))))
            .child(hint(t("Chaque mise à jour est vérifiée (signature du projet + empreinte SHA-512) avant d'être installée.")).mt(px(6.)))
            .child(hint(tf("{0}. Logiciel libre et gratuit, sous licence {1}, SANS AUCUNE GARANTIE.{2}", &["Copyright (C) 2026 Adrien654", "GPL-3.0-or-later", ""])).mt(px(12.)))
            .child(row().flex_wrap().gap(px(14.)).mt(px(4.)).text_size(px(12.5)).child(self.btn("source", t("Code source"), Kind::Link, true, cx, |_, _, cx| cx.open_url(PROJECT))).child(self.btn("tiers", t("Composants tiers"), Kind::Link, true, cx, |_, _, cx| cx.open_url(NOTICES))))
            .child(hint(t("LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.")).mt(px(6.)))
    }

    fn playit(&self, on: bool, busy: bool, cx: &mut Cx) -> Div {
        let switch = |me: &mut Server, on: bool, cx: &mut Cx| {
            let m = me.core.m.clone();
            me.run("parametres", cx, async move { m.set_playit(on).await }, move |me, r, cx| match r { Ok(()) => me.done(if on { t("playit.gg activé.") } else { t("playit.gg désactivé.") }, cx), Err(e) => me.fail(e, cx) });
        };
        let head = card().child(row().child(heading("t-playit", t("playit.gg, pour jouer avec des amis hors de ton Wi-Fi")).flex_1()).child(tag("playit-etat", if on { t("Activé") } else { t("Désactivé") }, if on { Tone::Good } else { Tone::Plain })))
            .child(hint(t("playit.gg crée un tunnel sortant : tes amis rejoignent par une adresse playit, sans ouvrir de port sur ta box. Seul le port Minecraft passe par le tunnel, jamais cette application. Désactivé par défaut : une fois activé ici, tu choisis serveur par serveur s'il utilise playit.")).my(px(8.)));
        if !on {
            return head.child(row().child(self.btn("playit-oui", t("Activer playit.gg…"), Kind::Primary, !busy, cx, move |me, w, cx| {
                me.ask(Ask::new(t("Activer playit.gg ?"), t("Activer"), move |me, _, _, cx| switch(me, true, cx)).say(Look::Normal, t("Avec playit, un serveur devient joignable depuis Internet par une adresse publique. Ce qui reste en place pour te protéger :"))
                    .say(Look::Item, t("mode en ligne obligatoire (comptes Minecraft officiels uniquement) ;")).say(Look::Item, t("whitelist obligatoire tant que le tunnel est ouvert ;")).say(Look::Item, t("seul le port Minecraft passe par le tunnel, jamais l'application, RCON ou autre chose ;")).say(Look::Item, t("aucun port ouvert sur ta box.")), w, cx);
            })));
        }
        let p = self.core.playit.subscribe().borrow().clone();
        let bad = matches!(p.phase, Phase::BadKey | Phase::Limit | Phase::Error | Phase::Blocked);
        let phase = match p.phase { Phase::Off => "Arrêté", Phase::Starting => "Connexion à playit.gg…", Phase::Running => "Connecté", Phase::BadKey => "Clé refusée", Phase::Limit => "Limite de l'offre atteinte", Phase::Error => "Erreur", Phase::Blocked => "Bloqué par sécurité" };
        let linking = p.claim.is_some();
        let table = (!p.tunnels.is_empty()).then(|| div().mt(px(8.)).child(head_row()).children(p.tunnels.iter().map(|(a, port, off)| line(false).text_size(px(13.)).child(grow().font_family(FONTS.2).child(a.clone())).child(col(90.).child(port.to_string())).child(col(160.).child(match off { Some(w) => tf("désactivé{0}", &[&if w.is_empty() { String::new() } else { format!(" ({w})") }]), None => t("actif") })))));
        head.when(!p.linked && !linking, |d| d.child(div().text_size(px(12.5)).mb(px(8.)).child(text(t("Étape 1 : lie l'application à ton compte playit. Ton navigateur s'ouvre sur la page officielle playit.gg : connecte-toi (ou crée un compte) et accepte l'ajout de l'agent « LocalChunk ». La clé de l'agent est ensuite chiffrée sur ce PC ; elle n'apparaît jamais à l'écran."))))
                .child(info().text_size(px(12.5)).child(text(t("Conseil sécurité : utilise un compte playit dédié à cette application. L'app refuse d'ouvrir un tunnel qui pointerait vers autre chose que tes serveurs Minecraft en mode playit.")))))
            .when(linking, |d| d.child(info().child(text(t("En attente de ta validation sur playit.gg… (une page s'est ouverte dans ton navigateur)"))).child(hint(t("Si elle ne s'est pas ouverte, recommence la liaison.")))))
            .children(p.message.clone().filter(|_| !linking).map(|m| if bad { warn() } else { info() }.child(text(m))))
            .when(p.linked, |d| d.child(div().bg(rgb(ground())).rounded(px(18.)).p(px(14.)).mb(px(8.)).child(row().child(dot(p.phase == Phase::Running)).child(grow().child(text(format!("{} {}", t("Compte lié. État de l'agent :"), t(phase).to_lowercase())))).child(hint(format!("{}{}", t("agent officiel v"), playit::VERSION)))).children(table).children(p.notices.iter().map(|n| warn().mt(px(6.)).mb_0().text_size(px(12.5)).child(text(tf("playit.gg : {0}", &[n])))))))
            .child(hint(t("Offre gratuite playit : 4 ports, soit environ 4 serveurs joignables depuis Internet en même temps. Utiliser plusieurs comptes pour dépasser cette limite est interdit par les conditions de playit.")).mb(px(8.)))
            .child(row().flex_wrap()
                .when(!p.linked && !linking, |d| d.child(self.btn("p-lier", t("Lier mon compte playit…"), Kind::Primary, !busy, cx, |me, _, cx| { let u = { let _in = me.core.rt.enter(); me.core.playit.link() }; cx.open_url(&u); cx.notify(); })))
                .when(linking, |d| d.child(self.btn("p-stop", t("Annuler la liaison"), Kind::Plain, true, cx, |me, _, _| me.core.playit.cancel_link())))
                .when(p.linked, |d| d.child(self.btn("p-gerer", t("Gérer mes tunnels sur playit.gg"), Kind::Plain, true, cx, |_, _, cx| cx.open_url("https://playit.gg/account/tunnels"))))
                .when(p.phase == Phase::Blocked, |d| d.child(self.btn("p-encore", t("J'ai corrigé mes tunnels : réessayer"), Kind::Plain, true, cx, |me, _, _| me.core.playit.retry())))
                .when(p.linked, |d| d.child(self.btn("p-delier", t("Délier le compte"), Kind::Danger, !busy, cx, |me, w, cx| me.ask(Ask::new(t("Délier le compte playit ?"), t("Délier"), |me, _, _, _| me.core.playit.unlink()).danger().say(Look::Normal, t("L'agent est arrêté et sa clé est effacée de ce PC. Tes serveurs en mode playit ne seront plus joignables depuis Internet. Pour retirer complètement l'agent, supprime-le aussi sur playit.gg.")), w, cx))))
                .child(self.btn("p-non", t("Désactiver playit.gg"), Kind::Plain, !busy, cx, move |me, _, cx| switch(me, false, cx))))
    }
}

fn head_row() -> Div {
    head([grow().child(text(t("Adresse publique"))), col(90.).child(text(t("Port local"))), col(160.).child(text(t("État")))])
}
