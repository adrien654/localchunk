//! Courbe : la valeur actuelle est l'information principale.
use crate::widgets::{ASH, FONTS, SEAM, row, text};
use gpui::{Div, FontWeight, PathBuilder, SharedString, canvas, div, fill, point, prelude::*, px, rgb, size};

/// `points` : du plus ancien au plus récent, None = pas de mesure. `keep` : nombre de points sur toute la largeur.
pub fn chart(label: SharedString, value: String, points: Vec<Option<f32>>, max: f32, keep: usize, color: u32) -> Div {
    let line = canvas(
        |_, _, _| (),
        move |b, (), window, _| {
            for i in 1..4 {
                let y = b.top() + b.size.height * (i as f32 / 4.0);
                window.paint_quad(fill(gpui::Bounds::new(point(b.left(), y), size(b.size.width, px(1.))), rgb(SEAM)));
            }
            let step = b.size.width / (keep.max(2) - 1) as f32;
            let first = keep.saturating_sub(points.len());
            let at = |i: usize, v: f32| point(b.left() + step * (first + i) as f32, b.bottom() - px(1.) - (b.size.height - px(2.)) * (v / max.max(0.001)).clamp(0.0, 1.0));
            let mut i = 0;
            while i < points.len() {
                let n = points[i..].iter().take_while(|p| p.is_some()).count();
                if n >= 2 {
                    let mut p = PathBuilder::stroke(px(2.));
                    p.move_to(at(i, points[i].unwrap_or(0.0)));
                    (1..n).for_each(|k| p.line_to(at(i + k, points[i + k].unwrap_or(0.0))));
                    if let Ok(p) = p.build() { window.paint_path(p, rgb(color)); }
                }
                i += n.max(1);
            }
        },
    );
    div()
        .flex()
        .flex_col()
        .child(row().justify_between().child(div().text_size(px(12.5)).text_color(rgb(ASH)).child(text(label))).child(div().flex_none().font_family(FONTS.1).font_weight(FontWeight::SEMIBOLD).text_size(px(17.)).child(value)))
        .child(div().mt(px(8.)).h(px(64.)).w_full().child(line.size_full()))
}
