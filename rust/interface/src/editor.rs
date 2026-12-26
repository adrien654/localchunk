//! Éditeur de texte sur plusieurs lignes, pour les fichiers de configuration. Seules les lignes visibles sont
//! dessinées : un fichier de 1 Mo reste fluide.
use crate::widgets::{BONE, FONTS, GOLD, SEAM};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role, ScrollEvent, ShapedLine, SharedString, Style, TextRun, UTF16Selection, Window, actions, div, fill, point, prelude::*, px, relative, rgb, rgba, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(editor, [Up, Down, Left, Right, Home, End, PageUp, PageDown, SUp, SDown, SLeft, SRight, SHome, SEnd, Top, Bottom, All, Backspace, Delete, Enter, Tab, Copy, Cut, Paste, Undo, Redo, Save]);

pub fn bind_keys(cx: &mut App) {
    let c = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("up", Up, c), KeyBinding::new("down", Down, c), KeyBinding::new("left", Left, c), KeyBinding::new("right", Right, c), KeyBinding::new("home", Home, c), KeyBinding::new("end", End, c),
        KeyBinding::new("pageup", PageUp, c), KeyBinding::new("pagedown", PageDown, c), KeyBinding::new("shift-up", SUp, c), KeyBinding::new("shift-down", SDown, c), KeyBinding::new("shift-left", SLeft, c),
        KeyBinding::new("shift-right", SRight, c), KeyBinding::new("shift-home", SHome, c), KeyBinding::new("shift-end", SEnd, c), KeyBinding::new("ctrl-home", Top, c), KeyBinding::new("ctrl-end", Bottom, c),
        KeyBinding::new("ctrl-a", All, c), KeyBinding::new("backspace", Backspace, c), KeyBinding::new("delete", Delete, c), KeyBinding::new("enter", Enter, c), KeyBinding::new("tab", Tab, c),
        KeyBinding::new("ctrl-c", Copy, c), KeyBinding::new("ctrl-x", Cut, c), KeyBinding::new("ctrl-v", Paste, c), KeyBinding::new("ctrl-z", Undo, c), KeyBinding::new("ctrl-y", Redo, c), KeyBinding::new("ctrl-s", Save, c),
    ]);
}

pub enum EditorEvent {
    Changed,
    Save,
}

/// Ligne, puis octet dans la ligne.
type Pos = (usize, usize);

#[derive(Clone)]
struct Snapshot {
    lines: Vec<String>,
    cursor: Pos,
}

pub struct Editor {
    focus: FocusHandle,
    lines: Vec<String>,
    cursor: Pos,
    anchor: Pos,
    readonly: bool,
    scroll: Point<Pixels>,
    view: Bounds<Pixels>,
    line_height: Pixels,
    shown: Vec<(usize, ShapedLine)>,
    dragging: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Frappe continue : une seule étape d'annulation.
    typing: bool,
    reveal: bool,
}

impl EventEmitter<EditorEvent> for Editor {}
impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(text: &str, readonly: bool, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true), lines: split(text), cursor: (0, 0), anchor: (0, 0), readonly, scroll: point(px(0.), px(0.)), view: Bounds::default(), line_height: px(19.), shown: vec![], dragging: false,
            undo: vec![], redo: vec![], typing: false, reveal: false,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    fn range(&self) -> (Pos, Pos) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
    fn selected(&self) -> String {
        let (a, b) = self.range();
        if a.0 == b.0 { return self.lines[a.0][a.1..b.1].into(); }
        let mut out = self.lines[a.0][a.1..].to_owned();
        for l in &self.lines[a.0 + 1..b.0] { out.push('\n'); out.push_str(l); }
        out.push('\n');
        out + &self.lines[b.0][..b.1]
    }

    fn go(&mut self, to: Pos, select: bool, cx: &mut Context<Self>) {
        self.cursor = to;
        if !select { self.anchor = to; }
        (self.typing, self.reveal) = (false, true);
        cx.notify();
    }
    fn before(&self, (l, c): Pos) -> Pos {
        if c > 0 { return (l, self.lines[l][..c].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)); }
        if l > 0 { (l - 1, self.lines[l - 1].len()) } else { (0, 0) }
    }
    fn after(&self, (l, c): Pos) -> Pos {
        if let Some(g) = self.lines[l][c..].graphemes(true).next() { return (l, c + g.len()); }
        if l + 1 < self.lines.len() { (l + 1, 0) } else { (l, c) }
    }
    fn vertical(&self, by: isize) -> Pos {
        let col = self.lines[self.cursor.0][..self.cursor.1].graphemes(true).count();
        let l = self.cursor.0.saturating_add_signed(by).min(self.lines.len() - 1);
        (l, self.lines[l].grapheme_indices(true).nth(col).map_or(self.lines[l].len(), |(i, _)| i))
    }
    fn page(&self) -> isize {
        ((self.view.size.height / self.line_height) as isize - 1).max(1)
    }

    fn remember(&mut self, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push(Snapshot { lines: self.lines.clone(), cursor: self.cursor });
            // Mémoire bornée, même sur un gros fichier.
            let size: usize = self.lines.iter().map(|l| l.len() + 24).sum();
            let keep = (32 << 20) / size.max(1024);
            let extra = self.undo.len().saturating_sub(keep.clamp(5, 200));
            self.undo.drain(..extra);
        }
        self.redo.clear();
        self.typing = typing;
    }

    fn insert(&mut self, text: &str, typing: bool, cx: &mut Context<Self>) {
        if self.readonly { return; }
        self.remember(typing);
        let (a, b) = self.range();
        let tail = self.lines[b.0][b.1..].to_owned();
        let head = self.lines[a.0][..a.1].to_owned();
        let clean: String = text.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
        let mut new = split(&clean);
        new[0].insert_str(0, &head);
        let last = new.len() - 1;
        let col = new[last].len();
        new[last].push_str(&tail);
        self.lines.splice(a.0..=b.0, new);
        self.cursor = (a.0 + last, col);
        (self.anchor, self.reveal) = (self.cursor, true);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn erase(&mut self, to: Pos, cx: &mut Context<Self>) {
        if self.cursor == self.anchor { self.anchor = to; }
        if self.cursor != self.anchor { self.insert("", true, cx); }
    }

    fn travel(&mut self, back: bool, cx: &mut Context<Self>) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(s) = from.pop() else { return };
        to.push(Snapshot { lines: std::mem::replace(&mut self.lines, s.lines), cursor: self.cursor });
        (self.cursor, self.anchor, self.typing, self.reveal) = (s.cursor, s.cursor, false, true);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn at(&self, p: Point<Pixels>) -> Pos {
        let y = (p.y - self.view.top() + self.scroll.y).max(px(0.));
        let l = ((y / self.line_height) as usize).min(self.lines.len() - 1);
        let x = p.x - self.view.left() + self.scroll.x;
        (l, self.shown.iter().find(|(n, _)| *n == l).map_or(0, |(_, s)| s.closest_index_for_x(x)))
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.dragging = true;
        let p = self.at(e.position);
        self.go(p, e.modifiers.shift, cx);
        if e.click_count == 2 {
            // Mot sous la souris.
            let l = &self.lines[p.0];
            let word = l.split_word_bound_indices().find(|(i, w)| *i <= p.1 && p.1 < i + w.len());
            if let Some((i, n)) = word.map(|(i, w)| (i, w.len())) { (self.anchor, self.cursor) = ((p.0, i), (p.0, i + n)); }
        } else if e.click_count > 2 {
            (self.anchor, self.cursor) = ((p.0, 0), (p.0, self.lines[p.0].len()));
        }
    }

    fn wheel(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = e.delta.pixel_delta(window.line_height());
        let width = self.shown.iter().map(|(_, s)| s.width()).fold(px(0.), |a, b| if b > a { b } else { a });
        self.scroll.y = (self.scroll.y - d.y).max(px(0.)).min(self.bottom());
        self.scroll.x = (self.scroll.x - d.x).min((width - self.view.size.width + px(24.)).max(px(0.))).max(px(0.));
        cx.stop_propagation();
        cx.notify();
    }
    fn bottom(&self) -> Pixels {
        (self.line_height * (self.lines.len() as f32 + 1.0) - self.view.size.height).max(px(0.))
    }
}

fn split(t: &str) -> Vec<String> {
    t.replace("\r\n", "\n").split('\n').map(str::to_owned).collect()
}

fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}
fn from16(s: &str, n: usize) -> usize {
    let mut u = 0;
    s.char_indices().find(|(_, c)| { let done = u >= n; u += c.len_utf16(); done }).map_or(s.len(), |(i, _)| i)
}

/// Pour les claviers composés : le « document » présenté au système est la ligne en cours.
impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let l = &self.lines[self.cursor.0];
        let (a, b) = (from16(l, r.start), from16(l, r.end));
        actual.replace(utf16(&l[..a])..utf16(&l[..b]));
        Some(l[a..b.max(a)].into())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let n = utf16(&self.lines[self.cursor.0][..self.cursor.1]);
        Some(UTF16Selection { range: n..n, reversed: false })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        let c = from16(&self.lines[self.cursor.0], r.end);
        self.go((self.cursor.0, c), false, cx);
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(utf16(&self.lines[self.cursor.0]))
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = r {
            let l = &self.lines[self.cursor.0];
            (self.anchor, self.cursor) = ((self.cursor.0, from16(l, r.start)), (self.cursor.0, from16(l, r.end)));
        }
        self.insert(text, true, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, w: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(r, text, w, cx);
    }
    fn bounds_for_range(&mut self, _: Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let x = self.shown.iter().find(|(n, _)| *n == self.cursor.0)?.1.x_for_index(self.cursor.1);
        Some(Bounds::new(point(b.left() + x - self.scroll.x, b.top() + self.line_height * self.cursor.0 as f32 - self.scroll.y), size(px(1.), self.line_height)))
    }
    fn selection_bounds_for_range(&mut self, r: Range<usize>, b: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(r, b, w, cx).into_iter().collect()
    }
    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let (l, c) = self.at(p);
        (l == self.cursor.0).then(|| utf16(&self.lines[l][..c]))
    }
}

struct Paper(Entity<Editor>);

impl Element for Paper {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut s = Style::default();
        s.size.width = relative(1.).into();
        s.size.height = relative(1.).into();
        (window.request_layout(s, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let h = window.line_height();
        self.0.update(cx, |e, _| {
            (e.view, e.line_height) = (b, h);
            let shape = |e: &Editor, n: usize, w: &Window| {
                let t: SharedString = e.lines[n].replace('\t', " ").into();
                let run = TextRun { len: t.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
                w.text_system().shape_line(t, font_size, &[run], None)
            };
            if std::mem::take(&mut e.reveal) {
                let y = h * e.cursor.0 as f32;
                e.scroll.y = e.scroll.y.min(y).max(y + h * 2.0 - b.size.height).max(px(0.));
                let x = shape(e, e.cursor.0, window).x_for_index(e.cursor.1);
                e.scroll.x = e.scroll.x.min((x - px(24.)).max(px(0.))).max(x + px(24.) - b.size.width).max(px(0.));
            }
            e.scroll.y = e.scroll.y.min(e.bottom());
            let first = ((e.scroll.y / h) as usize).min(e.lines.len() - 1);
            let last = (first + (b.size.height / h) as usize + 2).min(e.lines.len());
            e.shown = (first..last).map(|n| (n, shape(e, n, window))).collect();
        });
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(b, self.0.clone()), cx);
        let e = self.0.read(cx);
        let (h, scroll, (a, z), cursor, shown) = (e.line_height, e.scroll, e.range(), e.cursor, e.shown.clone());
        let on = focus.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
            for (n, line) in shown {
                let o = point(b.left() - scroll.x, b.top() + h * n as f32 - scroll.y);
                if a != z && (a.0..=z.0).contains(&n) {
                    let x0 = if n == a.0 { line.x_for_index(a.1) } else { px(0.) };
                    let x1 = if n == z.0 { line.x_for_index(z.1) } else { line.width() + px(6.) };
                    window.paint_quad(fill(Bounds::new(point(o.x + x0, o.y), size(x1 - x0, h)), rgba(0x3f7a6bcc)));
                }
                if on && n == cursor.0 {
                    window.paint_quad(fill(Bounds::new(point(o.x + line.x_for_index(cursor.1), o.y), size(px(1.), h)), rgb(BONE)));
                }
                let _ = line.paint(o, h, gpui::TextAlign::Left, None, window, cx);
            }
        });
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edge = if self.focus.is_focused(window) { GOLD } else { SEAM };
        macro_rules! go {
            ($d:expr, $a:ty, $sel:expr, $f:expr) => {
                $d.on_action(cx.listener(|e: &mut Self, _: &$a, _, cx| { let p: Pos = $f(e); e.go(p, $sel, cx); }))
            };
        }
        let d = div().id("editeur").role(Role::TextInput).key_context("Editor").track_focus(&self.focus).size_full().cursor(CursorStyle::IBeam).bg(rgb(0x121418)).border_1().border_color(rgb(edge)).rounded(px(3.)).p(px(8.))
            .font_family(FONTS.2).text_size(px(13.)).line_height(px(19.)).text_color(rgb(BONE));
        let d = go!(d, Up, false, |e: &Self| e.vertical(-1));
        let d = go!(d, Down, false, |e: &Self| e.vertical(1));
        let d = go!(d, SUp, true, |e: &Self| e.vertical(-1));
        let d = go!(d, SDown, true, |e: &Self| e.vertical(1));
        let d = go!(d, PageUp, false, |e: &Self| e.vertical(-e.page()));
        let d = go!(d, PageDown, false, |e: &Self| e.vertical(e.page()));
        let d = go!(d, Left, false, |e: &Self| if e.cursor == e.anchor { e.before(e.cursor) } else { e.range().0 });
        let d = go!(d, Right, false, |e: &Self| if e.cursor == e.anchor { e.after(e.cursor) } else { e.range().1 });
        let d = go!(d, SLeft, true, |e: &Self| e.before(e.cursor));
        let d = go!(d, SRight, true, |e: &Self| e.after(e.cursor));
        let d = go!(d, Home, false, |e: &Self| (e.cursor.0, 0));
        let d = go!(d, End, false, |e: &Self| (e.cursor.0, e.lines[e.cursor.0].len()));
        let d = go!(d, SHome, true, |e: &Self| (e.cursor.0, 0));
        let d = go!(d, SEnd, true, |e: &Self| (e.cursor.0, e.lines[e.cursor.0].len()));
        let d = go!(d, Top, false, |_: &Self| (0, 0));
        let d = go!(d, Bottom, false, |e: &Self| (e.lines.len() - 1, e.lines[e.lines.len() - 1].len()));
        d.on_action(cx.listener(|e, _: &All, _, cx| { e.anchor = (0, 0); let p = (e.lines.len() - 1, e.lines[e.lines.len() - 1].len()); e.go(p, true, cx); e.reveal = false; }))
            .on_action(cx.listener(|e, _: &Backspace, _, cx| { let p = e.before(e.cursor); e.erase(p, cx) }))
            .on_action(cx.listener(|e, _: &Delete, _, cx| { let p = e.after(e.cursor); e.erase(p, cx) }))
            .on_action(cx.listener(|e, _: &Enter, _, cx| {
                // Même retrait que la ligne en cours, comme attendu dans un YAML.
                let l = &e.lines[e.range().0.0];
                let pad: String = l[..e.range().0.1].chars().take_while(|c| *c == ' ').collect();
                e.insert(&format!("\n{pad}"), false, cx)
            }))
            .on_action(cx.listener(|e, _: &Tab, window, cx| if e.readonly { window.focus_next(cx) } else { e.insert("  ", true, cx) }))
            .on_action(cx.listener(|e, _: &Copy, _, cx| if e.cursor != e.anchor { cx.write_to_clipboard(ClipboardItem::new_string(e.selected())) }))
            .on_action(cx.listener(|e, _: &Cut, _, cx| if e.cursor != e.anchor && !e.readonly { cx.write_to_clipboard(ClipboardItem::new_string(e.selected())); e.insert("", false, cx) }))
            .on_action(cx.listener(|e, _: &Paste, _, cx| if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) { e.insert(&t, false, cx) }))
            .on_action(cx.listener(|e, _: &Undo, _, cx| e.travel(true, cx)))
            .on_action(cx.listener(|e, _: &Redo, _, cx| e.travel(false, cx)))
            .on_action(cx.listener(|_, _: &Save, _, cx| cx.emit(EditorEvent::Save)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, _| e.dragging = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|e, _, _, _| e.dragging = false))
            .on_mouse_move(cx.listener(|e, m: &MouseMoveEvent, _, cx| if e.dragging && m.dragging() { let p = e.at(m.position); e.go(p, true, cx) }))
            .on_scroll(cx.listener(Self::wheel))
            .child(Paper(cx.entity()))
    }
}
