//! L'écran du Client. Il ne fait qu'afficher l'état reçu du moteur et lui envoyer des ordres.
use crate::engine::{Cmd, Engine, Event};
use lc_interface::i18n::{self, LANGS, date, rtl, t, tf};
use lc_interface::input::{InputEvent, TextInput};
use lc_interface::widgets::*;
use gpui::{
    Animation, AnimationExt, App, ClipboardItem, Context, Div, Entity, Image, ImageFormat, KeyBinding, Role, SharedString, Stateful, Task, Window,
    actions, deferred, div, img, prelude::*, px, relative, rgb,
};
use lc_coeur::UserError;
use lc_coeur::code::{Invite, short_key};
use lc_coeur::guest::{Minecraft, Phase, View};
use lc_coeur::presence::Presence;
use lc_coeur::store::Saved;
use lc_coeur::update::{self, Status, Updater};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const PROJECT: &str = "https://github.com/adrien654/localchunk";
const NOTICES: &str = "https://github.com/adrien654/localchunk/blob/main/THIRD_PARTY_NOTICES.txt";

actions!(client, [Next, Previous, Escape]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", Next, None), KeyBinding::new("shift-tab", Previous, None), KeyBinding::new("escape", Escape, None)]);
}

/// Ce qui est connu dès l'ouverture, sans attendre le moteur.
pub struct First {
    /// Menu du premier lancement à montrer.
    pub welcome: bool,
    pub name: String,
    pub servers: Vec<Saved>,
    pub invite: Option<Invite>,
}

/// Mises à jour et profil Discord.
pub struct Extras {
    pub update: Updater,
    pub presence: Presence,
    /// « Redémarrer maintenant » demandé.
    pub wanted: Rc<std::cell::Cell<bool>>,
}

pub struct Client {
    extras: Extras,
    welcome: bool,
    engine: Rc<RefCell<Engine>>,
    view: View,
    servers: Vec<Saved>,
    code: Entity<TextInput>,
    name: Entity<TextInput>,
    logo: Arc<Image>,
    save: bool,
    joining: bool,
    error: Option<UserError>,
    from: Option<SharedString>,
    toast: Option<(SharedString, Task<()>)>,
    langs_open: bool,
    /// Où la liste a été fermée par un appui en dehors : le même clic sur son champ ne la rouvre pas.
    langs_shut: Option<gpui::Point<gpui::Pixels>>,
    /// Reçoit le clavier quand rien d'autre ne l'a : Tab et Échap marchent toujours.
    base: gpui::FocusHandle,
    prepare: Option<Task<()>>,
}

impl Client {
    pub fn new(first: First, extras: Extras, engine: Rc<RefCell<Engine>>, mut events: UnboundedReceiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| TextInput::new("code", 0, "", cx));
        let name = cx.new(|cx| TextInput::new("nom", 0, &first.name, cx));
        cx.subscribe(&code, |me: &mut Self, _, e: &InputEvent, cx| match e {
            InputEvent::Submit => me.join(cx),
            InputEvent::Changed => me.prepare_soon(cx),
        })
        .detach();
        cx.subscribe(&name, |me: &mut Self, _, e: &InputEvent, cx| if matches!(e, InputEvent::Submit) { if me.welcome { me.end_welcome(cx) } else { me.join(cx) } }).detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(e) = events.recv().await {
                if this.update_in(cx, |me, window, cx| me.event(e, window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let mut seen = extras.update.subscribe();
        cx.spawn(async move |this, cx| {
            while seen.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        let mut me = Self {
            welcome: first.welcome,
            extras,
            engine,
            view: View::default(),
            servers: first.servers,
            code,
            name,
            logo: Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../logo.png").to_vec())),
            save: true,
            joining: false,
            error: None,
            from: None,
            toast: None,
            langs_open: false,
            langs_shut: None,
            base: cx.focus_handle(),
            prepare: None,
        };
        cx.on_focus_lost(window, |me, window, cx| window.focus(&me.base, cx)).detach();
        me.relabel(cx);
        if let Some(i) = first.invite {
            me.fill(i, cx);
        }
        me
    }

    /// Champ qui a le clavier à l'ouverture.
    pub fn first_input(&self) -> Entity<TextInput> {
        if self.welcome { self.name.clone() } else { self.code.clone() }
    }

    fn end_welcome(&mut self, cx: &mut Context<Self>) {
        self.welcome = false;
        self.langs_open = false;
        self.send(Cmd::Welcomed(self.name.read(cx).text().to_owned()));
        cx.notify();
    }

    fn send(&self, c: Cmd) {
        self.engine.borrow().send(c);
    }

    fn event(&mut self, e: Event, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            Event::View(v) => self.view = v,
            Event::Servers(s) => self.servers = s,
            Event::Joining(on) => {
                self.joining = on;
                if on {
                    self.error = None;
                }
            }
            Event::Failed(e) => self.error = Some(e),
            Event::Opened(i) => {
                if !crate::discreet() {
                    window.activate_window();
                }
                if let Some(i) = i {
                    self.fill(i, cx);
                }
            }
        }
        cx.notify();
    }

    fn relabel(&mut self, cx: &mut Context<Self>) {
        self.code.update(cx, |i, _| i.labels(t("Lien ou code du serveur"), "localchunk://join?…  /  AB12-CD34".into()));
        self.name.update(cx, |i, _| i.labels(t("Ton nom (facultatif, visible par l'hôte)"), t("Pseudo")));
    }

    /// Lien reçu : le formulaire est rempli, mais rien ne se connecte sans un clic.
    fn fill(&mut self, i: Invite, cx: &mut Context<Self>) {
        self.from = Some(i.name.clone().map_or_else(|| t("un serveur LocalChunk"), Into::into));
        let link = if i.host.is_some() { Invite { name: None, ..i }.link() } else { i.code.as_str().to_owned() };
        self.code.update(cx, |c, cx| c.set_text(&link, cx));
    }

    fn invite(&self, cx: &App) -> Option<Invite> {
        Invite::parse(self.code.read(cx).text())
    }

    /// Code complet : tout ce qui est lent commence pendant que le joueur va cliquer.
    fn prepare_soon(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        self.prepare = self.invite(cx).map(|i| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let _ = this.update(cx, |me, _| me.send(Cmd::Prepare(i)));
            })
        });
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        if self.joining || self.view.phase != Phase::Idle || self.code.read(cx).text().trim().is_empty() {
            return;
        }
        let Some(mut invite) = self.invite(cx) else {
            self.error = Some(UserError::new("Code ou lien invalide.", "Un code ressemble à « AB12-CD34 »."));
            return cx.notify();
        };
        invite.name = self.from.take().map(|s| s.to_string()).or(invite.name);
        self.begin(Cmd::Join { invite, name: self.name.read(cx).text().to_owned(), save: self.save }, cx);
    }

    fn begin(&mut self, c: Cmd, cx: &mut Context<Self>) {
        self.prepare = None;
        self.error = None;
        self.joining = true;
        self.send(c);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.send(Cmd::Leave);
        self.joining = false;
        self.view = View::default();
        cx.notify();
    }

    fn flash(&mut self, s: SharedString, cx: &mut Context<Self>) {
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2500)).await;
            let _ = this.update(cx, |me, cx| {
                me.toast = None;
                cx.notify();
            });
        });
        self.toast = Some((s, end));
        cx.notify();
    }

    fn lost(&self) -> bool {
        matches!(self.view.minecraft, Minecraft::HostLost(_))
    }

    fn address(&self) -> String {
        match self.view.port {
            Some(25565) => "127.0.0.1".into(),
            Some(p) => format!("127.0.0.1:{p}"),
            None => String::new(),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let connected = self.view.phase == Phase::Connected;
        let lost = self.lost();
        let list = self.servers.iter().enumerate().filter_map(|(i, s)| {
            let key = s.key()?;
            let active = connected && self.view.host == Some(key);
            let host = s.host.clone();
            Some(
                row()
                    .id(("serveur", i))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("{} : {}", t("Rejoindre"), s.name)))
                    .tab_index(0)
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|s| s.border_color(rgb(GOLD)))
                    .when(active, |d| d.bg(rgb(SLATE)))
                    .when(!active, |d| {
                        d.cursor_pointer().hover(|s| s.bg(rgb(0x20242b))).on_click(cx.listener(move |me, _, _, cx| {
                            if !me.joining {
                                me.begin(Cmd::JoinSaved(key), cx);
                            }
                        }))
                    })
                    .child(dot(active && !lost))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(s.name.clone()))
                            .children(s.last_join.map(|d| div().text_size(px(12.)).text_color(rgb(ASH)).child(text(tf("rejoint le {0}", &[&date(d)]))))),
                    )
                    .child(
                        div()
                            .id(("oublier", i))
                            .role(Role::Button)
                            .aria_label(t("Oublier ce serveur"))
                            .tab_index(0)
                            .px(px(6.))
                            .rounded(px(3.))
                            .text_color(rgb(ASH))
                            .hover(|s| s.text_color(rgb(BONE)))
                            .focus_visible(|s| s.bg(rgb(TUFF_HI)))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                cx.stop_propagation();
                                me.send(Cmd::Forget(host.clone()));
                            }))
                            .child("✕"),
                    ),
            )
        });
        div()
            .w(px(252.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(SIDEBAR))
            .border_color(rgb(SEAM))
            .when(!rtl(), |d| d.border_r_2())
            .when(rtl(), |d| d.border_l_2())
            .child(row().px(px(16.)).pt(px(16.)).pb(px(14.)).gap(px(10.)).child(img(self.logo.clone()).size(px(24.))).child(title("marque", 1, t("LocalChunk Client")).text_size(px(16.))))
            .child(
                div()
                    .id("serveurs")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(8.))
                    .child(muted("mes-serveurs", t("Mes serveurs")).px(px(10.)).pt(px(14.)).pb(px(6.)))
                    .when(self.servers.is_empty(), |d| d.child(muted("aucun", t("Les serveurs rejoints apparaîtront ici.")).p(px(10.))))
                    .children(list),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(12.))
                    .border_t_2()
                    .border_color(rgb(SEAM))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(rgb(ASH))
                    .child(
                        self.language_field(false, cx),
                    )
                    .child(div().child(format!("v{} · Copyright (C) 2026 Adrien654 · GPL-3.0-or-later", env!("CARGO_PKG_VERSION"))))
                    .child(
                        row()
                            .gap(px(14.))
                            .child(button("source", t("Code source"), Kind::Link, true).on_click(|_, _, cx| cx.open_url(PROJECT)))
                            .child(button("tiers", t("Composants tiers"), Kind::Link, true).on_click(|_, _, cx| cx.open_url(NOTICES))),
                    )
                    .child(self.updates(cx)),
            )
    }

    /// `down` : la liste s'ouvre vers le bas.
    fn language_field(&self, down: bool, cx: &mut Context<Self>) -> Div {
        let (code, lang) = i18n::current();
        div()
            .relative()
            .child(
                row()
                    .id("langue")
                    .role(Role::ComboBox)
                    .aria_label(t("Langue"))
                    .aria_value(lang)
                    .aria_expanded(self.langs_open)
                    .tab_index(0)
                    .justify_between()
                    .px(px(10.))
                    .py(px(6.))
                    .bg(rgb(SEAM))
                    .text_color(rgb(BONE))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(0x0d0f12))
                    .focus_visible(|s| s.border_color(rgb(GOLD)))
                    .cursor_pointer()
                    .on_click(cx.listener(|me, e: &gpui::ClickEvent, _, cx| {
                        let shut = me.langs_shut.take();
                        if let gpui::ClickEvent::Mouse(m) = e && shut == Some(m.down.position) {
                            return;
                        }
                        me.langs_open = !me.langs_open;
                        cx.notify();
                    }))
                    .child(lang)
                    .child(if self.langs_open { "▴" } else { "▾" }),
            )
            .when(self.langs_open, |d| d.child(deferred(self.languages(code, cx).map(|l| if down { l.top(px(36.)).max_h(px(290.)) } else { l.bottom(px(36.)) })).with_priority(1)))
    }

    /// Menu du premier lancement : les choix qui comptent, déjà réglés, modifiables d'un clic.
    fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let part = |d: Div| d.py(px(12.)).border_t_1().border_color(rgb(SEAM));
        div().size_full().flex().items_center().justify_center().child(
            card()
                .w(px(560.))
                .max_w(relative(0.92))
                .mb_0()
                .child(row().gap(px(10.)).mb(px(8.)).child(img(self.logo.clone()).size(px(28.))).child(title("bienvenue", 1, t("Bienvenue")).text_size(px(22.)).line_height(px(28.))))
                .child(muted("bienvenue-aide", t("Quelques réglages pour commencer. Tu pourras tous les changer plus tard.")).mb(px(14.)))
                .child(part(row()).child(div().flex_1().min_w_0().child(text(t("Langue")))).child(div().w(px(220.)).child(self.language_field(true, cx))))
                .child(part(div()).child(div().mb(px(6.)).child(text(t("Ton nom (facultatif, visible par l'hôte)")))).child(self.name.clone()))
                .child(part(div()).flex().flex_col().gap(px(10.)).child(self.auto_check(cx)).child(self.presence_check(cx)))
                .child(muted("bienvenue-version", t("Pour jouer ensemble, l'hôte et les joueurs doivent tous avoir la version 2 de LocalChunk.")).mt(px(4.)))
                .child(row_end().mt(px(18.)).child(button("commencer", t("Commencer"), Kind::Primary, true).on_click(cx.listener(|me, _, window, cx| {
                    me.end_welcome(cx);
                    window.focus(&gpui::Focusable::focus_handle(&me.code, cx), cx);
                })))),
        )
    }

    fn auto_check(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let auto = self.extras.update.subscribe().borrow().auto;
        checkbox("maj-auto", auto, t("Mises à jour automatiques")).on_click(cx.listener(move |me, _, _, cx| {
            let _ = me.extras.update.set_auto(!auto);
            cx.notify();
        }))
    }

    fn presence_check(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.extras.presence.on();
        checkbox("discord", on, t("Afficher LocalChunk sur mon profil Discord")).on_click(cx.listener(move |me, _, _, cx| {
            let _ = me.extras.presence.set(!on);
            cx.notify();
        }))
    }

    fn updates(&self, cx: &mut Context<Self>) -> Div {
        let u = self.extras.update.subscribe().borrow().clone();
        let pct = format!("{:.0}", u.progress.unwrap_or(0.0) * 100.0);
        let waiting = matches!(u.status, Status::Checking | Status::Downloading) || cfg!(feature = "essai");
        let label = match (u.status, &u.available, &u.page) {
            (Status::Ready, Some(v), _) => tf("Mettre à jour (v{0})", &[v]),
            (Status::Checking, ..) => t("Recherche de mise à jour…"),
            (Status::Downloading, ..) => tf("Téléchargement… {0} %", &[&pct]),
            (_, _, Some(_)) => t("Télécharger la nouvelle version"),
            (Status::UpToDate, ..) => update::label(u.status).into(),
            _ => t("Rechercher une mise à jour"),
        };
        let ready = u.status == Status::Ready;
        let main = if ready || u.page.is_some() { Kind::Primary } else { Kind::Plain };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(button("maj", label, main, !waiting).w_full().when(!waiting, |b| {
                b.on_click(cx.listener(move |me, _, _, cx| match &u.page {
                    _ if ready => me.restart(cx),
                    Some(p) => cx.open_url(p),
                    None => me.engine.borrow().search(me.extras.update.clone()),
                }))
            }))
            .when(u.status == Status::Error, |d| d.child(div().text_color(rgb(0xef8f86)).child(text(t("Vérification impossible pour le moment.")))))
            .child(self.auto_check(cx))
            .child(self.presence_check(cx))
    }

    /// Ferme l'application ; la mise à jour s'installe puis la rouvre.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.extras.wanted.set(true);
        cx.quit();
    }

    fn languages(&self, current: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("langues")
            .role(Role::ListBox)
            .absolute()
            .left_0()
            .right_0()
            .max_h(px(344.))
            .overflow_y_scroll()
            .occlude()
            .bg(rgb(SLATE))
            .rounded(px(3.))
            .border_1()
            .border_color(rgb(TUFF_HI))
            .text_color(rgb(BONE))
            .on_mouse_down_out(cx.listener(|me, e: &gpui::MouseDownEvent, _, cx| {
                me.langs_shut = Some(e.position);
                me.langs_open = false;
                cx.notify();
            }))
            .children(LANGS.iter().map(|(code, name)| {
                div()
                    .id(*code)
                    .role(Role::ListBoxOption)
                    .aria_label(*name)
                    .aria_selected(*code == current)
                    .tab_index(0)
                    .px(px(10.))
                    .py(px(4.))
                    .cursor_pointer()
                    .when(*code == current, |d| d.bg(rgb(TUFF)))
                    .hover(|s| s.bg(rgb(TUFF_HI)))
                    .focus_visible(|s| s.bg(rgb(TUFF_HI)))
                    .on_click(cx.listener(|me, _, window, cx| {
                        i18n::set(code);
                        me.send(Cmd::SetLang(code));
                        me.langs_open = false;
                        me.relabel(cx);
                        window.set_window_title(&t("LocalChunk Client"));
                        cx.notify();
                    }))
                    .child(*name)
            }))
    }

    fn form(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.joining || self.view.phase != Phase::Idle;
        let can = !busy && !self.code.read(cx).text().trim().is_empty();
        let label = |id, s| muted(id, s).mb(px(4.));
        let step = match self.view.phase {
            Phase::Searching => Some(t("Recherche du serveur sur le réseau P2P…")),
            Phase::Connecting => Some(t("Connexion directe et chiffrée à l'hôte…")),
            _ => None,
        };
        card()
            .max_w(px(620.))
            .children(self.from.clone().map(|n| {
                info().text_size(px(12.5)).child(say("invitation", tf("Invitation reçue de « {0} ». Vérifie que tu fais confiance à l'hôte, puis clique sur Rejoindre.", &[&n])))
            }))
            .child(label("l-code", t("Lien ou code du serveur")))
            .child(self.code.clone())
            .child(label("l-nom", t("Ton nom (facultatif, visible par l'hôte)")).mt(px(12.)))
            .child(self.name.clone())
            .child(checkbox("enregistrer", self.save, t(if cfg!(windows) { "Enregistrer ce serveur (le code est chiffré par Windows sur ce PC)" } else { "Enregistrer ce serveur (le code reste sur ce PC, protégé par ton système)" })).mt(px(10.)).on_click(cx.listener(|me, _, _, cx| {
                me.save = !me.save;
                cx.notify();
            })))
            .child(
                row()
                    .mt(px(12.))
                    .child(button("rejoindre", t("Rejoindre"), Kind::Primary, can).when(can, |b| b.on_click(cx.listener(|me, _, _, cx| me.join(cx)))))
                    .when(busy, |d| d.child(button("annuler", t("Annuler"), Kind::Plain, true).on_click(cx.listener(|me, _, _, cx| me.leave(cx)))))
                    .children(step.map(|s| muted("etape", s))),
            )
            .when(busy, |d| {
                let still = cx.reduce_motion();
                d.child(div().mt(px(8.)).h(px(6.)).w_full().rounded(px(1.)).bg(rgb(SEAM)).overflow_hidden().child(div().h_full().bg(rgb(VERDIGRIS)).map(|b| {
                    if still {
                        b.w_full().opacity(0.5).into_any_element()
                    } else {
                        b.w(relative(0.3)).with_animation("attente", Animation::new(Duration::from_millis(1200)).repeat(), |b, p| b.ml(relative(p * 1.3 - 0.3))).into_any_element()
                    }
                })))
            })
            .child(muted("aide", t("Aucun compte, aucune box à configurer : LocalChunk trouve l'hôte sur un réseau P2P public et ouvre une connexion directe entre vos deux PC. Si le serveur a une whitelist, l'hôte doit aussi y ajouter ton pseudo Minecraft.")).mt(px(14.)))
            .child(muted("mention", t("LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.")).mt(px(10.)))
    }

    fn connected(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let address = self.address();
        let copy = address.clone();
        let small = |d: Stateful<Div>| d.text_size(px(12.5));
        let steps = [t("Lance Minecraft Java (même version que le serveur)."), format!("{} {address}", t("Multijoueur › Ajouter un serveur › Adresse :")).into(), t("Rejoindre. Garde LocalChunk Client ouvert pendant que tu joues.")];
        let ids = ["pas-1", "pas-2", "pas-3"];
        let mc = &self.view.minecraft;
        let state = match mc {
            Minecraft::Testing => badge("mc", t("Test du serveur Minecraft…"), false),
            Minecraft::Up { .. } => badge("mc", t("Serveur Minecraft joignable"), true),
            _ => badge("mc", t("Serveur Minecraft injoignable"), false),
        };
        let testing = *mc == Minecraft::Testing;
        let link = card()
            .flex_1()
            .min_w_0()
            .child(title("t-connexion", 3, t("Connexion")).text_size(px(16.)).mb(px(8.)))
            .child(row().justify_between().child(state).child(button("tester", t("Tester"), Kind::Plain, !testing).when(!testing, |b| b.on_click(cx.listener(|me, _, _, _| me.send(Cmd::Probe))))))
            .map(|d| match mc {
                Minecraft::Up { version, online, max } => {
                    let n = |x: &Option<u64>| x.map_or("?".into(), |v| v.to_string());
                    d.child(
                        small(say("version", format!("{} {} {}", t("Version du serveur :"), version.as_deref().unwrap_or("?"), tf("· joueurs {0}/{1}", &[&n(online), &n(max)])))).mt(px(6.)),
                    )
                    .child(muted("meme-version", t("Lance Minecraft dans cette version (avec le même loader et les mêmes mods si le serveur est moddé).")))
                }
                Minecraft::Down(e) | Minecraft::HostLost(e) => {
                    let hint = if matches!(mc, Minecraft::HostLost(_)) {
                        t("Vérifie que son serveur est allumé en mode « LocalChunk P2P ».")
                    } else {
                        t("La connexion P2P fonctionne ; c'est le serveur Minecraft de l'hôte qui ne répond pas. Demande-lui de vérifier qu'il est allumé.")
                    };
                    d.child(warn().mt(px(8.)).mb_0().text_size(px(12.5)).child(say("panne", t(e))).child(muted("panne-aide", hint).mt(px(4.))))
                }
                Minecraft::Testing => d,
            })
            .child(small(say("actives", format!("{} {}", t("Connexions Minecraft actives :"), self.view.connections))).mt(px(6.)))
            .child(
                muted(
                    "chemin",
                    if self.view.relayed {
                        t("La connexion directe n'a pas pu s'établir : le trafic passe par un relais. Il reste chiffré de bout en bout, le relais ne peut pas le lire, mais le jeu peut être moins réactif.")
                    } else {
                        t("Le trafic va directement de ton PC à celui de l'hôte, chiffré de bout en bout. Le port local n'est accessible que depuis ce PC.")
                    },
                )
                .mt(px(6.)),
            );
        let end = card()
            .flex_1()
            .min_w_0()
            .child(title("t-terminer", 3, t("Terminer")).text_size(px(16.)).mb(px(8.)))
            .child(muted("terminer", t("Ferme la connexion avec l'hôte (Minecraft sera déconnecté).")).mb(px(10.)))
            .child(row().child(button("quitter", t("Se déconnecter"), Kind::Danger, true).on_click(cx.listener(|me, _, _, cx| me.leave(cx)))));
        div()
            .child(
                card()
                    .child(title("t-adresse", 3, t("Adresse à mettre dans Minecraft")).text_size(px(16.)).mb(px(8.)))
                    .child(
                        row()
                            .child(
                                say("adresse", address)
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(FONTS.2)
                                    .text_size(px(26.))
                                    .line_height(px(36.))
                                    .bg(rgb(SEAM))
                                    .text_color(rgb(GOLD))
                                    .rounded(px(3.))
                                    .px(px(14.))
                                    .py(px(4.)),
                            )
                            .child(button("copier", t("Copier"), Kind::Primary, true).on_click(cx.listener(move |me, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                me.flash(t("Adresse copiée."), cx);
                            }))),
                    )
                    .child(div().mt(px(14.)).text_size(px(12.5)).flex().flex_col().gap(px(4.)).children(steps.into_iter().enumerate().map(|(i, s)| {
                        row().items_start().child(div().flex_none().text_color(rgb(ASH)).child(format!("{}.", i + 1))).child(say(ids[i], s).flex_1().min_w_0())
                    }))),
            )
            .child(div().flex().gap(px(12.)).items_start().when(!wide, |d| d.flex_col().gap_0()).when(wide && rtl(), |d| d.flex_row_reverse()).child(link.when(!wide, |c| c.w_full())).child(end.when(!wide, |c| c.w_full())))
    }
}

impl Render for Client {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.view.phase == Phase::Connected;
        let wide = window.viewport_size().width >= px(980.);
        let (head, meta) = if on {
            let short = self.view.host.map(|h| short_key(&h)).unwrap_or_default();
            (self.view.server_name.clone().map_or_else(|| t("Serveur LocalChunk"), Into::into), tf("Identité du serveur : {0}", &[&short]))
        } else {
            (t("Rejoindre un serveur"), t("Avec le lien ou le code donné par l'hôte."))
        };
        let body = if on { self.connected(wide, cx) } else { self.form(cx) };
        let page = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                row()
                    .px(px(22.))
                    .pt(px(18.))
                    .pb(px(14.))
                    .child(div().flex_1().min_w_0().child(title("page", 2, head).text_size(px(23.)).line_height(px(28.)).truncate()).child(muted("page-aide", meta).text_size(px(13.)).mt(px(4.))))
                    .when(on, |d| d.child(if self.lost() { badge("connecte", t("L'hôte ne répond pas."), false) } else { badge("connecte", t("Connecté"), true) })),
            )
            .child(
                div()
                    .id("contenu")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(22.))
                    .pt(px(18.))
                    .pb(px(24.))
                    .children(self.extras.update.ready().zip(self.extras.update.subscribe().borrow().available.clone()).map(|(_, v)| {
                        info().child(
                            row()
                                .child(div().flex_1().min_w_0().child(text(tf("La version {0} de LocalChunk Client est prête (vérifiée). Elle s'installera à la fermeture.", &[&v]))))
                                .child(button("maj-ici", t("Redémarrer maintenant"), Kind::Primary, true).on_click(cx.listener(|me, _, _, cx| me.restart(cx)))),
                        )
                    }))
                    .children(self.extras.update.subscribe().borrow().clone().page.zip(self.extras.update.subscribe().borrow().available.clone()).map(|(p, v)| {
                        info().child(
                            row()
                                .child(div().flex_1().min_w_0().child(text(tf("La version {0} de LocalChunk Client est disponible.", &[&v]))))
                                .child(button("maj-page", t("Télécharger"), Kind::Primary, true).on_click(move |_, _, cx| cx.open_url(&p))),
                        )
                    }))
                    .children(self.error.clone().map(|e| {
                        error()
                            .id("erreur")
                            .role(Role::Alert)
                            .aria_label(t(e.message))
                            .child(text(t(e.message)))
                            .when(!e.hint.is_empty(), |d| d.child(div().mt(px(4.)).text_size(px(13.)).text_color(rgb(ASH)).child(text(t(e.hint)))))
                    }))
                    .child(body),
            );
        div()
            .track_focus(&self.base)
            .size_full()
            .flex()
            .when(rtl(), |d| d.flex_row_reverse().text_right())
            .bg(rgb(DEEPSLATE))
            .text_color(rgb(BONE))
            .text_size(px(14.))
            .line_height(relative(1.45))
            .font_family(FONTS.0)
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|me, _: &Escape, _, cx| {
                if me.langs_open {
                    me.langs_open = false;
                } else if me.joining {
                    me.leave(cx);
                } else if me.welcome {
                    me.end_welcome(cx);
                }
                cx.notify();
            }))
            .when(self.welcome, |d| d.child(self.welcome(cx)))
            .when(!self.welcome, |d| d.child(self.sidebar(cx)).child(page))
            .children(self.toast.as_ref().map(|(s, _)| div().absolute().right(px(16.)).bottom(px(16.)).child(info().id("avis").role(Role::Status).aria_label(s.clone()).mb_0().child(text(s.clone())))))
    }
}
