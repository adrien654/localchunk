//! La fenêtre du Serveur : barre latérale, accueil, messages, dialogues et pièces communes à tous les écrans.
use crate::core::Core;
use crate::panel::{Panel, Tab};
use crate::settings::Prefs;
use crate::wizard::Wizard;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle, Image, ImageFormat, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Role, SharedString, Stateful, SystemNotification,
    Window, actions, canvas, deferred, div, img, prelude::*, px, relative, rgb, rgba,
};
use lc_gestion::content::Side;
use lc_gestion::manager::{Started, View};
use lc_gestion::metrics::{KEEP, Sample};
use lc_gestion::model::{ServerType, Status};
use lc_gestion::text::{Error, Result};
use lc_interface::chart::chart;
use lc_interface::i18n::{self, LANGS, rtl, t, tf};
use lc_interface::input::{InputEvent, TextInput};
use lc_interface::widgets::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub type Cx<'a> = Context<'a, Server>;
pub type Input = Entity<TextInput>;

actions!(serveur, [Next, Previous, Escape]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", Next, None), KeyBinding::new("shift-tab", Previous, None), KeyBinding::new("escape", Escape, None)]);
}

#[derive(PartialEq, Clone)]
pub enum Page {
    Home,
    Settings,
    Server(String),
}

struct Toast {
    n: u64,
    tone: Tone,
    message: SharedString,
    hint: SharedString,
}

/// Question posée avant une action. Une seule à la fois.
pub struct Ask {
    pub title: SharedString,
    pub ok: SharedString,
    pub danger: bool,
    pub blocked: bool,
    pub body: Vec<(Look, SharedString)>,
    /// Texte à saisir ; avec un second élément, il doit être recopié exactement.
    pub text: Option<(Input, Option<String>)>,
    /// Cases à cocher (libellé, état) ; au moins une est nécessaire.
    pub choices: Vec<(SharedString, bool)>,
    run: Then,
}
type Then = Rc<dyn Fn(&mut Server, Ask, &mut Window, &mut Cx)>;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Normal,
    Strong,
    Muted,
    Warn,
    Error,
    Item,
}

impl Ask {
    pub fn new(title: SharedString, ok: SharedString, run: impl Fn(&mut Server, Ask, &mut Window, &mut Cx) + 'static) -> Self {
        Self { title, ok, danger: false, blocked: false, body: vec![], text: None, choices: vec![], run: Rc::new(run) }
    }
    pub fn say(mut self, look: Look, s: impl Into<SharedString>) -> Self {
        self.body.push((look, s.into()));
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

struct Menu {
    id: SharedString,
    /// Vers le haut quand la place manque en dessous.
    up: bool,
    at: usize,
}

pub struct Server {
    pub core: Rc<Core>,
    pub list: Vec<View>,
    pub history: Vec<Sample>,
    pub page: Page,
    pub panel: Option<Panel>,
    pub wizard: Option<Wizard>,
    pub prefs: Prefs,
    /// Menu du premier lancement.
    pub welcome: bool,
    ask: Option<Ask>,
    toasts: Vec<Toast>,
    count: u64,
    busy: HashMap<String, u32>,
    menu: Option<Menu>,
    closing: bool,
    logo: Arc<Image>,
    dialog: FocusHandle,
    /// Reçoit le clavier quand rien d'autre ne l'a : Tab et Échap marchent toujours.
    base: FocusHandle,
    /// Liste fermée par un appui en dehors, et où : le même clic sur son champ ne la rouvre pas.
    shut: Option<(SharedString, gpui::Point<gpui::Pixels>)>,
    /// 0 : rien devant, 1 : assistant, 2 : question. Puis l'élément qui avait le clavier avant.
    front: u8,
    before: Option<FocusHandle>,
    pub slide: Rc<Cell<Bounds<Pixels>>>,
}

/// L'application refuse de démarrer : elle dit pourquoi.
pub struct Refused {
    pub title: SharedString,
    pub text: SharedString,
}

impl Render for Refused {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        sheet().p(px(24.)).flex_col().gap(px(12.)).child(title("titre", 1, self.title.clone()).text_size(px(20.))).child(div().id("texte").flex_1().min_h_0().overflow_y_scroll().child(lines(&self.text))).child(row().flex_row_reverse().child(button("fermer", t("Fermer"), Kind::Primary, true).on_click(|_, _, cx| cx.quit())))
    }
}

/// Fond de la fenêtre.
fn sheet() -> Div {
    div().size_full().flex().bg(rgb(DEEPSLATE)).text_color(rgb(BONE)).text_size(px(14.)).line_height(relative(1.45)).font_family(FONTS.0).when(rtl(), |d| d.text_right())
}

/// Texte de plusieurs paragraphes.
pub fn lines(s: &str) -> Div {
    div().flex().flex_col().gap(px(6.)).children(s.split('\n').filter(|l| !l.is_empty()).map(|l| text(l.to_owned())))
}

pub fn status_label(s: Status) -> SharedString {
    t(match s {
        Status::Stopped => "Éteint",
        Status::Installing => "Installation…",
        Status::Starting => "Démarrage…",
        Status::Running => "En ligne",
        Status::Stopping => "Arrêt…",
        Status::BackingUp => "Backup…",
        Status::Restoring => "Restauration…",
        Status::Crashed => "Arrêté (plantage)",
    })
}

pub fn light(s: Status) -> Div {
    div().size(px(11.)).flex_none().rounded(px(1.)).bg(rgb(match s {
        Status::Running => GRASS,
        Status::Crashed => REDSTONE,
        Status::Stopped => STONE,
        _ => COPPER,
    }))
}

pub fn stopped(v: &View) -> bool {
    matches!(v.status, Status::Stopped | Status::Crashed)
}

pub fn kind_text(k: ServerType) -> &'static str {
    match k {
        ServerType::Vanilla => "Le serveur officiel de Mojang, sans aucune modification. Le plus fidèle au jeu, mais sans plugins ni mods.",
        ServerType::Paper => "Serveur optimisé et très populaire, compatible avec les plugins Bukkit/Spigot/Paper. Le meilleur choix pour la plupart des serveurs entre amis.",
        ServerType::Purpur => "Basé sur Paper, avec beaucoup d'options de gameplay en plus. Compatible avec les plugins Paper. Builds parfois marqués expérimentaux.",
        ServerType::Fabric => "Chargeur de mods léger et rapide à suivre les nouvelles versions. Les joueurs doivent souvent installer les mêmes mods.",
        ServerType::Forge => "Le chargeur de mods historique, avec un très grand catalogue de mods (surtout sur les anciennes versions).",
        ServerType::Neoforge => "Le successeur moderne de Forge, utilisé par la plupart des gros mods récents.",
    }
}

pub fn side(id: impl Into<gpui::ElementId>, s: Side) -> Stateful<Div> {
    let (k, tone) = match s {
        Side::Server => ("Serveur uniquement", Tone::Good),
        Side::Both => ("À installer aussi chez les joueurs", Tone::Warn),
        Side::Optional => ("Facultatif chez les joueurs", Tone::Plain),
        Side::Unknown => ("Côté joueurs : à vérifier", Tone::Warn),
    };
    tag(id, t(k), tone)
}

/// Go, avec une décimale seulement si nécessaire.
pub fn gb(mb: u64) -> String {
    if mb.is_multiple_of(1024) { (mb / 1024).to_string() } else { format!("{:.1}", mb as f32 / 1024.0) }
}

/// Milliers séparés par une espace fine insécable.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { out.push('\u{202f}'); }
        out.push(c);
    }
    out
}

/// Ligne d'un tableau : filet au-dessus, sauf la première.
pub fn line(first: bool) -> Div {
    row().py(px(8.)).gap(px(12.)).when(!first, |d| d.border_t_1().border_color(rgb(0x1f232a)))
}
pub fn col(w: f32) -> Div {
    div().w(px(w)).flex_none()
}
/// Boutons au bout d'une ligne ; ils passent dessous quand la place manque.
pub fn acts() -> Div {
    row().flex_none().gap(px(6.)).map(|d| if rtl() { d.mr_auto() } else { d.ml_auto() })
}
pub fn grow() -> Div {
    div().flex_1().min_w_0()
}
pub fn head(cells: impl IntoIterator<Item = Div>) -> Div {
    row().pb(px(6.)).gap(px(12.)).text_size(px(12.5)).text_color(rgb(ASH)).children(cells)
}
/// Petit texte gris.
pub fn hint(s: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).text_color(rgb(ASH)).child(text(s))
}
pub fn label(s: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).text_color(rgb(ASH)).mt(px(10.)).mb(px(4.)).child(text(s))
}
/// Deux cartes côte à côte, ou l'une sous l'autre dans une fenêtre étroite.
pub fn pair(wide: bool, a: Div, b: Div) -> Div {
    let half = |d: Div| if wide { d.flex_1().min_w_0() } else { d.w_full() };
    div().flex().gap(px(12.)).items_start().when(!wide, |d| d.flex_col().gap_0()).when(wide && rtl(), |d| d.flex_row_reverse()).child(half(a)).child(half(b))
}
pub fn problem(id: &'static str, e: &Error) -> Stateful<Div> {
    error().id(id).role(Role::Alert).aria_label(e.message.clone()).child(text(e.message.clone())).when(!e.hint.is_empty(), |d| d.child(hint(e.hint.clone()).mt(px(4.)).text_size(px(13.))))
}

/// Champ relié à la fenêtre : elle se redessine à chaque frappe (boutons actifs ou non).
pub fn input(id: &'static str, content: &str, max: usize, cx: &mut Cx) -> Input {
    watch(cx.new(|cx| TextInput::new(id, 0, content, cx).max(max)), cx)
}
pub fn watch(i: Input, cx: &mut Cx) -> Input {
    cx.subscribe(&i, |_, _, e: &InputEvent, cx| if matches!(e, InputEvent::Changed) { cx.notify() }).detach();
    i
}

impl Server {
    pub fn new(core: Rc<Core>, window: &mut Window, cx: &mut Cx) -> Self {
        let mut me = Self {
            list: core.m.list(), history: core.metrics.history(), page: Page::Home, panel: None, wizard: None, prefs: Prefs::load(&core.m.0.paths.data), welcome: crate::settings::first_time(&core.m.0.paths.data), ask: None, toasts: vec![], count: 0, busy: HashMap::new(), menu: None, closing: false,
            logo: Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../logo.png").to_vec())), dialog: cx.focus_handle(), base: cx.focus_handle(), shut: None, front: 0, before: None, slide: Rc::default(), core,
        };
        me.listen(window, cx);
        window.focus(&me.base, cx);
        cx.on_focus_lost(window, |me, window, cx| { let to = if me.front == 0 { &me.base } else { &me.dialog }; window.focus(to, cx); }).detach();
        window.on_window_should_close(cx, {
            let this = cx.entity().downgrade();
            move |_, cx| this.update(cx, |me, cx| me.may_close(cx)).unwrap_or(true)
        });
        me.start_updates(cx);
        me
    }

    /// Nouvelles du moteur.
    fn listen(&mut self, window: &mut Window, cx: &mut Cx) {
        let mut changed = self.core.m.subscribe();
        cx.spawn(async move |this, cx| {
            while changed.changed().await.is_ok() {
                if this.update(cx, |me, cx| me.refresh(cx)).is_err() { return; }
                // Une console bavarde ne redessine pas la fenêtre plus de vingt fois par seconde.
                cx.background_executor().timer(Duration::from_millis(50)).await;
                changed.mark_unchanged();
                let _ = this.update(cx, |me, cx| me.refresh(cx));
            }
        })
        .detach();
        let (mut shared, mut linked, mut measured) = (self.core.p2p.subscribe(), self.core.playit.subscribe(), self.core.metrics.changed.clone());
        cx.spawn(async move |this, cx| while shared.changed().await.is_ok() { if this.update(cx, |me, cx| me.load_share(cx)).is_err() { return; } }).detach();
        cx.spawn(async move |this, cx| while linked.changed().await.is_ok() { if this.update(cx, |_, cx| cx.notify()).is_err() { return; } }).detach();
        cx.spawn(async move |this, cx| {
            while measured.changed().await.is_ok() {
                let r = this.update(cx, |me, cx| {
                    me.history = me.core.metrics.history();
                    // Rien n'est redessiné si aucun graphique n'est à l'écran.
                    if me.page == Page::Home || me.panel.as_ref().is_some_and(|p| p.tab == Tab::Overview) { cx.notify(); }
                });
                if r.is_err() { return; }
            }
        })
        .detach();
        let mut notices = self.core.m.notices();
        cx.on_system_notification_response(|_, cx| if !crate::discreet() { cx.activate(true) });
        cx.spawn(async move |this, cx| {
            loop {
                match notices.recv().await {
                    Ok(n) => {
                        let post = |cx: &mut Cx| cx.show_system_notification(SystemNotification { tag: n.server.clone().unwrap_or_default().into(), title: n.title.chars().take(100).collect::<String>().into(), body: n.body.chars().take(300).collect::<String>().into(), actions: vec![] });
                        if this.update(cx, |me, cx| if me.core.m.settings().notifications && !crate::discreet() { post(cx) }).is_err() { return; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return,
                }
            }
        })
        .detach();
        let (ending, opened) = (self.core.ending.clone(), self.core.opened.clone());
        cx.spawn(async move |this, cx| loop { ending.notified().await; if this.update(cx, |me, cx| me.shutdown(false, cx)).is_err() { return; } }).detach();
        cx.spawn_in(window, async move |this, cx| loop { opened.notified().await; if this.update_in(cx, |_, w, _| if !crate::discreet() { w.activate_window() }).is_err() { return; } }).detach();
    }

    fn refresh(&mut self, cx: &mut Cx) {
        self.list = self.core.m.list();
        if let Page::Server(id) = &self.page {
            match self.list.iter().find(|v| v.cfg.id == *id) {
                None => (self.page, self.panel) = (Page::Home, None),
                Some(v) => {
                    let (status, players) = (v.status, v.players.len());
                    self.follow_server(status, players, cx);
                }
            }
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------
    /// Lance un travail sur les fils du moteur. `key` : ce qui est occupé pendant ce temps (« » : rien).
    pub fn run<T: Send + 'static>(&mut self, key: &str, cx: &mut Cx, job: impl Future<Output = Result<T>> + Send + 'static, then: impl FnOnce(&mut Self, Result<T>, &mut Cx) + 'static) {
        let key = key.to_owned();
        if !key.is_empty() { *self.busy.entry(key.clone()).or_default() += 1; }
        let job = self.core.rt.spawn(job);
        cx.spawn(async move |this, cx| {
            let r = job.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |me, cx| {
                if let Some(n) = me.busy.get_mut(&key) { *n = n.saturating_sub(1); }
                then(me, r, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Lecture pour l'écran affiché : un résultat en retard est ignoré si l'utilisateur est passé à un autre serveur ou
    /// à un autre onglet. Il ne doit jamais voir les joueurs ou les fichiers d'un autre serveur.
    pub fn read<T: Send + 'static>(&mut self, cx: &mut Cx, job: impl Future<Output = Result<T>> + Send + 'static, then: impl FnOnce(&mut Self, Result<T>, &mut Cx) + 'static) {
        let place = |me: &Self| (me.id(), me.panel.as_ref().map(|p| p.tab));
        let from = place(self);
        self.run("", cx, job, move |me, r, cx| if place(me) == from { then(me, r, cx) });
    }

    /// Action sur le serveur affiché : message de réussite ou d'erreur, puis données de l'onglet relues.
    pub fn act(&mut self, cx: &mut Cx, ok: impl Into<SharedString>, job: impl Future<Output = Result<()>> + Send + 'static) {
        let (ok, key) = (ok.into(), self.id());
        self.run(&key, cx, job, move |me, r, cx| {
            match r {
                Ok(()) => if !ok.is_empty() { me.toast(Tone::Good, ok, "", cx) },
                Err(e) => me.fail(e, cx),
            }
            me.reload(cx);
        });
    }

    pub fn working(&self, key: &str) -> bool {
        self.busy.get(key).is_some_and(|n| *n > 0)
    }
    pub fn id(&self) -> String {
        if let Page::Server(id) = &self.page { id.clone() } else { String::new() }
    }
    pub fn view(&self) -> Option<&View> {
        let id = self.id();
        self.list.iter().find(|v| v.cfg.id == id)
    }

    pub fn toast(&mut self, tone: Tone, message: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &mut Cx) {
        self.count += 1;
        let n = self.count;
        self.toasts.push(Toast { n, tone, message: message.into(), hint: hint.into() });
        if self.toasts.len() > 5 { self.toasts.remove(0); }
        let stay = if tone == Tone::Bad { 12 } else { 5 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(stay)).await;
            let _ = this.update(cx, |me, cx| { me.toasts.retain(|t| t.n != n); cx.notify(); });
        })
        .detach();
        cx.notify();
    }
    pub fn done(&mut self, message: impl Into<SharedString>, cx: &mut Cx) {
        self.toast(Tone::Good, message, "", cx);
    }
    pub fn fail(&mut self, e: Error, cx: &mut Cx) {
        self.toast(Tone::Bad, e.message, e.hint, cx);
    }
    pub fn copy(&mut self, what: String, said: SharedString, cx: &mut Cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(what));
        self.done(said, cx);
    }

    pub fn ask(&mut self, a: Ask, _: &mut Window, cx: &mut Cx) {
        (self.ask, self.menu) = (Some(a), None);
        cx.notify();
    }

    /// Un dialogue qui s'ouvre prend le clavier ; quand il se ferme, le clavier revient où il était.
    fn move_focus(&mut self, window: &mut Window, cx: &mut Cx) {
        let front = if self.ask.is_some() { 2 } else if self.wizard.is_some() { 1 } else if self.welcome { 3 } else { 0 };
        if front == self.front { return; }
        if self.front == 0 { self.before = window.focused(cx); }
        self.front = front;
        let field = self.ask.as_ref().and_then(|a| a.text.as_ref()).map(|(i, _)| gpui::Focusable::focus_handle(i, cx));
        let to = if front == 0 { self.before.take() } else { Some(field.unwrap_or_else(|| self.dialog.clone())) };
        if let Some(h) = to { window.defer(cx, move |window, cx| window.focus(&h, cx)); }
    }

    pub fn go(&mut self, p: Page, cx: &mut Cx) {
        if p == self.page { return; }
        self.leave(cx, move |me, cx| {
            me.panel = if let Page::Server(id) = &p { me.list.iter().find(|v| v.cfg.id == *id).cloned().map(|v| Panel::new(&v, cx)) } else { None };
            me.page = p;
            me.reload(cx);
        });
    }

    /// Quitte l'écran en cours, après confirmation si des modifications ne sont pas enregistrées.
    pub fn leave(&mut self, cx: &mut Cx, then: impl FnOnce(&mut Self, &mut Cx) + 'static) {
        self.menu = None;
        if !self.unsaved(cx) {
            then(self, cx);
            return cx.notify();
        }
        let then = Cell::new(Some(then));
        self.ask = Some(Ask::new(t("Fermer sans enregistrer les modifications ?"), t("Fermer"), move |me, _, _, cx| if let Some(f) = then.take() { f(me, cx) }).danger());
        cx.notify();
    }

    pub fn start(&mut self, id: String, force: bool, cx: &mut Cx) {
        let (m, i) = (self.core.m.clone(), id.clone());
        self.run("", cx, async move { m.start(&i, force).await }, move |me, r, cx| match r {
            Ok(Started::Yes) => {}
            Ok(Started::Confirm(why)) => {
                me.ask = Some(Ask::new(t("Mémoire insuffisante"), t("Démarrer quand même"), move |me, _, _, cx| me.start(id.clone(), true, cx)).say(Look::Normal, why).danger());
            }
            Err(e) => me.fail(e, cx),
        });
    }
    pub fn stop(&mut self, id: String, cx: &mut Cx) {
        let m = self.core.m.clone();
        self.run("", cx, async move { m.stop(&id).await }, |me, r, cx| if let Err(e) = r { me.fail(e, cx) });
    }

    // -----------------------------------------------------------------------
    // Fermeture
    // -----------------------------------------------------------------------
    fn may_close(&mut self, cx: &mut Cx) -> bool {
        if self.closing { return false; }
        let on: Vec<&View> = self.list.iter().filter(|v| v.alive).collect();
        if on.is_empty() && self.core.m.busy() == 0 {
            if self.update_waiting() { self.shutdown(true, cx); return false; }
            return true;
        }
        let q = if on.is_empty() {
            Ask::new(t("Fermer LocalChunk Serveur ?"), t("Fermer quand même"), |_, _, _, cx| cx.quit()).danger()
                .say(Look::Normal, t("Une opération est en cours (backup, installation ou restauration)."))
                .say(Look::Muted, t("Fermer maintenant l'interrompt et peut laisser un serveur incomplet. Attends qu'elle se termine si tu peux."))
        } else {
            let names: Vec<&str> = on.iter().map(|v| v.cfg.name.as_str()).collect();
            let players: usize = on.iter().map(|v| v.players.len()).sum();
            let who = if players > 0 { tf("{0} joueur(s) connecté(s) seront déconnectés. ", &[&players.to_string()]) } else { SharedString::default() };
            Ask::new(t("Fermer LocalChunk Serveur ?"), t("Arrêter les serveurs et fermer"), |me, _, _, cx| me.shutdown(true, cx))
                .say(Look::Normal, tf("{0} serveur(s) en marche : {1}.", &[&on.len().to_string(), &names.join(", ")]))
                .say(Look::Muted, tf("{0}Les serveurs vont être arrêtés proprement (le monde est sauvegardé) avant la fermeture.", &[&who]))
        };
        (self.wizard, self.menu, self.ask) = (None, None, Some(q));
        cx.notify();
        false
    }

    /// Mondes sauvegardés, serveurs arrêtés, puis fermeture. Jamais plus de trois minutes.
    /// `update` : installe la mise à jour prête. Jamais quand le PC s'éteint, elle serait coupée en plein milieu.
    pub fn shutdown(&mut self, update: bool, cx: &mut Cx) {
        if self.closing { return; }
        (self.closing, self.ask, self.menu) = (true, None, None);
        let (m, p2p) = (self.core.m.clone(), self.core.p2p.clone());
        let update = self.take_update().filter(|_| update);
        let job = self.core.rt.spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(180), m.stop_all()).await;
            let _ = tokio::time::timeout(Duration::from_secs(3), p2p.stop_all()).await;
            if let Some(u) = update { let _ = u.apply().await; }
        });
        cx.spawn(async move |_, cx| { let _ = job.await; let _ = cx.update(|cx| cx.quit()); }).detach();
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Pièces
    // -----------------------------------------------------------------------
    /// Bouton relié à la fenêtre.
    pub fn btn(&self, id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, kind: Kind, on: bool, cx: &mut Cx, f: impl Fn(&mut Self, &mut Window, &mut Cx) + 'static) -> Stateful<Div> {
        button(id, label, kind, on).when(on, |b| b.on_click(cx.listener(move |me, _, w, cx| f(me, w, cx))))
    }

    pub fn check(&self, id: impl Into<gpui::ElementId>, on: bool, enabled: bool, label: impl Into<SharedString>, cx: &mut Cx, f: impl Fn(&mut Self, bool, &mut Window, &mut Cx) + 'static) -> Stateful<Div> {
        let c = checkbox(id, on, label);
        if enabled { c.on_click(cx.listener(move |me, _, w, cx| { f(me, !on, w, cx); cx.notify(); })) } else { c.opacity(0.5).cursor_not_allowed() }
    }

    pub fn show(&self, i: &Input, name: impl Into<SharedString>, placeholder: impl Into<SharedString>, cx: &mut Cx) -> Input {
        i.update(cx, |i, _| i.labels(name.into(), placeholder.into()));
        i.clone()
    }

    /// Liste déroulante. Souris, ou clavier : flèches puis Entrée.
    #[expect(clippy::too_many_arguments)]
    pub fn select(&self, id: impl Into<SharedString>, name: impl Into<SharedString>, value: usize, options: Vec<(SharedString, bool)>, on: bool, cx: &mut Cx, pick: impl Fn(&mut Self, usize, &mut Window, &mut Cx) + 'static) -> Div {
        let id: SharedString = id.into();
        let pick = Rc::new(pick);
        let open = self.menu.as_ref().filter(|m| m.id == id);
        let shown = options.get(value).map(|o| o.0.clone()).unwrap_or_default();
        let count = options.len();
        let choose = { let pick = pick.clone(); let ok: Vec<bool> = options.iter().map(|o| o.1).collect(); move |me: &mut Self, i: usize, w: &mut Window, cx: &mut Cx| if ok.get(i) == Some(&true) { me.menu = None; pick(me, i, w, cx); cx.notify(); } };
        let field = row().id(id.clone()).role(Role::ComboBox).aria_label(name.into()).aria_value(shown.clone()).aria_expanded(open.is_some())
            .justify_between().px(px(10.)).py(px(6.)).bg(rgb(SEAM)).rounded(px(3.)).border_1().border_color(rgb(0x0d0f12)).focus_visible(|s| s.border_color(rgb(GOLD)))
            .child(if rtl() { div().flex_1().min_w_0().h(px(20.)).overflow_hidden().child(text(shown)) } else { div().flex_1().min_w_0().truncate().child(shown) }).child(div().flex_none().text_color(rgb(ASH)).child(if open.is_some() { "▴" } else { "▾" }));
        if !on || count == 0 { return div().child(field.opacity(0.5).cursor_not_allowed()); }
        let (key, choose_key) = (id.clone(), choose.clone());
        let field = stop(field).cursor_pointer()
            .on_click(cx.listener({
                let id = id.clone();
                move |me, e: &ClickEvent, w, cx| {
                    let shut = me.shut.take();
                    if let ClickEvent::Mouse(m) = e && shut.is_some_and(|(of, at)| of == id && at == m.down.position) { return; }
                    match me.menu.take() {
                        Some(m) if m.id == id => if matches!(e, ClickEvent::Keyboard(_)) { choose_key(me, m.at, w, cx) },
                        _ => me.menu = Some(Menu { id: id.clone(), up: e.position().y > w.viewport_size().height * 0.6, at: value }),
                    }
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(move |me, e: &KeyDownEvent, _, cx| {
                let Some(m) = me.menu.as_mut().filter(|m| m.id == key) else { return };
                match e.keystroke.key.as_str() { "down" => m.at = (m.at + 1).min(count - 1), "up" => m.at = m.at.saturating_sub(1), _ => return }
                cx.stop_propagation();
                cx.notify();
            }));
        div().relative().child(field).children(open.map(|m| {
            let list = div().id("options").role(Role::ListBox).absolute().left_0().right_0().map(|d| if m.up { d.bottom(px(36.)) } else { d.top(px(36.)) }).max_h(px(280.)).overflow_y_scroll().occlude()
                .bg(rgb(SEAM)).border_1().border_color(rgb(TUFF_HI)).rounded(px(3.)).py(px(4.)).shadow_lg()
                .on_mouse_down_out(cx.listener(|me, e: &gpui::MouseDownEvent, _, cx| { me.shut = me.menu.take().map(|m| (m.id, e.position)); cx.notify(); }))
                .children(options.into_iter().enumerate().map(|(i, (label, ok))| {
                    let choose = choose.clone();
                    div().id(("option", i)).role(Role::ListBoxOption).aria_label(label.clone()).aria_selected(i == value).px(px(10.)).py(px(5.)).truncate()
                        .when(i == m.at, |d| d.bg(rgb(TUFF))).when(i == value, |d| d.text_color(rgb(VERDIGRIS)))
                        .map(|d| if ok { d.cursor_pointer().hover(|s| s.bg(rgb(TUFF_HI))).on_click(cx.listener(move |me, _, w, cx| choose(me, i, w, cx))) } else { d.text_color(rgb(STONE)) })
                        .child(text(label))
                }));
            deferred(list).with_priority(2)
        }))
    }

    /// Curseur horizontal, à la souris ou aux flèches.
    pub fn slider(&self, id: &'static str, name: SharedString, value: u64, max: u64, cx: &mut Cx, set: impl Fn(&mut Self, u64, &mut Cx) + 'static) -> Stateful<Div> {
        let (set, slot) = (Rc::new(set), self.slide.clone());
        let at = move |b: Bounds<Pixels>, x: Pixels| 1 + (((x - b.left()) / b.size.width).clamp(0.0, 1.0) * (max.max(2) - 1) as f32).round() as u64;
        let (a, b, c, s1, s2) = (set.clone(), set.clone(), set, slot.clone(), slot.clone());
        let ratio = (value.saturating_sub(1)) as f32 / (max.max(2) - 1) as f32;
        stop(div().id(id)).role(Role::Slider).aria_label(name).aria_numeric_value(value as f64).aria_min_numeric_value(1.0).aria_max_numeric_value(max as f64)
            .relative().h(px(24.)).w_full().cursor_pointer().rounded(px(3.)).border_1().border_color(gpui::transparent_black()).focus_visible(|s| s.border_color(rgb(GOLD)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |me, e: &MouseDownEvent, _, cx| { a(me, at(s1.get(), e.position.x), cx); cx.notify(); }))
            .on_mouse_move(cx.listener(move |me, e: &MouseMoveEvent, _, cx| if e.dragging() { b(me, at(s2.get(), e.position.x), cx); cx.notify(); }))
            .on_key_down(cx.listener(move |me, e: &KeyDownEvent, _, cx| {
                let v = match e.keystroke.key.as_str() { "left" | "down" => value.saturating_sub(1).max(1), "right" | "up" => (value + 1).min(max), "home" => 1, "end" => max, _ => return };
                c(me, v, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(canvas(move |b, _, _| slot.set(b), |_, (), _, _| ()).absolute().size_full())
            .child(div().absolute().top(px(9.)).left_0().w_full().h(px(5.)).rounded(px(2.)).bg(rgb(SEAM)).child(div().h_full().rounded(px(2.)).bg(rgb(VERDIGRIS)).w(relative(ratio))))
            .child(div().absolute().top(px(4.)).left(relative(ratio)).ml(px(-7.)).size(px(14.)).rounded(px(3.)).bg(rgb(BONE)))
    }

    // -----------------------------------------------------------------------
    // Barre latérale et accueil
    // -----------------------------------------------------------------------
    fn item(&self, id: impl Into<gpui::ElementId>, name: SharedString, p: Page, cx: &mut Cx) -> Stateful<Div> {
        let active = self.page == p;
        stop(row().id(id)).role(Role::Button).aria_label(name).aria_selected(active).gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(3.)).border_1().border_color(gpui::transparent_black()).focus_visible(|s| s.border_color(rgb(GOLD))).cursor_pointer()
            .map(|d| if active { d.bg(rgb(SLATE)) } else { d.hover(|s| s.bg(rgb(0x20242b))) })
            .on_click(cx.listener(move |me, _, _, cx| me.go(p.clone(), cx)))
    }

    pub fn languages(&self, id: &'static str, cx: &mut Cx) -> Div {
        let at = LANGS.iter().position(|l| l.0 == i18n::current().0).unwrap_or(0);
        self.select(id, t("Langue"), at, LANGS.iter().map(|l| (l.1.into(), true)).collect(), true, cx, |me, i, window, cx| {
            i18n::set(LANGS[i].0);
            window.set_window_title(&t("LocalChunk Serveur"));
            if let Err(e) = crate::settings::keep_language(&me.core.m.0.paths.data, LANGS[i].0) { me.fail(e, cx); }
        })
    }

    fn sidebar(&self, cx: &mut Cx) -> Div {
        let servers: Vec<_> = self.list.iter().enumerate().map(|(i, v)| {
            let players = if v.status == Status::Running && !v.players.is_empty() { tf(", {0} joueur(s)", &[&v.players.len().to_string()]) } else { SharedString::default() };
            let sub = format!("{} {}, {}{}", v.cfg.kind.label(), v.cfg.mc_version, status_label(v.status).to_lowercase(), players);
            self.item(("serveur", i), format!("{}, {sub}", v.cfg.name).into(), Page::Server(v.cfg.id.clone()), cx).child(light(v.status)).child(grow().child(div().truncate().child(v.cfg.name.clone())).child(div().text_size(px(12.)).text_color(rgb(ASH)).truncate().child(text(sub))))
        }).collect();
        div().w(px(252.)).h_full().flex_none().flex().flex_col().bg(rgb(SIDEBAR)).border_color(rgb(SEAM)).map(|d| if rtl() { d.border_l_2() } else { d.border_r_2() })
            .child(row().px(px(16.)).pt(px(16.)).pb(px(14.)).gap(px(10.)).child(img(self.logo.clone()).size(px(24.))).child(title("marque", 1, t("LocalChunk")).text_size(px(17.))))
            .child(
                div().id("serveurs").flex_1().min_h_0().overflow_y_scroll().px(px(8.))
                    .child(self.item("accueil", t("Accueil"), Page::Home, cx).child(text(t("Accueil"))))
                    .child(muted("mes-serveurs", t("Mes serveurs")).px(px(10.)).pt(px(14.)).pb(px(6.)))
                    .when(self.list.is_empty(), |d| d.child(muted("aucun", t("Aucun serveur pour l'instant.")).p(px(10.))))
                    .children(servers),
            )
            .child(
                div().flex_none().p(px(12.)).border_t_2().border_color(rgb(SEAM)).flex().flex_col().gap(px(8.))
                    .child(self.languages("langue", cx).text_size(px(12.5)))
                    .child(self.item("parametres", t("Paramètres"), Page::Settings, cx).child(grow().child(text(t("Paramètres")))).when(self.update_waiting(), |d| d.child(div().size(px(8.)).rounded_full().bg(rgb(COPPER)))))
                    .child(self.btn("nouveau", t("Nouveau serveur"), Kind::Primary, true, cx, |me, w, cx| me.open_wizard(w, cx)).w_full()),
            )
    }

    pub fn heading(&self, h: impl Into<SharedString>, meta: impl Into<SharedString>) -> Div {
        row().px(px(22.)).pt(px(18.)).pb(px(14.)).gap(px(12.)).child(grow().child(title("page", 2, h).text_size(px(23.)).line_height(px(28.)).truncate()).child(muted("page-aide", meta).text_size(px(13.)).mt(px(4.))))
    }

    fn home(&self, wide: bool, cx: &mut Cx) -> Div {
        if self.list.is_empty() {
            return div().size_full().flex().items_center().justify_center().child(
                div().max_w(px(460.)).child(title("bienvenue", 2, t("Bienvenue")).text_size(px(23.)).mb(px(10.))).child(say("bienvenue-aide", t("Crée ton premier serveur Minecraft Java. Tout se fait ici, sans terminal."))).child(row().mt(px(14.)).child(self.btn("creer", t("Créer un serveur"), Kind::Primary, true, cx, |me, w, cx| me.open_wizard(w, cx)))),
            );
        }
        let last = self.history.last();
        let on: Vec<&View> = self.list.iter().filter(|v| v.alive).collect();
        let held: u64 = on.iter().map(|v| v.cfg.ram_mb).sum();
        let go = t("Go");
        let total = last.map_or(16.0, |s| s.ram_total_mb as f32 / 1024.0);
        let of = |f: &dyn Fn(&Sample) -> Option<f32>| self.history.iter().map(f).collect::<Vec<_>>();
        let pct = |v: Option<f32>| v.map_or("—".into(), |v| format!("{v:.0} %"));
        let charts = [
            card().child(chart(t("Processeur (CPU)"), pct(last.map(|s| s.cpu)), of(&|s| Some(s.cpu)), 100.0, KEEP, VERDIGRIS)),
            card().child(chart(t("Mémoire (RAM)"), last.map_or("—".into(), |s| format!("{:.1} / {total:.0} {go}", s.ram_used_mb as f32 / 1024.0)), of(&|s| Some(s.ram_used_mb as f32 / 1024.0)), total, KEEP, GOLD)),
            card().child(chart(t("Carte graphique (GPU)"), pct(last.and_then(|s| s.gpu)), of(&|s| s.gpu), 100.0, KEEP, 0xa98bd1)).when(last.is_some_and(|s| s.gpu.is_none()), |d| d.child(hint(t("Mesure indisponible sur ce PC.")))),
        ];
        let servers: Vec<_> = self.list.iter().enumerate().map(|(i, v)| {
            let id = v.cfg.id.clone();
            let used = last.and_then(|s| s.servers.get(&id));
            let (a, b) = (id.clone(), id.clone());
            let act = if stopped(v) { Some(self.btn(("demarrer", i), t("Démarrer"), Kind::Primary, !v.busy && !v.orphan, cx, move |me, _, cx| me.start(a.clone(), false, cx))) }
                else if v.alive { Some(self.btn(("arreter", i), t("Arrêter"), Kind::Plain, v.status != Status::Stopping, cx, move |me, _, cx| me.stop(b.clone(), cx))) } else { None };
            line(false).id(("ligne", i)).cursor_pointer().hover(|s| s.bg(rgb(0x2b303a))).on_click(cx.listener(move |me, _, _, cx| me.go(Page::Server(id.clone()), cx)))
                .child(grow().child(row().child(light(v.status)).child(div().truncate().child(v.cfg.name.clone()))).child(hint(format!("{} {}", v.cfg.kind.label(), v.cfg.mc_version))))
                .child(col(110.).child(text(status_label(v.status)))).child(col(60.).child(if v.status == Status::Running { v.players.len().to_string() } else { "—".into() }))
                .child(col(50.).child(used.map_or("—".into(), |u| format!("{:.0} %", u.0)))).child(col(110.).child(used.map_or("—".into(), |u| format!("{:.1} / {} {go}", u.1 as f32 / 1024.0, gb(v.cfg.ram_mb)))))
                .child(col(110.).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(row_end().children(act)))
        }).collect();
        let th = |w: f32, k: &str| col(w).child(text(t(k)));
        div().size_full().flex().flex_col()
            .child(self.heading(t("Accueil"), tf("Utilisation de ton PC en direct. {0} serveur(s) allumé(s), {1} Go de RAM réservés aux serveurs.", &[&on.len().to_string(), &format!("{:.1}", held as f32 / 1024.0)])).child(self.btn("nouveau-2", t("Nouveau serveur"), Kind::Primary, true, cx, |me, w, cx| me.open_wizard(w, cx))))
            .child(
                scroller("contenu")
                    .child(div().flex().gap(px(12.)).when(!wide, |d| d.flex_col().gap_0()).when(wide && rtl(), |d| d.flex_row_reverse()).children(charts.map(|c| if wide { c.flex_1().min_w_0() } else { c })))
                    .child(card().child(heading("t-serveurs", t("Mes serveurs")).mb(px(8.))).child(head([grow().child(text(t("Serveur"))), th(110., "État"), th(60., "Joueurs"), th(50., "CPU"), th(110., "RAM utilisée"), col(110.)])).children(servers)),
            )
    }

    // -----------------------------------------------------------------------
    // Dialogues et messages
    // -----------------------------------------------------------------------
    pub fn dialog(&self, name: SharedString, body: Div) -> Div {
        div().absolute().inset_0().occlude().flex().items_center().justify_center().bg(rgba(0x0c0d10b8)).child(
            div().id("dialogue").role(Role::Dialog).aria_label(name.clone()).track_focus(&self.dialog).w(px(640.)).max_w(relative(0.92)).max_h(relative(0.88)).overflow_y_scroll().bg(rgb(SLATE)).rounded(px(4.)).border_2().border_color(rgb(SEAM)).px(px(24.)).py(px(22.)).shadow_lg()
                .child(title("dialogue-titre", 2, name).text_size(px(20.)).mb(px(12.))).child(body),
        )
    }

    fn question(&self, a: &Ask, cx: &mut Cx) -> Div {
        let filled = a.text.as_ref().is_none_or(|(i, want)| want.as_ref().is_none_or(|w| i.read(cx).text() == w));
        let ok = !a.blocked && filled && (a.choices.is_empty() || a.choices.iter().any(|c| c.1));
        let body = a.body.iter().map(|(look, s)| match look {
            Look::Normal => lines(s),
            Look::Strong => lines(s).font_weight(gpui::FontWeight::SEMIBOLD),
            Look::Muted => lines(s).text_size(px(13.)).text_color(rgb(ASH)),
            Look::Warn => warn().mb_0().text_size(px(13.)).child(lines(s)),
            Look::Error => error().mb_0().text_size(px(13.)).child(lines(s)),
            Look::Item => row().items_start().text_size(px(13.)).child(div().flex_none().text_color(rgb(ASH)).child("•")).child(grow().child(text(s.clone()))),
        });
        let choices: Vec<_> = a.choices.iter().enumerate().map(|(i, (l, on))| self.check(("choix", i), *on, true, l.clone(), cx, move |me, v, _, _| if let Some(a) = &mut me.ask { a.choices[i].1 = v })).collect();
        self.dialog(a.title.clone(), div().flex().flex_col().gap(px(10.)).children(body).children(choices).children(a.text.as_ref().map(|t| t.0.clone())).child(
            row_end().mt(px(10.)).child(self.btn("annuler", t("Annuler"), Kind::Plain, true, cx, |me, _, cx| { me.ask = None; cx.notify(); }))
                .child(self.btn("confirmer", a.ok.clone(), if a.danger { Kind::Danger } else { Kind::Primary }, ok, cx, |me, w, cx| if let Some(a) = me.ask.take() { let f = a.run.clone(); f(me, a, w, cx); cx.notify(); })),
        ))
    }

    fn messages(&self, cx: &mut Cx) -> Div {
        div().absolute().right(px(16.)).bottom(px(16.)).max_w(px(420.)).flex().flex_col().gap(px(8.)).children(self.toasts.iter().map(|m| {
            let n = m.n;
            let base = match m.tone { Tone::Bad => error(), Tone::Warn => warn(), _ => info() };
            base.mb_0().shadow_lg().occlude().id(("avis", n as usize)).role(if m.tone == Tone::Bad { Role::Alert } else { Role::Status }).aria_label(m.message.clone()).cursor_pointer().on_click(cx.listener(move |me, _, _, cx| { me.toasts.retain(|t| t.n != n); cx.notify(); }))
                .child(text(m.message.clone())).when(!m.hint.is_empty(), |d| d.child(hint(m.hint.clone()).mt(px(4.)).text_size(px(13.))))
        }))
    }
}

impl Render for Server {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        self.move_focus(window, cx);
        let wide = window.viewport_size().width >= px(1150.);
        let modal = self.ask.is_some() || self.wizard.is_some() || self.welcome || self.closing;
        let (side, page): (Div, AnyElement) = behind(modal, || {
            let page = match self.page.clone() {
                Page::Home => self.home(wide, cx).into_any_element(),
                Page::Settings => self.settings(cx).into_any_element(),
                Page::Server(_) => self.server(wide, window, cx).into_any_element(),
            };
            (self.sidebar(cx), page)
        });
        let front = if let Some(a) = &self.ask { Some(self.question(a, cx)) } else if self.wizard.is_some() { Some(self.wizard_view(cx)) } else if self.welcome { Some(self.welcome_view(cx)) } else { None };
        sheet().track_focus(&self.base).relative().when(rtl(), |d| d.flex_row_reverse())
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|me, _: &Escape, _, cx| {
                if me.menu.take().is_some() || me.ask.take().is_some() || me.working("creation") { return cx.notify(); }
                if me.wizard.take().is_none() && me.welcome { me.end_welcome(cx); }
                cx.notify();
            }))
            .child(side).child(div().flex_1().min_w_0().h_full().child(page))
            .children(front)
            .child(self.messages(cx))
            .when(self.closing, |d| d.child(
                div().absolute().inset_0().occlude().bg(rgba(0x121418f0)).flex().flex_col().gap(px(10.)).items_center().justify_center()
                    .child(title("arret", 2, t("Arrêt propre des serveurs…")).text_size(px(23.))).child(muted("arret-aide", t("Les mondes sont sauvegardés avant la fermeture. Ne coupe pas le PC."))),
            ))
    }
}
