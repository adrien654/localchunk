//! Création d'un serveur en quatre étapes.
use crate::app::*;
use crate::tabs::max_ram_gb;
use gpui::{Div, SharedString, Window, div, prelude::*, px, rgb};
use lc_gestion::manager::NewServer;
use lc_gestion::model::{ServerType, Status};
use lc_gestion::text::Error;
use lc_gestion::versions::{self, Install, VersionOption};
use lc_interface::i18n::{t, tf};
use lc_interface::input::TextInput;
use lc_interface::widgets::*;

pub struct Wizard {
    step: usize,
    kind: ServerType,
    versions: Option<Vec<VersionOption>>,
    mc: usize,
    loaders: Option<Vec<VersionOption>>,
    /// 0 : automatique.
    loader: usize,
    name: Input,
    ram: u64,
    hook: Input,
    plan: Option<Install>,
    eula: bool,
    error: Option<Error>,
    /// Une réponse en retard (type ou version changés entre-temps) est ignorée.
    turn: u64,
}

impl Wizard {
    fn mc(&self) -> Option<String> {
        self.versions.as_ref()?.get(self.mc).map(|v| v.id.clone())
    }
    fn loader(&self) -> Option<String> {
        self.loaders.as_ref()?.get(self.loader.checked_sub(1)?).map(|v| v.id.clone())
    }
}

fn loader_label(k: ServerType) -> Option<&'static str> {
    match k {
        ServerType::Vanilla => None,
        ServerType::Paper => Some("Build Paper"),
        ServerType::Purpur => Some("Build Purpur"),
        ServerType::Fabric => Some("Version de Fabric Loader"),
        ServerType::Forge => Some("Version de Forge"),
        ServerType::Neoforge => Some("Version de NeoForge"),
    }
}

impl Server {
    pub fn open_wizard(&mut self, _: &mut Window, cx: &mut Cx) {
        let field = |cx: &mut Cx, id, text: &str, max| watch(cx.new(|cx| TextInput::new(id, 0, text, cx).max(max).modal()), cx);
        let name = field(cx, "nouveau-nom", &t("Mon serveur"), 40);
        let hook = watch(cx.new(|cx| TextInput::new("nouveau-webhook", 0, "", cx).modal().masked()), cx);
        self.wizard = Some(Wizard { step: 0, kind: ServerType::Paper, versions: None, mc: 0, loaders: None, loader: 0, name, ram: max_ram_gb().min(4), hook, plan: None, eula: false, error: None, turn: 0 });
        self.find_versions(cx);
        cx.notify();
    }

    fn wiz<T: Send + 'static>(&mut self, cx: &mut Cx, job: impl Future<Output = lc_gestion::text::Result<T>> + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Cx) + 'static) {
        let Some(z) = &mut self.wizard else { return };
        z.turn += 1;
        z.error = None;
        let turn = z.turn;
        self.run("", cx, job, move |me, r, cx| {
            if me.wizard.as_ref().is_none_or(|z| z.turn != turn) { return; }
            match r { Ok(v) => then(me, v, cx), Err(e) => if let Some(z) = &mut me.wizard { z.error = Some(e) } }
        });
    }

    fn find_versions(&mut self, cx: &mut Cx) {
        let Some(z) = &mut self.wizard else { return };
        (z.versions, z.loaders, z.loader, z.mc, z.plan) = (None, None, 0, 0, None);
        let kind = z.kind;
        self.wiz(cx, versions::list_minecraft(kind), |me, l, cx| {
            if let Some(z) = &mut me.wizard { z.mc = l.iter().position(|v| v.stable).unwrap_or(0); z.versions = Some(l); }
            me.find_loaders(cx);
        });
    }

    fn find_loaders(&mut self, cx: &mut Cx) {
        let Some(z) = &mut self.wizard else { return };
        (z.loaders, z.loader, z.plan) = (None, 0, None);
        let (kind, Some(mc)) = (z.kind, z.mc()) else { return };
        if kind == ServerType::Vanilla { return; }
        self.wiz(cx, async move { versions::list_loaders(kind, &mc).await }, |me, l, _| if let Some(z) = &mut me.wizard { z.loaders = Some(l) });
    }

    fn check_plan(&mut self, cx: &mut Cx) {
        let Some(z) = &mut self.wizard else { return };
        z.plan = None;
        let (kind, loader, Some(mc)) = (z.kind, z.loader(), z.mc()) else { return };
        self.wiz(cx, async move { versions::resolve(kind, &mc, loader.as_deref()).await }, |me, p, _| if let Some(z) = &mut me.wizard { z.plan = Some(p) });
    }

    fn create_server(&mut self, cx: &mut Cx) {
        let Some(z) = &mut self.wizard else { return };
        z.error = None;
        let hook = z.hook.read(cx).text().trim().to_owned();
        let Some(mc) = z.mc() else { return };
        let n = NewServer { name: z.name.read(cx).text().trim().into(), kind: z.kind, mc, loader: z.loader(), ram_mb: z.ram * 1024, eula: z.eula, webhook: Some(hook).filter(|h| !h.is_empty()) };
        let (m, name) = (self.core.m.clone(), n.name.clone());
        self.run("creation", cx, async move { m.create(n).await }, move |me, r, cx| match r {
            Ok(id) => {
                (me.wizard, me.list) = (None, me.core.m.list());
                me.done(tf("Serveur « {0} » créé.", &[&name]), cx);
                me.go(Page::Server(id), cx);
            }
            Err(e) => if let Some(z) = &mut me.wizard { z.error = Some(e) } else { me.fail(e, cx) },
        });
    }

    pub fn wizard_view(&self, cx: &mut Cx) -> Div {
        let Some(z) = &self.wizard else { return div() };
        let busy = self.working("creation");
        let name = z.name.read(cx).text().trim().to_owned();
        let hook = z.hook.read(cx).text().trim().to_owned();
        let hook_ok = hook.is_empty() || lc_gestion::discord::check(&hook).is_ok();
        let empty = z.loaders.as_ref().is_some_and(Vec::is_empty);
        let next = [true, z.mc().is_some() && !empty, !name.is_empty() && hook_ok, z.eula && z.plan.is_some()][z.step];
        let mc = z.mc().unwrap_or_default();
        let head = |s: &str| title("etape", 3, t(s)).text_size(px(16.)).mb(px(8.));
        let body = match z.step {
            0 => div().child(head("1. Quel type de serveur ?")).child(div().flex().flex_col().gap(px(8.)).children(ServerType::ALL.chunks(2).map(|two| {
                div().flex().gap(px(8.)).children(two.iter().map(|k| {
                    let (k, on) = (*k, *k == z.kind);
                    stop(div().id(k.label())).role(gpui::Role::RadioButton).aria_label(format!("{}. {}", k.label(), t(kind_text(k)))).aria_selected(on).flex_1().min_w_0().px(px(14.)).py(px(10.)).rounded(px(3.)).cursor_pointer().bg(rgb(if on { 0x23332e } else { 0x20242c })).border_2().border_color(rgb(if on { VERDIGRIS } else { SEAM })).focus_visible(|s| s.border_color(rgb(GOLD)))
                        .on_click(cx.listener(move |me, _, _, cx| { let Some(z) = &mut me.wizard else { return }; if z.kind != k { z.kind = k; me.find_versions(cx); } }))
                        .child(div().font_family(FONTS.1).font_weight(gpui::FontWeight::SEMIBOLD).text_size(px(15.)).child(k.label())).child(hint(t(kind_text(k))))
                }))
            }))),
            1 => div().child(head("2. Quelle version de Minecraft ?")).map(|d| {
                let Some(l) = &z.versions else { return d.when(z.error.is_none(), |d| d.child(hint(t("Chargement des versions depuis la source officielle…")))) };
                let named = |v: &VersionOption, unstable: bool| SharedString::from(format!("{}{}", v.id, match &v.note { Some(n) => format!(" ({n})"), None if unstable && !v.stable => t(" (pas stable)").to_string(), _ => String::new() }));
                let d = d.child(label(t("Version de Minecraft (les joueurs doivent avoir la même)"))).child(self.select("v-mc", t("Version de Minecraft"), z.mc, l.iter().map(|v| (named(v, false), true)).collect(), true, cx, |me, i, _, cx| { if let Some(z) = &mut me.wizard { z.mc = i; } me.find_loaders(cx) }));
                let Some(name) = loader_label(z.kind) else { return d };
                let mut options = vec![(t("Automatique (la plus récente stable)"), true)];
                options.extend(z.loaders.iter().flatten().take(60).map(|v| (named(v, true), true)));
                d.child(label(t(name))).child(self.select("v-loader", t(name), z.loader, options, z.loaders.is_some(), cx, |me, i, _, _| if let Some(z) = &mut me.wizard { z.loader = i }))
                    .when(empty, |d| d.child(warn().mt(px(10.)).mb_0().child(text(tf("Aucune version de {0} n'existe pour Minecraft {1}. Choisis une autre version.", &[z.kind.label(), &mc])))))
            }),
            2 => div().child(head("3. Nom et mémoire")).child(label(t("Nom du serveur"))).child(self.show(&z.name, t("Nom du serveur"), "", cx))
                .child(row().mt(px(10.)).text_size(px(12.5)).child(text(t("RAM attribuée :"))).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!("{} {}", z.ram, t("Go"))))).child(self.slider("v-ram", t("RAM attribuée :"), z.ram, max_ram_gb(), cx, |me, n, _| if let Some(z) = &mut me.wizard { z.ram = n }))
                .child(hint(t("2 à 4 Go pour Vanilla ou Paper, 6 Go ou plus pour un serveur moddé."))).child(label(t("Webhook Discord (facultatif)"))).child(self.show(&z.hook, t("Webhook Discord (facultatif)"), "https://discord.com/api/webhooks/…", cx))
                .child(hint(if hook_ok { t("Ce serveur enverra ses notifications (joueurs connectés, serveur allumé ou arrêté) dans ce salon. Modifiable plus tard dans l'onglet Aperçu.") } else { t("Adresse de webhook Discord invalide.") }).mt(px(4.)).when(!hook_ok, |d| d.text_color(rgb(0xef8f86)))),
            _ => {
                let loader = z.plan.as_ref().and_then(|p| p.loader.clone()).map(|l| format!(" ({l})")).unwrap_or_default();
                let java = z.plan.as_ref().map_or("…".into(), |p| p.java.to_string());
                let step = self.list.iter().find(|v| v.status == Status::Installing && v.cfg.name == name).and_then(|v| v.progress.clone());
                let dark = || card().bg(rgb(DEEPSLATE));
                div().child(head("4. Vérification et EULA")).child(dark().child(text(format!("{name}, {} {mc}{loader}", z.kind.label()))).child(hint(tf("{0} Go de RAM, Java {1} (installé automatiquement depuis Eclipse Adoptium, empreinte vérifiée)", &[&z.ram.to_string(), &java]))))
                    .when(z.plan.is_none() && z.error.is_none(), |d| d.child(hint(t("Vérification des fichiers officiels…")).mb(px(10.))))
                    .children(z.plan.as_ref().filter(|p| !p.warnings.is_empty()).map(|p| warn().child(text(t("À savoir avant d'installer :"))).children(p.warnings.iter().map(|w| row().items_start().text_size(px(13.)).child(div().flex_none().child("•")).child(grow().child(text(w.clone())))))))
                    .child(dark().mb_0().child(text(t("Pour faire tourner un serveur Minecraft, tu dois accepter le contrat de licence utilisateur final (EULA) de Mojang/Microsoft."))).child(row().mt(px(8.)).child(self.btn("eula", t("Lire l'EULA (ouvre ton navigateur)"), Kind::Plain, true, cx, |_, _, cx| cx.open_url("https://aka.ms/MinecraftEULA"))))
                        .child(self.check("eula-ok", z.eula, !busy, t("J'ai lu et j'accepte l'EULA de Minecraft."), cx, |me, on, _, _| if let Some(z) = &mut me.wizard { z.eula = on }).mt(px(12.))))
                    .when(busy, |d| d.child(hint(step.as_ref().map_or_else(|| t("Préparation…"), |s| s.0.clone().into())).mt(px(12.)).mb(px(6.))).child(progress(step.and_then(|s| s.1), false)))
            }
        };
        let step = z.step;
        let steps = div().flex().gap(px(3.)).mb(px(16.)).children((0..4).map(|i| div().flex_1().h(px(6.)).bg(rgb(if i <= step { VERDIGRIS } else { SEAM }))));
        self.dialog(t("Nouveau serveur"), div().child(steps).children(z.error.as_ref().map(|e| problem("creation-erreur", e))).child(body).child(
            row_end().mt(px(20.)).child(self.btn("v-annuler", t("Annuler"), Kind::Plain, !busy, cx, |me, _, cx| { me.wizard = None; cx.notify(); }))
                .when(step > 0, |d| d.child(self.btn("v-retour", t("Retour"), Kind::Plain, !busy, cx, move |me, _, cx| { if let Some(z) = &mut me.wizard { (z.step, z.error) = (step - 1, None); } cx.notify(); })))
                .map(|d| if step < 3 {
                    d.child(self.btn("v-suivant", t("Suivant"), Kind::Primary, next, cx, move |me, _, cx| { if let Some(z) = &mut me.wizard { z.step = step + 1; } if step == 2 { me.check_plan(cx); } cx.notify(); }))
                } else {
                    d.child(self.btn("v-creer", if busy { t("Installation…") } else { t("Créer le serveur") }, Kind::Primary, next && !busy, cx, |me, _, cx| me.create_server(cx)))
                }),
        ))
    }
}
