//! The small pictures by which a listening view is chosen, and where they stand:
//! in the panel of the experiments and in the settings.

use gpui::{
    BorderStyle, Bounds, Hsla, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point, StrokeOptions,
    Styled, Window, canvas, fill, point, px, quad, size,
};

use crate::experiments::ListeningStyle;
use crate::header::Rect;

/// From this width on there are five beside each other, and three under it.
const WIDE: f32 = 460.0;
const ROW: f32 = 68.0;
/// Between two tiles, either way.
const GAP: f32 = 4.0;
/// The room of a picture.
const PICTURE: (f32, f32) = (60.0, 36.0);
/// What is in front, and what is behind it.
const INK: (f32, f32) = (0.9, 0.35);

fn columns(width: f32) -> usize {
    if width >= WIDE { 5 } else { 3 }
}

/// Where `count` tiles stand in a place of this width.
pub fn tiles(width: f32, count: usize) -> Vec<Rect> {
    let columns = columns(width);
    let step = (width + GAP) / columns as f32;
    let at = |i: usize| Rect { x: (i % columns) as f32 * step, y: (i / columns) as f32 * ROW, w: step - GAP, h: ROW - GAP };
    (0..count).map(at).collect()
}

/// How high all of them are together.
pub fn tiles_height(width: f32, count: usize) -> f32 {
    count.div_ceil(columns(width)) as f32 * ROW
}

/// What a view looks like, in lines and squares of `ink`.
pub fn picture(style: ListeningStyle, ink: Hsla) -> impl IntoElement {
    canvas(|_, _, _| {}, move |b: Bounds<Pixels>, _, window: &mut Window, _| paint(style, b.origin, ink, window))
        .w(px(PICTURE.0))
        .h(px(PICTURE.1))
        .flex_none()
}

fn paint(style: ListeningStyle, from: Point<Pixels>, ink: Hsla, window: &mut Window) {
    let (front, back) = (ink.opacity(INK.0), ink.opacity(INK.1));
    let at = |x: f32, y: f32| from + point(px(x), px(y));
    let bar = |window: &mut Window, x: f32, y: f32, w: f32, h: f32, ink: Hsla| {
        window.paint_quad(fill(Bounds { origin: at(x, y), size: size(px(w), px(h)) }, ink));
    };
    match style {
        ListeningStyle::Sleeve => {
            bar(window, 17.0, 5.0, 26.0, 26.0, back);
            let ring = Bounds { origin: at(24.0, 12.0), size: size(px(12.0), px(12.0)) };
            window.paint_quad(quad(ring, px(6.0), gpui::transparent_black(), px(2.0), front, BorderStyle::Solid));
        }
        ListeningStyle::Overtones => {
            for (i, long) in [9.0, 14.0, 18.0, 16.0, 17.0, 12.0, 8.0].into_iter().enumerate() {
                let y = 9.0 + i as f32 * 17.0 / 6.0;
                bar(window, 19.0 - long, y, long, 1.0, back);
                bar(window, 41.0, y, long, 1.0, back);
            }
            bar(window, 21.0, 9.0, 18.0, 18.0, front);
        }
        ListeningStyle::LineByLine => {
            for (i, peak) in [24.0, 35.0, 28.0, 39.0, 22.0, 32.0, 37.0, 26.0].into_iter().enumerate() {
                let y = 8.5 + i as f32 * 3.5;
                let mut row = stroke(1.0);
                row.move_to(at(14.0, y));
                row.line_to(at(peak - 7.0, y));
                row.cubic_bezier_to(at(peak, y - 5.0), at(peak - 3.5, y), at(peak - 3.5, y - 5.0));
                row.cubic_bezier_to(at(peak + 7.0, y), at(peak + 3.5, y - 5.0), at(peak + 3.5, y));
                row.line_to(at(46.0, y));
                draw(row, front, window);
            }
        }
        ListeningStyle::StillWater => {
            bar(window, 23.0, 7.0, 14.0, 14.0, front);
            bar(window, 8.0, 21.0, 44.0, 1.0, back);
            for (i, wide) in [26.0, 19.0, 12.0, 6.0].into_iter().enumerate() {
                let pale = back.opacity(1.0 - 0.2 * i as f32);
                bar(window, 30.0 - wide / 2.0, 24.0 + 3.0 * i as f32, wide, 1.0, pale);
            }
        }
        ListeningStyle::PaintedWall => {
            let (sin, cos) = (-25f32).to_radians().sin_cos();
            // How far each lies under the middle, how far along, and half its length.
            for (under, along, half) in [(-13.0, -10.0, 12.0), (-6.5, -3.0, 19.0), (0.0, 0.0, 26.0), (6.5, 3.0, 17.0), (13.0, 10.0, 13.0)] {
                let on = |t: f32| at(30.0 + cos * t - sin * under, 18.0 + sin * t + cos * under);
                let mut mark = stroke(6.0);
                mark.move_to(on(along - half));
                mark.line_to(on(along + half));
                draw(mark, back, window);
            }
            bar(window, 23.0, 11.0, 14.0, 14.0, front);
        }
    }
}

fn stroke(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn draw(path: PathBuilder, ink: Hsla, window: &mut Window) {
    if let Ok(path) = path.build() {
        window.paint_path(path, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_fit() {
        for width in [252.0, 332.0, 560.0] {
            for count in [3, 5] {
                let all = tiles(width, count);
                assert_eq!(all.len(), count);
                let high = tiles_height(width, count);
                for (i, a) in all.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.x + a.w <= width + 0.01 && a.y + a.h <= high, "{width} {count}: {a:?}");
                    assert!(a.w >= 44.0 && a.h >= 44.0, "{width} {count}: {a:?}");
                    assert!(a.w >= PICTURE.0 && a.h >= PICTURE.1);
                    for b in &all[i + 1..] {
                        assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y, "{a:?} {b:?}");
                    }
                }
            }
        }
        let rows = tiles(332.0, 5).iter().filter(|t| t.x == 0.0).count();
        assert_eq!((rows, tiles_height(332.0, 5)), (2, 2.0 * ROW));
    }
}
