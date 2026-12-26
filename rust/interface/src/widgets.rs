//! Pièces de l'interface : mêmes couleurs et mêmes formes que l'appli actuelle.
use crate::bidi::{Piece, mark, pieces};
use crate::i18n::rtl;
use gpui::{AnyElement, Div, ElementId, FontWeight, Role, SharedString, Stateful, Toggled, div, prelude::*, px, rgb};

pub const DEEPSLATE: u32 = 0x1d2027;
pub const SIDEBAR: u32 = 0x191c22;
pub const SLATE: u32 = 0x262a33;
pub const TUFF: u32 = 0x323743;
pub const TUFF_HI: u32 = 0x3d4350;
pub const SEAM: u32 = 0x14161b;
pub const BONE: u32 = 0xe7e2d5;
pub const ASH: u32 = 0x9b9fa8;
pub const VERDIGRIS: u32 = 0x6fb3a0;
pub const VERDIGRIS_DK: u32 = 0x3f7a6b;
pub const COPPER: u32 = 0xc98a4b;
pub const REDSTONE: u32 = 0xd24b3e;
pub const GRASS: u32 = 0x7cbf4a;
pub const STONE: u32 = 0x6a6e76;
pub const GOLD: u32 = 0xd8b25a;

#[cfg(windows)]
pub const FONTS: (&str, &str, &str) = ("Segoe UI", "Bahnschrift", "Cascadia Mono");
#[cfg(not(windows))]
pub const FONTS: (&str, &str, &str) = ("sans-serif", "sans-serif", "monospace");

thread_local!(static INERT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
/// Un dialogue est ouvert : les champs situés derrière ne prennent plus le clavier.
pub(crate) static MODAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Construit ce qui est derrière un dialogue : visible, mais la touche Tab n'y va pas.
pub fn behind<T>(modal: bool, f: impl FnOnce() -> T) -> T {
    MODAL.store(modal, std::sync::atomic::Ordering::Relaxed);
    INERT.set(modal);
    let r = f();
    INERT.set(false);
    r
}

/// Accessible au clavier, sauf derrière un dialogue.
pub fn stop(d: Stateful<Div>) -> Stateful<Div> {
    if INERT.get() { d } else { d.tab_index(0) }
}

/// Ligne qui suit le sens de lecture (de droite à gauche en arabe).
pub fn row() -> Div {
    div().flex().items_center().gap(px(8.)).when(rtl(), |d| d.flex_row_reverse())
}

/// Rangée poussée au bout de la ligne : à droite, ou à gauche en arabe (`justify_end` veut toujours dire la droite).
pub fn row_end() -> Div {
    if rtl() { row().justify_start() } else { row().justify_end() }
}

/// Texte affiché dans le sens de lecture de la langue.
pub fn text(s: impl Into<SharedString>) -> AnyElement {
    let s = s.into();
    if !rtl() {
        return div().child(s).into_any_element();
    }
    let line = || div().flex().flex_row_reverse();
    line()
        .flex_wrap()
        .gap_x(px(4.))
        .children(pieces(&s).into_iter().map(|p| match p {
            Piece::Rtl(w) => div().child(mark(&w)).into_any_element(),
            Piece::Ltr(a, b, c) => line().min_w_0().when(!a.is_empty(), |d| d.child(mark(&a))).child(div().min_w_0().child(b)).when(!c.is_empty(), |d| d.child(mark(&c))).into_any_element(),
        }))
        .into_any_element()
}

/// Texte lu par les lecteurs d'écran.
pub fn say(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    let s = s.into();
    div().id(id).role(Role::Label).aria_label(s.clone()).child(text(s))
}

pub fn title(id: impl Into<ElementId>, level: usize, s: impl Into<SharedString>) -> Stateful<Div> {
    say(id, s).role(Role::Heading).aria_level(level).font_family(FONTS.1).font_weight(FontWeight::SEMIBOLD)
}

pub fn muted(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    say(id, s).text_size(px(12.5)).text_color(rgb(ASH))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    Primary,
    Danger,
    Link,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind, on: bool) -> Stateful<Div> {
    let label = label.into();
    let (bg, fg, edge, hover) = match kind {
        Kind::Plain => (TUFF, BONE, SEAM, TUFF_HI),
        Kind::Primary => (VERDIGRIS, 0x13221e, VERDIGRIS_DK, 0x82c4b1),
        Kind::Danger => (0x5b2723, 0xf4d6d2, 0x351513, REDSTONE),
        Kind::Link => (0, VERDIGRIS, 0, 0),
    };
    let b = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .rounded(px(3.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .child(text(label));
    let b = if kind == Kind::Link {
        b.when(on, |b| b.hover(|s| s.underline()))
    } else {
        b.px(px(14.)).pt(px(6.)).pb(px(5.)).flex().justify_center().bg(rgb(bg)).border_b_2().border_color(rgb(edge)).when(on, |b| b.hover(|s| s.bg(rgb(hover))).active(|s| s.opacity(0.85)))
    };
    if on { stop(b).cursor_pointer().focus_visible(|s| s.border_2().border_color(rgb(GOLD))) } else { b.opacity(0.42).cursor_not_allowed() }
}

pub fn card() -> Div {
    div().bg(rgb(SLATE)).rounded(px(4.)).px(px(18.)).py(px(16.)).mb(px(12.)).flex().flex_col()
}

/// Message avec un filet de couleur du côté de lecture.
pub fn alert(bg: u32, edge: u32) -> Div {
    let d = div().bg(rgb(bg)).rounded(px(3.)).px(px(14.)).py(px(11.)).mb(px(12.)).border_color(rgb(edge));
    if rtl() { d.border_r_3() } else { d.border_l_3() }
}

pub fn info() -> Div {
    alert(0x1f2a2a, VERDIGRIS)
}
pub fn warn() -> Div {
    alert(0x2c251c, COPPER)
}
pub fn error() -> Div {
    alert(0x2c1d1d, REDSTONE)
}

pub fn badge(id: impl Into<ElementId>, s: impl Into<SharedString>, good: bool) -> Stateful<Div> {
    let (bg, fg) = if good { (0x24352f, 0x9fd7c6) } else { (0x3a2c1d, 0xe5b27e) };
    say(id, s).flex_none().text_size(px(12.)).px(px(8.)).py(px(1.)).rounded(px(2.)).bg(rgb(bg)).text_color(rgb(fg))
}

pub fn dot(on: bool) -> Div {
    div().size(px(11.)).flex_none().rounded(px(1.)).bg(rgb(if on { GRASS } else { STONE }))
}

pub fn checkbox(id: impl Into<ElementId>, on: bool, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    stop(row().id(id))
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .gap(px(10.))
        .cursor_pointer()
        .rounded(px(3.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|s| s.border_color(rgb(GOLD)))
        .child(
            div()
                .size(px(15.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(2.))
                .border_1()
                .border_color(rgb(if on { VERDIGRIS } else { ASH }))
                .when(on, |d| d.bg(rgb(VERDIGRIS)))
                .text_size(px(11.))
                .text_color(rgb(0x13221e))
                .children(on.then_some("✓")),
        )
        .child(div().flex_1().min_w_0().child(text(label)))
}

// ---------------------------------------------------------------------------
// Pièces du Serveur
// ---------------------------------------------------------------------------
pub fn small(d: Stateful<Div>) -> Stateful<Div> {
    d.text_size(px(12.5))
}

pub fn heading(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    title(id, 3, s).text_size(px(16.))
}

/// Étiquette neutre.
pub fn tag(id: impl Into<ElementId>, s: impl Into<SharedString>, tone: Tone) -> Stateful<Div> {
    let s = s.into();
    let (bg, fg) = match tone {
        Tone::Plain => (TUFF, ASH),
        Tone::Good => (0x24352f, 0x9fd7c6),
        Tone::Warn => (0x3a2c1d, 0xe5b27e),
        Tone::Bad => (0x3a1f1c, 0xef8f86),
    };
    div().id(id).role(Role::Label).aria_label(s.clone()).flex_none().text_size(px(12.)).px(px(8.)).py(px(1.)).rounded(px(2.)).bg(rgb(bg)).text_color(rgb(fg)).child(text(s))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Plain,
    Good,
    Warn,
    Bad,
}

/// Barre d'avancement. None : durée inconnue.
pub fn progress(ratio: Option<f32>, still: bool) -> Div {
    use gpui::{Animation, AnimationExt, relative};
    let bar = div().h_full().bg(rgb(VERDIGRIS));
    div().h(px(6.)).w_full().rounded(px(1.)).bg(rgb(SEAM)).overflow_hidden().child(match ratio {
        Some(r) => bar.w(relative(r.clamp(0.0, 1.0))).into_any_element(),
        None if still => bar.w_full().opacity(0.5).into_any_element(),
        None => bar.w(relative(0.3)).with_animation("attente", Animation::new(std::time::Duration::from_millis(1200)).repeat(), |b, p| b.ml(relative(p * 1.3 - 0.3))).into_any_element(),
    })
}

/// Bouton discret (icône ou texte court).
pub fn quiet(id: impl Into<ElementId>, label: impl Into<SharedString>, shown: impl Into<SharedString>) -> Stateful<Div> {
    stop(div().id(id)).role(Role::Button).aria_label(label.into()).cursor_pointer().px(px(6.)).py(px(2.)).rounded(px(3.)).text_color(rgb(ASH)).hover(|s| s.text_color(rgb(BONE)).bg(rgb(TUFF))).focus_visible(|s| s.bg(rgb(TUFF_HI))).child(shown.into())
}

/// Zone qui défile et remplit la place restante.
pub fn scroller(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().overflow_y_scroll().px(px(22.)).pt(px(16.)).pb(px(24.))
}
