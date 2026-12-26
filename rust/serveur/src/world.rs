//! Onglet Monde : changements annulables et backups.
use crate::app::*;
use crate::tabs::when;
use gpui::{Div, SharedString, div, prelude::*, px, rgb};
use lc_gestion::backups::{Kind as BackupKind, Meta, Part, Scope, bytes};
use lc_gestion::deployments::{Check, Kind as Change, Outcome, Record};
use lc_gestion::manager::View;
use lc_gestion::model::Status;
use lc_interface::i18n::{t, tf};
use lc_interface::input::TextInput;
use lc_interface::widgets::*;
use std::collections::HashMap;

pub struct World {
    backups: Option<Vec<Meta>>,
    changes: Vec<(Record, bool)>,
    note: Input,
    /// Résultat des vérifications demandées. None : en cours.
    checks: HashMap<String, Option<(bool, SharedString)>>,
}

impl World {
    pub fn new(cx: &mut Cx) -> Self {
        Self { backups: None, changes: vec![], note: input("note", "", 500, cx), checks: HashMap::new() }
    }
}

const RED: u32 = 0xef8f86;

impl Server {
    pub fn load_world(&mut self, cx: &mut Cx) {
        let (m, id) = (self.core.m.clone(), self.id());
        self.read(cx, async move { Ok((m.deployments(&id)?, m.backup_list(&id)?)) }, |me, r, cx| match r {
            Ok((c, b)) => if let Some(p) = &mut me.panel { (p.world.changes, p.world.backups) = (c, Some(b)) },
            Err(e) => { if let Some(p) = &mut me.panel { p.world.backups = Some(vec![]) } me.fail(e, cx) }
        });
    }

    pub fn backup(&mut self, note: String, cx: &mut Cx) {
        let (m, id) = (self.core.m.clone(), self.id());
        if let Some(p) = &self.panel { p.world.note.clone().update(cx, |i, cx| i.set_text("", cx)); }
        self.act(cx, t("Backup créé et vérifié."), async move { m.backup(&id, &note, false).await.map(|_| ()) });
    }

    pub fn world(&self, v: &View, cx: &mut Cx) -> Div {
        let Some(p) = self.panel.as_ref().map(|p| &p.world) else { return div() };
        div().child(self.changes(v, p, cx)).child(self.backups(v, p, cx))
    }

    fn undo(&mut self, d: &Record, w: &mut gpui::Window, cx: &mut Cx) {
        let id = d.id.clone();
        let a = Ask::new(t("Revenir à l'état d'avant ?"), t("Revenir en arrière"), move |me, _, _, cx| {
            let (m, s, d) = (me.core.m.clone(), me.id(), id.clone());
            me.act(cx, t("Retour en arrière effectué."), async move { m.rollback(&s, &d).await });
        })
        .say(Look::Normal, tf("Le serveur revient à l'état d'avant « {0} » ({1}).", &[&d.summary, &when(&d.at)]));
        let a = if d.scope == Scope::Full {
            a.say(Look::Warn, t("Tout le serveur est restauré : le monde et tous les changements faits APRÈS cette date sont aussi annulés. L'état actuel est sauvegardé juste avant (« Avant restauration »)."))
        } else {
            a.say(Look::Muted, t("Seuls les fichiers de configuration sont restaurés ; le monde n'est pas touché."))
        };
        self.ask(a, w, cx);
    }

    fn changes(&self, v: &View, p: &World, cx: &mut Cx) -> Div {
        let free = stopped(v) && !v.busy && !self.working(&v.cfg.id);
        let failed = p.changes.iter().find(|(d, ok)| d.start_check == Check::Failed && d.status == Outcome::Ok && *ok).map(|(d, _)| {
            let r = d.clone();
            warn().child(row().child(grow().child(text(tf("Le serveur ne démarre plus depuis « {0} ».", &[&d.summary])))).child(self.btn("defaire", t("Revenir à l'état d'avant"), Kind::Primary, free, cx, move |me, w, cx| me.undo(&r, w, cx))))
        });
        let rows: Vec<_> = p.changes.iter().take(50).enumerate().map(|(i, (d, can))| {
            let kind = match d.kind { Change::Creation => "Création", Change::Version => "Version", Change::ModAdd => "Ajout", Change::ModUpdate => "Mise à jour", Change::ModRemove => "Suppression", Change::ModToggle => "Activation", Change::Pack => "Server pack", Change::Config => "Configuration", Change::Anticheat => "Anti-cheat", Change::Hybrid => "Hybride" };
            let state = match (d.status, d.start_check) {
                (Outcome::Failed, _) => Some(("échoué", RED)),
                (Outcome::RolledBack, _) => Some(("annulé", ASH)),
                (_, Check::Ok) => Some(("démarrage ok", VERDIGRIS)),
                (_, Check::Failed) => Some(("ne démarre plus", RED)),
                (_, Check::Pending) => Some(("pas encore démarré", ASH)),
                _ => None,
            };
            let (r, dep, note) = (d.clone(), d.id.clone(), d.note.clone());
            line(i == 0).items_start().flex_wrap().text_size(px(13.)).child(col(125.).child(when(&d.at))).child(col(110.).child(text(t(kind))).children(state.map(|(s, c)| div().text_size(px(12.)).text_color(rgb(c)).child(text(t(s))))))
                .child(grow().min_w(px(200.)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(text(d.summary.clone()))).children(d.changes.iter().take(4).map(|c| hint(c.clone()))).children(d.error.clone().map(|e| hint(e).text_color(rgb(RED)))).when(!d.note.is_empty(), |x| x.child(hint(format!("{} {}", t("Note :"), d.note)).text_color(rgb(BONE)))))
                .child(col(80.).child(bytes(d.size_bytes)).when(d.scope == Scope::Configs, |x| x.child(hint(t("configs")))))
                .child(acts().child(self.btn(("noter", i), t("Note"), Kind::Plain, true, cx, move |me, w, cx| {
                        let field = watch(cx.new(|cx| TextInput::new("note-perso", 0, &note, cx).max(500).modal()), cx);
                        field.update(cx, |i, _| i.labels(t("Note personnelle"), t("Note personnelle")));
                        let dep = dep.clone();
                        let mut a = Ask::new(t("Note personnelle"), t("Enregistrer"), move |me, a, _, cx| {
                            let Some((i, _)) = a.text else { return };
                            let (m, id, dep, n) = (me.core.m.clone(), me.id(), dep.clone(), i.read(cx).text().to_owned());
                            me.act(cx, "", async move { m.note_deployment(&id, &dep, &n) });
                        });
                        a.text = Some((field, None));
                        me.ask(a, w, cx);
                    }))
                    .when(d.before.is_some() && d.status != Outcome::RolledBack, |x| x.child(self.btn(("revenir", i), t("Revenir avant"), Kind::Plain, free && *can, cx, move |me, w, cx| me.undo(&r, w, cx)))))
        }).collect();
        card().child(heading("t-changements", t("Déploiements (chaque changement du serveur)")).mb(px(8.))).children(failed).when(rows.is_empty(), |d| d.child(hint(t("Aucun déploiement enregistré pour l'instant.")))).children(rows)
    }

    fn backups(&self, v: &View, p: &World, cx: &mut Cx) -> Div {
        let busy = self.working(&v.cfg.id) || v.busy;
        let off = stopped(v);
        let note = p.note.read(cx).text().to_owned();
        let new = card().child(heading("t-backup", t("Nouveau backup")).mb(px(8.))).child(row().child(grow().child(self.show(&p.note, t("Note personnelle (facultatif)"), t("Note personnelle (facultatif)"), cx)))
                .child(self.btn("backup", t("Faire un backup maintenant"), Kind::Primary, !busy && (off || v.status == Status::Running), cx, move |me, _, cx| me.backup(note.clone(), cx))))
            .child(hint(t("Serveur allumé : le monde est sauvegardé proprement (save-off, save-all, copie, save-on) sans arrêter le jeu. Contenu : mondes, configs, whitelist, ops, bans, mods/plugins et version du serveur. Jamais de secret.")).mt(px(6.)));
        let root = self.core.m.settings().backups_root;
        let rows: Vec<_> = p.backups.iter().flatten().enumerate().map(|(i, b)| {
            let kind = match b.kind { BackupKind::Manual => "Manuel", BackupKind::BeforeDelete => "Avant suppression", BackupKind::BeforeRestore => "Avant restauration", BackupKind::BeforeImport => "Avant import", BackupKind::Scheduled => "Programmé", BackupKind::Deployment => "Déploiement" };
            let check = p.checks.get(&b.id);
            let checking = matches!(check, Some(None));
            let (x, y, z, w1) = (b.id.clone(), b.clone(), b.clone(), b.clone());
            line(i == 0).items_start().flex_wrap().text_size(px(13.))
                .child(col(150.).child(row().flex_wrap().gap(px(6.)).child(when(&b.created_at)).when(b.pinned, |d| d.child(tag(("epingle", i), t("épinglé"), Tone::Plain)))).child(hint(format!("{}{}", b.server.mc_version, if b.hot { t(", à chaud") } else { SharedString::default() }))))
                .child(col(120.).child(text(t(kind)))).child(col(75.).child(bytes(b.size_bytes)))
                .child(grow().min_w(px(120.)).child(if b.note.is_empty() { "—".into() } else { SharedString::from(b.note.clone()) }).children(check.and_then(Option::as_ref).map(|(ok, s)| hint(s.clone()).text_color(rgb(if *ok { VERDIGRIS } else { RED })))))
                .child(acts()
                    .child(self.btn(("verifier", i), if checking { t("Vérification…") } else { t("Vérifier") }, Kind::Plain, !checking, cx, move |me, _, cx| {
                        let (m, id, b) = (me.core.m.clone(), me.id(), x.clone());
                        me.p().world.checks.insert(b.clone(), None);
                        let key = b.clone();
                        me.run("", cx, async move { m.verify(&id, &b).await }, move |me, r, _| if let Some(p) = &mut me.panel { p.world.checks.insert(key, Some(match r { Ok(n) => (true, tf("Backup intact : {0} fichiers vérifiés.", &[&n.to_string()])), Err(e) => (false, e.message.into()) })); });
                    }))
                    .child(self.btn(("epingler", i), if b.pinned { t("Désépingler") } else { t("Épingler") }, Kind::Plain, !busy, cx, move |me, _, cx| { let (m, id, b) = (me.core.m.clone(), me.id(), y.clone()); me.act(cx, "", async move { m.annotate(&id, &b.id, &b.note, !b.pinned) }) }))
                    .child(self.btn(("restaurer", i), t("Restaurer"), Kind::Plain, off && !busy, cx, move |me, w, cx| me.ask_restore(&z, w, cx)))
                    .child(self.btn(("supprimer", i), t("Supprimer"), Kind::Danger, !b.pinned && !busy, cx, move |me, w, cx| {
                        let b = w1.clone();
                        let text = format!("{} {} {}", t("Le backup du"), when(&b.created_at), tf("({0}) sera supprimé définitivement. Cette action est irréversible.", &[&bytes(b.size_bytes)]));
                        me.ask(Ask::new(t("Supprimer ce backup ?"), t("Supprimer définitivement"), move |me, _, _, cx| { let (m, id, b) = (me.core.m.clone(), me.id(), b.id.clone()); me.act(cx, t("Backup supprimé."), async move { m.delete_backup(&id, &b) }) }).danger().say(Look::Normal, text), w, cx);
                    })))
        }).collect();
        let th = |w: f32, k: &str| col(w).child(text(t(k)));
        div().child(new).child(card().child(row().mb(px(8.)).child(heading("t-historique", t("Historique")).flex_1()).child(self.btn("dossier-backups", t("Ouvrir le dossier des backups"), Kind::Plain, true, cx, move |_, _, cx| { let _ = std::fs::create_dir_all(&root); cx.open_with_system(&root) })))
            .map(|d| match &p.backups { None => d.child(hint(t("Chargement…"))), Some(l) if l.is_empty() => d.child(hint(t("Aucun backup pour l'instant."))), _ => d.child(head([th(150., "Date"), th(120., "Type"), th(75., "Taille"), grow().child(text(t("Note")))])) }).children(rows))
    }

    fn ask_restore(&mut self, b: &Meta, w: &mut gpui::Window, cx: &mut Cx) {
        let (id, full) = (b.id.clone(), b.scope == Scope::Full);
        let mut a = Ask::new(t("Restaurer ce backup ?"), t("Restaurer"), move |me, a, _, cx| {
            let (m, s, b) = (me.core.m.clone(), me.id(), id.clone());
            if full && a.choices.iter().all(|c| c.1) {
                return me.act(cx, t("Backup restauré. L'état précédent a été sauvegardé (« Avant restauration »)."), async move { m.restore(&s, &b).await });
            }
            let parts: Vec<Part> = if full { [Part::World, Part::Mods, Part::Configs].into_iter().zip(&a.choices).filter(|(_, c)| c.1).map(|(p, _)| p).collect() } else { vec![Part::Configs] };
            me.act(cx, t("Restauration partielle effectuée."), async move { m.restore_parts(&s, &b, &parts).await.map(|_| ()) });
        })
        .say(Look::Normal, format!("{} {} {}", t("Le serveur va revenir à l'état du"), when(&b.created_at), tf("(Minecraft {0}).", &[&b.server.mc_version])))
        .say(Look::Muted, t("Avant de restaurer, un backup de l'état actuel est fait automatiquement : tu pourras revenir en arrière. L'archive est vérifiée fichier par fichier avant de remplacer quoi que ce soit."));
        if full {
            a = a.say(Look::Strong, t("Que restaurer ?"));
            a.choices = vec![(t("Monde (Overworld, Nether, End)"), true), (t("Mods / plugins et leurs données"), true), (t("Configurations (whitelist, ops, bans…)"), true)];
        } else {
            a = a.say(Look::Normal, t("Ce backup ne contient que les fichiers de configuration."));
        }
        self.ask(a, w, cx);
    }
}
