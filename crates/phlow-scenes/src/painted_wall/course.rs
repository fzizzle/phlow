//! What is painted or changed in each picture, so that the wall shows the song up to now and no
//! picture has too much to do. It knows sheets by number only.
//!
//! `live` is the wall on screen. `under` is what the playing song was begun on: the ground of
//! its record, or the ghost of the song before. Each change is painted out of sight on `next`,
//! which then takes over behind a knife or in a melt.

use std::ops::Range;
use std::sync::Arc;

use super::calm;
use super::prepare::Prepared;
use super::strokes::{Stroke, Wall};

/// Seconds of the song between two layers of paint. A little under 1/30, so that two pictures
/// at 60 a second are enough also when rounded.
const LAYER: f32 = 0.032;
/// Further behind than this, paint is caught up in a job instead of in one act.
const BEHIND: f32 = 0.5;
/// No stroke lasts longer.
const LONGEST: f32 = 6.0;
/// A job takes at least so many pictures.
const PICTURES: usize = 24;
/// A job lays only the newest strokes, which together have so many times the area of the wall.
/// What lies under them is not to be seen, and near the end of a long mix it is a lot.
const COATS: f32 = 40.0;
/// The ground is laid as if between these seconds, by which all of it is down.
const GROUND: [f32; 2] = [-200.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Set {
    Ground,
    Song,
}

pub(crate) enum Act {
    Make(usize),
    /// Bare, in the colour of the song's record.
    Clear {
        sheet: usize,
        of: Arc<Prepared>,
    },
    Free(usize),
    /// `from` and `to` are seconds of the song.
    Lay {
        sheet: usize,
        of: Arc<Prepared>,
        set: Set,
        strokes: Range<usize>,
        from: f32,
        to: f32,
    },
    /// A copy, or with `scrape` what a wide knife leaves of it, for the song that comes.
    Carry {
        from: usize,
        to: usize,
        scrape: Option<Arc<Prepared>>,
    },
    /// What is on screen, into one sheet. `go`, `blade` and `clocks` are those of the last `View`.
    Bake {
        from: [usize; 2],
        to: usize,
        go: f32,
        blade: bool,
        clocks: [f32; 2],
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub live: usize,
    /// The sheet that takes over, how far it has, and whether behind a knife.
    pub next: Option<(usize, f32, bool)>,
    /// The seconds at which the paint of `live` and of `next` is lit, so that a change does not
    /// make old paint shine as if it were wet.
    pub clocks: [f32; 2],
    pub calm: f32,
}

pub(crate) struct Moment<'a> {
    pub song: &'a Arc<Prepared>,
    pub at: f64,
    pub dt: f32,
    pub playing: bool,
    pub still: bool,
}

/// Strokes that are laid whole from `from` to `to`, over several pictures.
struct Job {
    left: Range<usize>,
    from: f32,
    to: f32,
    /// Strokes a picture.
    each: usize,
}

/// A song on a sheet, and how far it is painted.
struct Paint {
    song: Arc<Prepared>,
    laid: f32,
    job: Option<Job>,
}

struct Live {
    sheet: usize,
    /// Whose ground or ghosts it shows.
    record: Arc<str>,
    paint: Paint,
}

/// What still has to happen to a change, in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// `live` into `under`.
    Scrape,
    /// `under`, for a new ground.
    Clear,
    /// So many strokes of the ground are down on `under`.
    Ground(usize),
    /// `under` to `next`, or `live` where paint is only added.
    Copy,
    Paint,
    /// It takes over: 0 to 1.
    Cross(f32),
}

#[derive(Clone, Copy)]
struct Kind {
    blade: bool,
    seconds: f32,
}

const MELT: Kind = Kind {
    blade: false,
    seconds: 0.9,
};

struct Next {
    sheet: Option<usize>,
    paint: Paint,
    stage: Stage,
    kind: Kind,
    /// More paint on the same wall, for a listener who wants no motion.
    adds: bool,
}

impl Next {
    /// Nothing of it is on screen yet.
    fn waits(&self) -> bool {
        !matches!(self.stage, Stage::Cross(go) if go > 0.0)
    }
}

/// A change that was on screen when another came. It stands until it is baked.
struct Over {
    sheet: usize,
    record: Arc<str>,
    go: f32,
    blade: bool,
}

pub(crate) struct Course {
    /// Strokes in one picture, in shares of the wall, and what it is for sheets made from now on.
    limit: f32,
    coming: f32,
    shared: bool,
    /// All sheets there are.
    sheets: Vec<usize>,
    live: Option<Live>,
    /// Kept while a song plays only if it holds the ghost of the song before, which nothing can
    /// paint again. A ground is laid anew when it is needed.
    under: Option<usize>,
    /// `under` was scraped off another song.
    ghosts: bool,
    next: Option<Next>,
    over: Option<Over>,
    /// Made for `over` to be baked into, where `under` is still needed.
    fresh: Option<usize>,
    /// The first clock of a change under way.
    clock: Option<f32>,
    /// The clocks of the last `View`.
    clocks: [f32; 2],
    reshaped: bool,
    /// `under` and `next` have the old shape.
    renew: bool,
    smaller: bool,
    /// Smaller sheets for `live` and, if there is one, `under`; each is `None` once it is in use.
    shrink: Option<(Option<usize>, Option<usize>)>,
    due: bool,
}

/// The strokes that something of is still to be laid between two seconds.
fn span(strokes: &[Stroke], from: f32, to: f32) -> Range<usize> {
    let mut first = strokes.partition_point(|s| s.start <= from - LONGEST);
    let end = strokes.partition_point(|s| s.start < to).max(first);
    while first < end && strokes[first].share(from) >= 1.0 {
        first += 1;
    }
    first..end
}

/// The first of the strokes that a job has to lay. One that is not whole at `at` is among them.
fn newest(strokes: &[Stroke], left: Range<usize>, wall: &Wall, at: f32) -> usize {
    let mut area = 0.0;
    let mut first = left.end;
    while first > left.start && (area < COATS || strokes[first - 1].start > at - LONGEST) {
        first -= 1;
        area += strokes[first].area(wall);
    }
    first
}

impl Paint {
    fn new(song: Arc<Prepared>) -> Self {
        Self {
            song,
            laid: 0.0,
            job: None,
        }
    }

    /// The last second of which something may be down.
    fn reach(&self) -> f32 {
        self.job.as_ref().map_or(self.laid, |job| job.to)
    }

    fn due(&self, at: f32, playing: bool) -> bool {
        self.job.is_some() || at - self.laid >= if playing { LAYER } else { f32::MIN_POSITIVE }
    }

    /// Lays what is due and allowed in one picture. True when nothing is left.
    fn lay(
        &mut self,
        sheet: usize,
        at: f32,
        playing: bool,
        limit: f32,
        acts: &mut Vec<Act>,
    ) -> bool {
        if !self.due(at, playing) {
            return true;
        }
        let strokes = &self.song.plan.strokes;
        let mut act = |strokes, from, to| {
            acts.push(Act::Lay {
                sheet,
                of: self.song.clone(),
                set: Set::Song,
                strokes,
                from,
                to,
            });
        };
        let mut job = match self.job.take() {
            Some(job) => job,
            None => {
                let (from, mut left) = (self.laid, span(strokes, self.laid, at));
                if left.is_empty() || at - from <= BEHIND {
                    if !left.is_empty() {
                        act(left, from, at);
                    }
                    self.laid = at;
                    return true;
                }
                left.start = newest(strokes, left.clone(), &self.song.wall, at);
                let each = left.len().div_ceil(PICTURES);
                Job {
                    left,
                    from,
                    to: at,
                    each,
                }
            }
        };
        let now = batch(strokes, job.left.clone(), &self.song, limit, job.each);
        job.left.start = now.end;
        act(now, job.from, job.to);
        if job.left.is_empty() {
            self.laid = job.to;
        } else {
            self.job = Some(job);
        }
        !self.due(at, playing)
    }
}

/// The first strokes of `left` that fit into one picture, and at least one.
fn batch(
    strokes: &[Stroke],
    left: Range<usize>,
    song: &Prepared,
    limit: f32,
    most: usize,
) -> Range<usize> {
    let mut area = 0.0;
    let mut end = left.start;
    while end < left.end && end - left.start < most {
        area += strokes[end].area(&song.wall);
        if end > left.start && area > limit {
            break;
        }
        end += 1;
    }
    left.start..end
}

/// How much paint one picture may lay, in shares of the wall.
fn limit(shared: bool, share: f32) -> f32 {
    if shared {
        (0.3 / share.max(0.01)).min(1.0)
    } else {
        1.0
    }
}

impl Course {
    /// `shared`: the chip shares the computer's memory, and is likely slower. `share` as for
    /// `pixels`.
    pub fn new(shared: bool, share: f32) -> Self {
        let limit = limit(shared, share);
        Self {
            limit,
            coming: limit,
            shared,
            sheets: Vec::with_capacity(4),
            live: None,
            under: None,
            ghosts: false,
            next: None,
            over: None,
            fresh: None,
            clock: None,
            clocks: [0.0; 2],
            reshaped: false,
            renew: true,
            smaller: false,
            shrink: None,
            due: true,
        }
    }

    /// New sheets have this share of the pixels they could have. Then there may be more paint in a
    /// picture, once they are there.
    pub fn pixels(&mut self, share: f32) {
        self.coming = limit(self.shared, share);
    }

    /// Another wall: it is painted out of sight, then melts in. The next `step` gets the song
    /// prepared for it.
    pub fn reshape(&mut self) {
        self.reshaped = true;
    }

    /// The same wall with fewer pixels: it is carried over.
    pub fn shrink(&mut self) {
        self.smaller = true;
    }

    /// Paint is due or a change is under way.
    pub fn moves(&self) -> bool {
        self.due
            || self.live.is_none()
            || self.next.is_some()
            || self.reshaped
            || self.smaller
            || self.shrink.is_some()
            || self.sheets.len() > self.kept()
    }

    /// Sheets there are when nothing changes.
    fn kept(&self) -> usize {
        1 + usize::from(self.under.is_some())
    }

    /// The sheet on screen when nothing changes.
    #[cfg(test)]
    pub fn shown(&self) -> Option<usize> {
        self.live.as_ref().map(|live| live.sheet)
    }

    /// Something of a change is on screen.
    #[cfg(test)]
    pub fn changes(&self) -> bool {
        self.next.as_ref().is_some_and(|next| !next.waits())
    }

    pub fn step(&mut self, moment: &Moment, acts: &mut Vec<Act>) -> View {
        let at = moment.at as f32;
        self.finish();
        self.notice(moment, at);
        self.sweep(acts);
        self.work(moment, at, acts);
        self.due = self.next.is_none()
            && self.live.as_ref().is_some_and(|live| match moment.still {
                true => adds(&live.paint, at, moment.playing),
                false => live.paint.due(at, moment.playing),
            });
        self.view(at)
    }

    /// `next` has taken over in the picture before.
    fn finish(&mut self) {
        if let Some(next) = self.next.take_if(|next| next.stage == Stage::Cross(1.0)) {
            self.settle(next);
        }
    }

    fn settle(&mut self, next: Next) {
        let sheet = next.sheet.expect("a change that was painted has its sheet");
        self.live = Some(Live {
            sheet,
            record: next.paint.song.record.clone(),
            paint: next.paint,
        });
        self.clock = None;
        if !self.ghosts {
            self.under = None;
        }
    }

    /// Finds out whether the song, its paint or the place in it is another than painted so far.
    fn notice(&mut self, moment: &Moment, at: f32) {
        let song = moment.song;
        let head = self
            .next
            .as_ref()
            .map(|n| &n.paint)
            .or(self.live.as_ref().map(|l| &l.paint));
        let Some(head) = head.map(|paint| paint.song.clone()) else {
            self.reshaped = false;
            return self.begin(song, Stage::Clear, MELT);
        };
        let same_song = head.key == song.key;
        // A song that still waits behind the one before keeps its own knife.
        let kept = self
            .next
            .as_ref()
            .filter(|n| n.waits() && !n.adds)
            .map_or(MELT, |n| n.kind);
        if std::mem::take(&mut self.reshaped) || same_song && head.wall != song.wall {
            self.renew = true;
            self.shrink = None;
            self.smaller = false;
            return self.begin(song, Stage::Clear, kept);
        }
        if !same_song {
            let same = self
                .live
                .as_ref()
                .is_some_and(|live| self.shows(live) == &song.record);
            let kind = match (moment.still, same) {
                (true, _) => Kind {
                    blade: false,
                    seconds: 1.6,
                },
                (_, true) => Kind {
                    blade: true,
                    seconds: 3.6,
                },
                (_, false) => Kind {
                    blade: true,
                    seconds: 2.6,
                },
            };
            return self.begin(song, if same { Stage::Scrape } else { Stage::Clear }, kind);
        }
        if !Arc::ptr_eq(&head, song) {
            if !Arc::ptr_eq(&head.cover, &song.cover) {
                return self.begin(song, Stage::Clear, kept);
            }
            let paint = self.head();
            paint.song = song.clone();
            if head.plan.strokes.is_empty() {
                (paint.laid, paint.job) = (0.0, None);
            } else if head.plan.strokes != song.plan.strokes {
                return self.again(song);
            }
        }
        let paint = self.head();
        if at < paint.reach() {
            // Where nothing was laid since, there is nothing to take back.
            if paint.job.is_none() && span(&song.plan.strokes, at, paint.laid).is_empty() {
                paint.laid = at;
            } else {
                self.again(song);
            }
        }
    }

    /// The paint of the song that plays.
    fn head(&mut self) -> &mut Paint {
        match (&mut self.next, &mut self.live) {
            (Some(next), _) => &mut next.paint,
            (None, Some(live)) => &mut live.paint,
            (None, None) => unreachable!("asked for only after the beginning"),
        }
    }

    /// The record on screen, which is what a scrape would take down.
    fn shows<'a>(&'a self, live: &'a Live) -> &'a Arc<str> {
        match (&self.over, &self.next) {
            (Some(over), _) => &over.record,
            (None, Some(next)) if !next.waits() => &next.paint.song.record,
            _ => &live.record,
        }
    }

    /// The same song from its start on `under`: something is down that is not to be there.
    fn again(&mut self, song: &Arc<Prepared>) {
        let from = if self.under.is_some() {
            Stage::Copy
        } else {
            Stage::Clear
        };
        match &mut self.next {
            Some(next) if next.waits() => {
                next.paint = Paint::new(song.clone());
                if matches!(next.stage, Stage::Copy | Stage::Paint | Stage::Cross(_)) {
                    next.stage = from;
                }
                if std::mem::take(&mut next.adds) {
                    next.kind = MELT;
                }
            }
            _ => self.begin(song, from, MELT),
        }
    }

    /// Begins a change, in place of one that waits, or behind what is on screen of another.
    fn begin(&mut self, song: &Arc<Prepared>, stage: Stage, kind: Kind) {
        if self.live.is_some() && self.clock.is_none() {
            // The second clock is that of the wall before this step.
            self.clock = Some(self.clocks[1]);
        }
        let mut sheet = None;
        if let Some(next) = self.next.take() {
            match (next.stage, next.sheet) {
                (Stage::Cross(go), Some(sheet)) if go > 0.0 => {
                    let record = next.paint.song.record.clone();
                    self.over = Some(Over {
                        sheet,
                        record,
                        go,
                        blade: next.kind.blade,
                    });
                }
                _ => sheet = next.sheet,
            }
        }
        // Without a wall on screen there is nothing to scrape.
        let stage = if self.live.is_none() {
            Stage::Clear
        } else {
            stage
        };
        self.next = Some(Next {
            sheet,
            paint: Paint::new(song.clone()),
            stage,
            kind,
            adds: false,
        });
    }

    /// Gives back every sheet that nothing needs any more.
    fn sweep(&mut self, acts: &mut Vec<Act>) {
        let used = [
            self.live.as_ref().map(|live| live.sheet),
            self.under,
            self.next.as_ref().and_then(|next| next.sheet),
            self.over.as_ref().map(|over| over.sheet),
            self.fresh,
            self.shrink.and_then(|(live, _)| live),
            self.shrink.and_then(|(_, under)| under),
        ];
        self.sheets.retain(|&sheet| {
            let keep = used.contains(&Some(sheet));
            if !keep {
                acts.push(Act::Free(sheet));
            }
            keep
        });
    }

    fn make(&mut self, acts: &mut Vec<Act>) -> usize {
        let sheet = (0..)
            .find(|n| !self.sheets.contains(n))
            .expect("few sheets are in use");
        self.sheets.push(sheet);
        acts.push(Act::Make(sheet));
        sheet
    }

    /// One picture's share: sheets to make, or one pass over a whole sheet, or strokes of one set.
    fn work(&mut self, moment: &Moment, at: f32, acts: &mut Vec<Act>) {
        if self.shrinks(acts) || self.bakes(acts) {
            return;
        }
        let Some(mut next) = self.next.take() else {
            return self.play(moment, at, acts);
        };
        if self.renew {
            // The old ones go first, and the new ones come one by one: the card gives memory back
            // only when the pictures that used it are done.
            let old = self.under.take().is_some() | next.sheet.take().is_some();
            self.next = Some(next);
            self.sweep(acts);
            if !old || self.live.is_none() {
                self.under = Some(self.make(acts));
                (self.renew, self.limit) = (false, self.coming);
            }
            return;
        }
        let under = match self.under {
            Some(under) => under,
            // Paint that is only added goes on `live`.
            None if next.adds => usize::MAX,
            None => {
                self.under = Some(self.make(acts));
                self.next = Some(next);
                return;
            }
        };
        let Some(sheet) = next.sheet else {
            next.sheet = Some(self.make(acts));
            self.next = Some(next);
            return;
        };
        let song = next.paint.song.clone();
        match next.stage {
            Stage::Scrape => {
                let live = self
                    .live
                    .as_ref()
                    .expect("a scrape needs a wall on screen")
                    .sheet;
                acts.push(Act::Carry {
                    from: live,
                    to: under,
                    scrape: Some(song),
                });
                self.ghosts = true;
                next.stage = Stage::Copy;
            }
            Stage::Clear => {
                acts.push(Act::Clear {
                    sheet: under,
                    of: song,
                });
                self.ghosts = false;
                next.stage = Stage::Ground(0);
            }
            Stage::Ground(done) if done < song.ground.len() => {
                let all = song.ground.len();
                let strokes = batch(&song.ground, done..all, &song, self.limit, all);
                next.stage = if strokes.end < all {
                    Stage::Ground(strokes.end)
                } else {
                    Stage::Copy
                };
                let [from, to] = GROUND;
                acts.push(Act::Lay {
                    sheet: under,
                    of: song,
                    set: Set::Ground,
                    strokes,
                    from,
                    to,
                });
            }
            Stage::Ground(_) | Stage::Copy => {
                let from = self
                    .live
                    .as_ref()
                    .filter(|_| next.adds)
                    .map_or(under, |live| live.sheet);
                acts.push(Act::Carry {
                    from,
                    to: sheet,
                    scrape: None,
                });
                next.stage = Stage::Paint;
            }
            Stage::Paint => {
                if next.paint.lay(sheet, at, moment.playing, self.limit, acts) {
                    if self.live.is_none() {
                        return self.settle(next);
                    }
                    next.stage = Stage::Cross(0.0);
                }
            }
            Stage::Cross(go) => {
                let go = go + moment.dt / next.kind.seconds;
                next.stage = Stage::Cross(if go > 0.9999 { 1.0 } else { go });
                // Without motion the paint stands while it melts in. So does paint that would
                // jump onto it, and comes in by itself afterwards.
                if !moment.still && !far_behind(&next.paint, at) {
                    next.paint.lay(sheet, at, moment.playing, self.limit, acts);
                }
            }
        }
        self.next = Some(next);
    }

    /// The song paints on the wall that is on screen.
    ///
    /// Paint that is missing by more than a moment comes in softly: the wall is painted out of
    /// sight and melts in.
    fn play(&mut self, moment: &Moment, at: f32, acts: &mut Vec<Act>) {
        let Some(live) = &mut self.live else { return };
        let behind = if moment.still {
            live.paint.job.is_none() && adds(&live.paint, at, moment.playing)
        } else {
            live.paint.job.is_none() && far_behind(&live.paint, at)
        };
        if behind {
            let paint = Paint {
                song: live.paint.song.clone(),
                laid: live.paint.laid,
                job: None,
            };
            let kind = Kind {
                blade: false,
                seconds: if moment.still { 2.2 } else { calm::CATCH },
            };
            self.clock = Some(self.clocks[1]);
            self.next = Some(Next {
                sheet: None,
                paint,
                stage: Stage::Copy,
                kind,
                adds: true,
            });
            self.work(moment, at, acts);
        } else if !moment.still || live.paint.job.is_some() {
            live.paint
                .lay(live.sheet, at, moment.playing, self.limit, acts);
        }
    }

    /// Bakes a change on screen, into `under` if the change that waits lays that anew, else into a
    /// sheet that is first made for it.
    fn bakes(&mut self, acts: &mut Vec<Act>) -> bool {
        let Some(over) = &self.over else { return false };
        let lays_under = |next: &Next| matches!(next.stage, Stage::Scrape | Stage::Clear);
        let spare = self
            .under
            .filter(|_| !self.renew && self.next.as_ref().is_some_and(lays_under));
        let Some(to) = self.fresh.or(spare) else {
            self.fresh = Some(self.make(acts));
            return true;
        };
        let live = self
            .live
            .as_mut()
            .expect("a change on screen has a wall before it");
        let from = [live.sheet, over.sheet];
        acts.push(Act::Bake {
            from,
            to,
            go: over.go,
            blade: over.blade,
            clocks: self.clocks,
        });
        // Baked into `under`: the wall that was on screen is free to be it.
        if self.under == Some(to) {
            self.under = Some(live.sheet);
        }
        (live.sheet, live.record) = (to, over.record.clone());
        self.clock = Some(self.clocks[1]);
        if let Some(next) = &mut self.next {
            next.sheet = Some(over.sheet);
        }
        (self.over, self.fresh) = (None, None);
        true
    }

    /// Carries both sheets over to smaller ones, one a picture. A change that comes waits for it.
    fn shrinks(&mut self, acts: &mut Vec<Act>) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        match self.shrink {
            // Not in a picture that gives a sheet back: the card still holds that one.
            None if self.smaller && self.next.is_none() && acts.is_empty() => {
                self.smaller = false;
                let live = self.make(acts);
                let under = self.under.is_some().then(|| self.make(acts));
                self.shrink = Some((Some(live), under));
            }
            None => return false,
            Some((Some(to), rest)) => {
                acts.push(Act::Carry {
                    from: live.sheet,
                    to,
                    scrape: None,
                });
                live.sheet = to;
                self.shrink = rest.map(|under| (None, Some(under)));
                if rest.is_none() {
                    self.limit = self.coming;
                }
            }
            Some((None, rest)) => {
                if let (Some(to), Some(from)) = (rest, self.under) {
                    self.under = Some(to);
                    acts.push(Act::Carry {
                        from,
                        to,
                        scrape: None,
                    });
                }
                self.shrink = None;
                self.limit = self.coming;
            }
        }
        true
    }

    fn view(&mut self, at: f32) -> View {
        let mut clocks = [self.clock.unwrap_or(at), at];
        let next = match (&self.over, &self.next) {
            (Some(over), _) => {
                // It stands as it was until it is baked, also in its light.
                clocks = self.clocks;
                Some((over.sheet, over.go, over.blade))
            }
            (
                None,
                Some(Next {
                    sheet: Some(sheet),
                    stage: Stage::Cross(go),
                    kind,
                    ..
                }),
            ) if *go > 0.0 => Some((*sheet, *go, kind.blade)),
            _ => None,
        };
        self.clocks = clocks;
        let paint = self
            .next
            .as_ref()
            .map(|n| &n.paint)
            .or(self.live.as_ref().map(|l| &l.paint));
        View {
            // At the beginning, before there is a wall to show, any sheet.
            live: self.live.as_ref().map_or(self.sheets[0], |live| live.sheet),
            next,
            clocks,
            calm: paint.map_or(1.0, |paint| paint.song.plan.calm),
        }
    }
}

/// More paint is missing than one picture brings without being seen.
fn far_behind(paint: &Paint, at: f32) -> bool {
    at - paint.laid > BEHIND && !span(&paint.song.plan.strokes, paint.laid, at).is_empty()
}

/// Without motion, paint is added a few strokes at a time.
fn adds(paint: &Paint, at: f32, playing: bool) -> bool {
    let behind = at - paint.laid;
    paint.job.is_some()
        || (behind > LONGEST || !playing && behind > 0.0)
            && !span(&paint.song.plan.strokes, paint.laid, at).is_empty()
}

#[cfg(test)]
mod tests;
