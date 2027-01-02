use crate::bidi::{Piece, mark, pieces};
use crate::i18n::rtl;
use gpui::{AnyElement, App, Div, ElementId, FontWeight, Role, SharedString, Stateful, Toggled, div, prelude::*, px, rgb};

pub const INK: u32 = 0x0d0e14;
pub const CREAM: u32 = 0xf4f3f8;
pub const MIST: u32 = 0xa9abb6;
pub const GREY: u32 = 0x8a8c99;
pub const WHITE: u32 = 0xffffff;
pub const ACCENT: u32 = 0x7a3cff;
pub const ACCENT_HI: u32 = 0x6a2cf0;
pub const LILAC: u32 = 0xcdbcff;
pub const MINT: u32 = 0x8cf0d3;
pub const LIVE: u32 = 0x2fc48d;
pub const GOLD: u32 = 0xffd27a;
pub const ORANGE: u32 = 0xffa85c;
pub const CORAL: u32 = 0xff7a5c;
pub const BLUSH: u32 = 0xffb3a8;
pub const FOCUS: u32 = 0x9b73ff;

static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_dark(on: bool) {
    DARK.store(on, std::sync::atomic::Ordering::Relaxed);
}

macro_rules! shades {
    ($($name:ident $light:literal $dark:literal)*) => { $(pub fn $name() -> u32 { if dark() { $dark } else { $light } })* };
}
shades! {
    ground 0xf8f6fd 0x000000
    flank 0xf1edfb 0x0b0c11
    flank_hi 0xe6dff6 0x191b23
    flank_on 0xdacff3 0x2a2d38
    paper 0xffffff 0x16181f
    plain 0xffffff 0x1f222a
    sand 0xefeaf9 0x1f222a
    sand_hi 0xe2daf3 0x2a2d38
    fore 0x15121f 0xffffff
    soft 0x5b566b 0xa9abb6
    faint 0x706a83 0x8f919d
    edge 0xded8ec 0x262933
    outline 0x8f84b0 0x62677c
    leaf 0x5a22d8 0xb79bff
    fine 0x0a6b4e 0x7fe0b8
    red 0x9f2716 0xffa79c
    amber 0x8a4b00 0xffd093
    rose 0xfde6ec 0x3a1c28
    good 0xe4f7ee 0x10332a
    caution 0xfff0cf 0x38290f
    alarm 0xffe0dc 0x42191d
    danger 0xffcdc6 0x642830
    danger_hi 0xffb9b0 0x7a323b
    curve_cpu 0x6a2cf0 0xa98bff
    curve_ram 0x128a66 0x8cf0d3
    curve_gpu 0x2f5fe0 0x85a5ff
}

#[cfg(windows)]
pub const FONTS: (&str, &str, &str) = ("Onest", "Spectral", "Cascadia Mono");
#[cfg(not(windows))]
pub const FONTS: (&str, &str, &str) = ("Onest", "Spectral", "monospace");

pub fn load_fonts(cx: &App) {
    let fonts: [&'static [u8]; 5] = [
        include_bytes!("../fonts/spectral-500.ttf"),
        include_bytes!("../fonts/onest-400.ttf"),
        include_bytes!("../fonts/onest-500.ttf"),
        include_bytes!("../fonts/onest-600.ttf"),
        include_bytes!("../fonts/onest-700.ttf"),
    ];
    let _ = cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect());
}

static LOGO: std::sync::LazyLock<std::sync::Arc<gpui::Image>> = std::sync::LazyLock::new(|| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../images/logo.png").to_vec())));

pub fn logo(size: f32) -> gpui::Img {
    gpui::img(LOGO.clone()).size(px(size)).flex_none()
}

thread_local!(static INERT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
pub(crate) static MODAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn behind<T>(modal: bool, f: impl FnOnce() -> T) -> T {
    MODAL.store(modal, std::sync::atomic::Ordering::Relaxed);
    INERT.set(modal);
    let r = f();
    INERT.set(false);
    r
}

pub fn stop(d: Stateful<Div>) -> Stateful<Div> {
    if INERT.get() { d } else { d.tab_index(0) }
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(8.)).when(rtl(), |d| d.flex_row_reverse())
}

pub fn row_end() -> Div {
    if rtl() { row().justify_start() } else { row().justify_end() }
}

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

pub fn say(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    let s = s.into();
    div().id(id).role(Role::Label).aria_label(s.clone()).child(text(s))
}

pub fn title(id: impl Into<ElementId>, level: usize, s: impl Into<SharedString>) -> Stateful<Div> {
    say(id, s).role(Role::Heading).aria_level(level).font_family(FONTS.1).font_weight(FontWeight::MEDIUM)
}

pub fn muted(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    say(id, s).text_size(px(12.5)).text_color(rgb(soft()))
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
    let (bg, fg, hover) = match kind {
        Kind::Plain => (plain(), fore(), sand_hi()),
        Kind::Primary => (ACCENT, WHITE, ACCENT_HI),
        Kind::Danger => (danger(), red(), danger_hi()),
        Kind::Link => (0, leaf(), 0),
    };
    let b = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .rounded(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(fg))
        .child(text(label));
    let b = if kind == Kind::Link {
        b.when(on, |b| b.hover(|s| s.underline()))
    } else {
        b.px(px(16.)).py(px(7.)).flex().justify_center().bg(rgb(bg)).border_1().border_color(rgb(if kind == Kind::Plain { edge() } else { bg })).when(on, |b| b.hover(|s| s.bg(rgb(hover))).active(|s| s.opacity(0.85)))
    };
    if on { stop(b).cursor_pointer().focus_visible(|s| s.border_1().border_color(rgb(if kind == Kind::Primary { fore() } else { FOCUS }))) } else { b.opacity(0.42).cursor_not_allowed() }
}

pub fn card() -> Div {
    div().bg(rgb(paper())).border_1().border_color(rgb(edge())).rounded(px(16.)).px(px(18.)).py(px(15.)).mb(px(14.)).flex().flex_col()
}

pub fn alert(bg: u32) -> Div {
    div().bg(rgb(bg)).rounded(px(14.)).px(px(16.)).py(px(12.)).mb(px(12.)).border_1().border_color(rgb(edge()))
}

pub fn info() -> Div {
    alert(good())
}
pub fn warn() -> Div {
    alert(caution())
}
pub fn error() -> Div {
    alert(alarm())
}

pub fn badge(id: impl Into<ElementId>, s: impl Into<SharedString>, good: bool) -> Stateful<Div> {
    let (bg, fg) = if good { (MINT, INK) } else { (GOLD, INK) };
    say(id, s).flex_none().text_size(px(12.)).px(px(10.)).py(px(2.)).rounded(px(11.)).bg(rgb(bg)).text_color(rgb(fg))
}

pub fn dot(on: bool) -> Div {
    div().size(px(10.)).flex_none().rounded_full().bg(rgb(if on { LIVE } else { GREY }))
}

pub fn checkbox(id: impl Into<ElementId>, on: bool, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    stop(row().id(id))
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .gap(px(10.))
        .cursor_pointer()
        .rounded(px(12.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|s| s.border_color(rgb(FOCUS)))
        .child(
            div()
                .size(px(18.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(if on { ACCENT } else { outline() }))
                .bg(rgb(if on { ACCENT } else { paper() }))
                .text_size(px(12.))
                .text_color(rgb(WHITE))
                .font_weight(FontWeight::BOLD)
                .children(on.then_some("✓")),
        )
        .child(div().flex_1().min_w_0().child(text(label)))
}

pub fn small(d: Stateful<Div>) -> Stateful<Div> {
    d.text_size(px(12.5))
}

pub fn heading(id: impl Into<ElementId>, s: impl Into<SharedString>) -> Stateful<Div> {
    title(id, 3, s).text_size(px(17.))
}

pub fn tag(id: impl Into<ElementId>, s: impl Into<SharedString>, tone: Tone) -> Stateful<Div> {
    let s = s.into();
    let (bg, fg) = match tone {
        Tone::Plain => (sand_hi(), fore()),
        Tone::Good => (MINT, INK),
        Tone::Warn => (GOLD, INK),
        Tone::Bad => (BLUSH, INK),
    };
    div().id(id).role(Role::Label).aria_label(s.clone()).flex_none().text_size(px(12.)).px(px(10.)).py(px(2.)).rounded(px(11.)).bg(rgb(bg)).text_color(rgb(fg)).child(text(s))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Plain,
    Good,
    Warn,
    Bad,
}

pub fn progress(ratio: Option<f32>, still: bool) -> Div {
    use gpui::{Animation, AnimationExt, relative};
    let bar = div().h_full().rounded(px(4.)).bg(rgb(ACCENT));
    div().h(px(8.)).w_full().rounded(px(4.)).bg(rgb(sand_hi())).overflow_hidden().child(match ratio {
        Some(r) => bar.w(relative(r.clamp(0.0, 1.0))).into_any_element(),
        None if still => bar.w_full().opacity(0.5).into_any_element(),
        None => bar.w(relative(0.3)).with_animation("attente", Animation::new(std::time::Duration::from_millis(1200)).repeat(), |b, p| b.ml(relative(p * 1.3 - 0.3))).into_any_element(),
    })
}

pub fn quiet(id: impl Into<ElementId>, label: impl Into<SharedString>, shown: impl Into<SharedString>) -> Stateful<Div> {
    stop(div().id(id)).role(Role::Button).aria_label(label.into()).cursor_pointer().px(px(6.)).py(px(2.)).rounded(px(12.)).text_color(rgb(soft())).hover(|s| s.text_color(rgb(fore())).bg(rgb(sand()))).focus_visible(|s| s.bg(rgb(sand_hi()))).child(shown.into())
}

pub fn scroller(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().overflow_y_scroll().px(px(22.)).pt(px(16.)).pb(px(24.))
}
