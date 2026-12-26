//! The lens in the strip of covers: under the pointer a part of the strip opens
//! in place, where songs are wide enough to be hit. How it moves is in
//! [`crate::wall::Lens`].
//!
//! Nothing is baked for a movement. The covers in it are those that the strip was
//! baked from. A worker makes each ready for the atlas once, some ahead of the
//! pointer, and until then it is the colour of its record.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, ContentMask, Context, Corners, Hsla, IntoElement, ParentElement, Pixels, RenderImage, Styled,
    Window, div, fill, point, px, size,
};
use phlow_library::CoverKey;
use phlow_theme::Tokens;

use super::{Pointed, Spot};
use crate::art::to_render;
use crate::flat::{self, light};
use crate::glass::{hsla, layer, paint_bitmap};
use crate::header::Rect;
use crate::root::{PhlowRoot, shadow, white};
use crate::stack::Sprite;
use crate::wall::{EDGES, LENS_HEIGHT, LENS_OVER, Lens, NO_ART, cover_at, ground, mark_in, runs};

/// How long it takes to open or close.
const TURN: Duration = Duration::from_millis(120);
/// Its corners in glass.
const CORNER: f32 = 8.0;
/// How dark it is in it beside the record that is meant, so that the next one can
/// still be chosen, and beside what a drag keeps.
const BESIDE: f32 = 0.2;
const LEFT_OUT: f32 = 0.42;
/// And on the strip around it, which steps back while the lens is there.
const BEHIND: f32 = 0.4;
/// The line along the foot of the record that is meant: its ground, the line on
/// that, and the least width of the song on it, which is the bright part.
const FOOT: f32 = 5.0;
const FOOT_LINE: f32 = 3.0;
const FOOT_SONG: f32 = 5.0;
/// How far from the sides a round corner cuts nothing off the line, and how far it
/// stays from them where there is room.
const INSET: (f32, f32) = (4.0, 10.0);
/// Records to both sides whose covers are made ready before the hand is there.
const AHEAD: usize = 48;
/// Covers kept ready.
const KEPT: usize = 240;

/// The way between closed and open, which may turn round at any time.
#[derive(Clone, Copy, Debug)]
struct Turn {
    open: bool,
    from: f32,
    since: Instant,
}

impl Turn {
    /// How far open it is at `now`, or if it is to be `still` at once.
    fn at(&self, still: bool, now: Instant) -> f32 {
        if still {
            return f32::from(u8::from(self.open));
        }
        let way = now.saturating_duration_since(self.since).as_secs_f32() / TURN.as_secs_f32();
        (self.from + if self.open { way } else { -way }).clamp(0.0, 1.0)
    }

    fn to(&mut self, open: bool, still: bool, now: Instant) {
        if self.open != open {
            *self = Self { open, from: self.at(still, now), since: now };
        }
    }
}

/// The lens that is open, or on its way.
pub(super) struct Shown {
    pub(super) lens: Lens,
    /// The table that it is over.
    rev: u64,
    turn: Turn,
    /// The song under the pointer, and all that is lit.
    row: usize,
    lit: Range<usize>,
}

#[derive(Default)]
pub(in crate::root) struct Glass {
    pub(super) shown: Option<Shown>,
    /// Where the records of a table begin that stand beside each other.
    runs: Option<(u64, Rc<[usize]>)>,
    faces: HashMap<CoverKey, Face>,
    making: bool,
}

impl Glass {
    /// The lens, unless it is on its way out.
    pub(in crate::root) fn open(&self) -> Option<&Lens> {
        self.shown.as_ref().filter(|s| s.turn.open).map(|s| &s.lens)
    }

    /// What is lit in it.
    #[cfg(test)]
    pub(in crate::root) fn lit(&self) -> Option<Range<usize>> {
        self.shown.as_ref().map(|s| s.lit.clone())
    }

    /// Everything that may be in the atlas.
    pub(super) fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.faces.into_values().map(|face| face.image)
    }

    fn runs(&mut self, spot: &Spot) -> Rc<[usize]> {
        match &self.runs {
            Some((rev, runs)) if *rev == spot.table.rev() => runs.clone(),
            _ => {
                let runs: Rc<[usize]> = runs(&spot.table).into();
                self.runs = Some((spot.table.rev(), runs.clone()));
                runs
            }
        }
    }

    /// A lens for the strip, if its songs need one.
    pub(super) fn fits(&mut self, spot: &Spot) -> Option<Lens> {
        let runs = spot.strip.then(|| self.runs(spot))?;
        Lens::new(&spot.grid, runs.len())
    }
}

/// The rows of the record that `row` is in.
fn run_of(runs: &[usize], n: usize, row: usize) -> Range<usize> {
    let next = runs.partition_point(|run| *run <= row);
    runs[next.saturating_sub(1)]..runs.get(next).copied().unwrap_or(n)
}

/// A cover ready for the atlas.
struct Face {
    /// The side that was asked for.
    side: u32,
    image: Arc<RenderImage>,
    /// What is beside it where a record is wider than its cover.
    ground: Hsla,
}

fn solid([r, g, b]: [u8; 3]) -> Hsla {
    gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
}

/// A record in the lens, in places on the strip.
struct Piece {
    from: f32,
    to: f32,
    /// What is seen for want of a cover, and beside it.
    ground: Hsla,
    face: Option<Arc<RenderImage>>,
}

impl PhlowRoot {
    /// The pointer is over the strip at `x` of the window. Returns the row that it
    /// is on in the lens, which opens for it. None where there is none.
    pub(super) fn aim_lens(&mut self, spot: &Spot, x: f32, cx: &mut Context<Self>) -> Option<usize> {
        let (x, n) = (x - spot.art.x, spot.grid.n);
        let new = self.wall.glass.fits(spot).filter(|_| x <= n as f32 * spot.grid.w + LENS_OVER);
        let Some(mut lens) = new else {
            self.close_lens(cx);
            return None;
        };
        let (still, now, rev) = (self.still(), Instant::now(), spot.table.rev());
        let old = self.wall.glass.shown.take().filter(|s| s.rev == rev && s.lens.suits(&spot.grid));
        let turn = match &old {
            Some(old) if old.turn.open => {
                lens = old.lens;
                lens.follow(x);
                old.turn
            }
            Some(old) => {
                lens.enter(x);
                let mut turn = old.turn;
                turn.to(true, still, now);
                turn
            }
            None => {
                lens.enter(x);
                Turn { open: true, from: 0.0, since: now }
            }
        };
        let row = lens.row(&spot.grid, x);
        let lit = run_of(&self.wall.glass.runs(spot), n, row);
        if old.is_none_or(|old| !old.turn.open || old.lens != lens || old.row != row || old.lit != lit) {
            cx.notify();
        }
        self.wall.glass.shown = Some(Shown { lens, rev, turn, row, lit });
        Some(row)
    }

    /// The same while the covers are held, since `start` songs from the left. The
    /// rows that are kept if it ends here.
    pub(super) fn sweep_lens(&mut self, spot: &Spot, start: f32, x: f32, cx: &mut Context<Self>) -> Option<Range<usize>> {
        // Beyond the ends is at the ends.
        let x = x.clamp(spot.art.x, spot.art.x + spot.grid.n as f32 * spot.grid.w);
        self.aim_lens(spot, x, cx)?;
        let runs = self.wall.glass.runs(spot);
        let shown = self.wall.glass.shown.as_mut()?;
        Some(shown.lens.keep(&runs, spot.grid.n, start, shown.lens.song(x - spot.art.x)))
    }

    pub(super) fn close_lens(&mut self, cx: &mut Context<Self>) {
        let (still, now) = (self.still(), Instant::now());
        if let Some(shown) = self.wall.glass.shown.as_mut().filter(|s| s.turn.open) {
            shown.turn.to(false, still, now);
            cx.notify();
        }
    }

    /// Takes away a lens that has closed. Returns whether one is on its way.
    pub(super) fn advance_lens(&mut self, now: Instant) -> bool {
        let still = self.still();
        let Some(shown) = &self.wall.glass.shown else { return false };
        let at = shown.turn.at(still, now);
        if at == 0.0 && !shown.turn.open {
            self.wall.glass.shown = None;
            return false;
        }
        at != f32::from(u8::from(shown.turn.open))
    }

    /// Whether the lens is there, also on its way out.
    pub(super) fn lens_shows(&self) -> bool {
        self.wall.glass.shown.is_some()
    }

    /// The lens for this frame, over the strip it darkens, and the mark under it of how
    /// little of the strip it shows.
    pub(super) fn lens_elements(&mut self, spot: &Spot, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The window has another size, or the songs are others.
        let fits = |s: &Shown| spot.strip && s.rev == spot.table.rev() && s.lens.suits(&spot.grid);
        if !self.wall.glass.shown.as_ref().is_some_and(fits) {
            self.wall.glass.shown = None;
            return Vec::new();
        }
        let runs = self.wall.glass.runs(spot);
        let still = self.still();
        let Some(shown) = &self.wall.glass.shown else { return Vec::new() };
        let (lens, n, row) = (shown.lens, spot.grid.n, shown.row);
        let open = shown.turn.at(still, Instant::now());
        let open = 1.0 - (1.0 - open).powi(3);
        let sweep = self.wall.sweep.filter(|s| s.on && s.rev == shown.rev);
        let lit = sweep.map_or_else(|| shown.lit.clone(), |s| s.range());
        let (left, right) = lens.span();

        // ---- the records in it
        let first = runs.partition_point(|run| *run as f32 <= lens.song(left)).saturating_sub(1);
        let last = runs.partition_point(|run| (*run as f32) < lens.song(right));
        self.make_faces(spot, &runs[first.saturating_sub(AHEAD)..(last + AHEAD).min(runs.len())], cx);
        let pieces: Vec<Piece> = (first..last)
            .map(|i| {
                let album = spot.table.album(runs[i]);
                let face = album.cover.and_then(|key| self.wall.glass.faces.get(&key));
                Piece {
                    from: lens.place(runs[i] as f32),
                    to: lens.place(runs.get(i + 1).copied().unwrap_or(n) as f32),
                    ground: face.map_or_else(
                        || solid(album.palette.as_ref().map_or(NO_ART, |p| p.background)),
                        |face| face.ground,
                    ),
                    face: face.map(|face| face.image.clone()),
                }
            })
            .collect();
        let songs = |rows: Range<usize>| (lens.place(rows.start as f32), lens.place(rows.end as f32));
        let bright = songs(lit);
        let foot = sweep.is_none().then(|| songs(row..row + 1));
        let playing = self.playing.and_then(|id| spot.table.row(id)).map(|row| songs(row..row + 1));
        let playing_ink = hsla(tokens.playing);

        // ---- its box, which opens from the pointer and from the strip
        let from = lens.centre.clamp(left, right);
        let way = |to: f32| from + (to - from) * (0.6 + 0.4 * open);
        let place = Rect {
            x: way(left),
            y: -LENS_OVER * open,
            w: way(right) - way(left),
            h: spot.grid.h + (LENS_HEIGHT - spot.grid.h) * open,
        };
        let beside = if sweep.is_some() { LEFT_OUT } else { BESIDE };
        let r = px(flat::corner(CORNER));
        // Where a round corner would cut the line short it ends before that. A record
        // as narrow as the corner has its song as close to it as it is still whole.
        let narrow = bright.1.min(right) - bright.0.max(left) < INSET.1 + FOOT_SONG;
        let insets = match () {
            _ if flat::on() => (0.0, 0.0),
            _ if narrow => (INSET.0, INSET.0),
            _ => INSET,
        };
        let paint = move |window: &mut Window, b: Bounds<Pixels>| {
            let b = window.pixel_snap_bounds(b);
            let x = |at: f32| (b.left() + px(at - place.x)).clamp(b.left(), b.right());
            // Whole pixels, so that nothing shows between two records.
            let scale = window.scale_factor();
            let snapped = |from: f32, to: f32| {
                let whole = |at: Pixels| px((f32::from(at) * scale).round() / scale);
                (whole(x(from)), whole(x(to)))
            };
            let part = |(from, to): (Pixels, Pixels), top: Pixels| Bounds {
                origin: point(from, top),
                size: size((to - from).max(px(0.0)), b.bottom() - top),
            };
            // Whatever reaches a corner of the box is round there.
            let corners = |at: &Bounds<Pixels>| {
                let round = |yes: bool| if yes { r } else { px(0.0) };
                let (left, right) = (round(at.left() < b.left() + r), round(at.right() > b.right() - r));
                let top = at.top() < b.top() + r;
                Corners {
                    top_left: if top { left } else { px(0.0) },
                    top_right: if top { right } else { px(0.0) },
                    bottom_left: left,
                    bottom_right: right,
                }
            };
            let mut quads: Vec<(Bounds<Pixels>, Hsla)> = Vec::new();
            for piece in &pieces {
                let clip = part(snapped(piece.from, piece.to), b.top());
                if clip.size.width <= px(0.0) {
                    continue;
                }
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    window.paint_quad(fill(b, piece.ground).corner_radii(r));
                });
                if let Some(face) = &piece.face {
                    let side = f32::from(b.size.height);
                    let from = cover_at((piece.from, piece.to), (left, right), side);
                    let clip = part(snapped(from.max(piece.from), (from + side).min(piece.to)), b.top());
                    let whole = Bounds {
                        origin: point(b.left() + px(from - place.x), b.top()),
                        size: size(px(side), px(side)),
                    };
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        paint_bitmap(window, b, whole, corners(&clip), face);
                    });
                }
                // The dark edge between two sleeves.
                if piece.from > place.x {
                    let edge = Bounds { size: size(px(1.0), clip.size.height), ..clip };
                    quads.push((edge, gpui::black().opacity(1.0 - EDGES.0)));
                }
            }
            for (from, to) in [(place.x, bright.0), (bright.1, place.x + place.w)] {
                quads.push((part(snapped(from, to), b.top()), gpui::black().opacity(beside)));
            }
            let ground = |(from, to): (f32, f32)| part(snapped(from, to), b.bottom() - px(FOOT));
            let line = |at: (f32, f32)| {
                let ground = ground(at);
                let origin = point(ground.left(), ground.top() + px((FOOT - FOOT_LINE) / 2.0));
                Bounds { origin, size: size(ground.size.width, px(FOOT_LINE)) }
            };
            let within = |inset: f32| (place.x + inset, place.x + place.w - inset);
            // A song is as wide as can be seen, and stays on its record.
            let song = |(from, to): (f32, f32), (least, most): (f32, f32), inset: f32| {
                let w = (to - from).max(FOOT_SONG).min(most - least);
                // Of a record as narrow as that the two ends differ by a rounding, and
                // `clamp` would not have it.
                let from = ((from + to - w) / 2.0).min(most - w).max(least);
                mark_in((from, from + w), within(inset), w)
            };
            if foot.is_some() {
                let at = mark_in(bright, within(insets.1), FOOT_SONG);
                quads.push((ground((bright.0.min(at.0), bright.1.max(at.1))), gpui::black().opacity(0.6)));
                quads.push((line(at), light(0.35)));
            }
            let seen = |at: &(f32, f32)| at.1 > place.x && at.0 < place.x + place.w;
            if let Some(at) = playing.filter(seen) {
                let at = song(at, (at.0 - FOOT_SONG, at.1 + FOOT_SONG), insets.0);
                quads.push((ground(at), gpui::black().opacity(0.6)));
                quads.push((line(at), playing_ink));
            }
            if let Some(foot) = foot {
                quads.push((line(song(foot, mark_in(bright, within(insets.1), FOOT_SONG), insets.1)), light(1.0)));
            }
            for (at, colour) in quads.into_iter().filter(|(at, _)| at.size.width > px(0.0)) {
                window.with_content_mask(Some(ContentMask { bounds: at }), |window| {
                    window.paint_quad(fill(b, colour).corner_radii(r));
                });
            }
        };
        let shadows = vec![shadow(gpui::black().opacity(0.55), 5.0, 9.0, 0.0, false)];
        let rect = |r: Rect| div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).opacity(open);
        let (a, b) = (lens.song(left) * spot.grid.w, lens.song(right).min(n as f32) * spot.grid.w);
        let mark = Rect { x: a.min(b - 4.0).max(0.0), y: LENS_HEIGHT - LENS_OVER + 3.0, w: (b - a).max(4.0), h: 2.0 };
        // A drag has darkened what it leaves out.
        let behind = if sweep.is_some() { 0.0 } else { BEHIND };
        let strip = Rect { x: 0.0, y: 0.0, w: n as f32 * spot.grid.w, h: spot.grid.h };
        vec![
            rect(strip).bg(gpui::black().opacity(behind)).into_any_element(),
            rect(mark).bg(white(0.62)).into_any_element(),
            rect(place).rounded(r).shadow(flat::apart(2.0, shadows)).child(layer(paint)).into_any_element(),
        ]
    }

    /// Has the covers of the records made ready that begin at `runs`, one batch at
    /// a time.
    fn make_faces(&mut self, spot: &Spot, runs: &[usize], cx: &mut Context<Self>) {
        let glass = &mut self.wall.glass;
        if glass.making {
            return;
        }
        let near: HashSet<CoverKey> = runs.iter().filter_map(|row| spot.table.album(*row).cover).collect();
        let missing: Vec<_> = near
            .iter()
            .filter_map(|key| {
                let (side, tile) = self.wall.tiles.get(key)?;
                let old = glass.faces.get(key).is_none_or(|had| had.side < *side);
                old.then(|| (*key, *side, tile.clone()))
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        if glass.faces.len() + missing.len() > KEPT {
            let gone = glass.faces.extract_if(|key, _| !near.contains(key));
            self.graveyard.extend(gone.map(|(_, face)| face.image));
        }
        glass.making = true;
        let task = cx.background_executor().spawn(async move {
            let ready = |(key, side, tile): (_, _, Arc<image::RgbaImage>)| {
                (key, Face { side, ground: solid(ground(&tile)), image: to_render((*tile).clone()) })
            };
            missing.into_iter().map(ready).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let made = task.await;
            let _ = this.update(cx, |this, cx| {
                this.wall.glass.making = false;
                if !this.experiment(super::Experiment::Songs) {
                    return;
                }
                for (key, face) in made {
                    this.first_paints += face.image.bytes();
                    let old = this.wall.glass.faces.insert(key, face);
                    this.graveyard.extend(old.map(|face| face.image));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The pointer moved over the covers, with nothing held.
    pub(super) fn point_over_wall(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let row = self.wall_here().and_then(|s| self.aim_lens(&s, x, cx).or_else(|| s.row(x, y, false)));
        self.point_at_wall(row.map(Pointed::Song), cx);
    }
}
