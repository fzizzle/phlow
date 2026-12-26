//! Covers on demand: the one place that asks the library for art, and the
//! cache of what arrived.
//!
//! The library keeps one queue and drops what a newer batch replaces without
//! an answer, so everything the window needs is merged into one [`Plan`]:
//! the stack, the room light's cover and any thumbnails. [`CoverStream`] turns
//! a plan into the next batch, keeps the baked sprites within a CPU limit, and
//! lets them into GPUI's texture atlas a few megabytes a frame.
//!
//! GPUI-free: sprites are any [`Sprite`], and whatever must leave the atlas is
//! handed back for the root to drop.

use std::collections::{HashMap, HashSet};

use phlow_library::{CoverKey, CoverRequest, VariantSize};

use super::budget::{
    DEFAULT_CPU_BUDGET, DEFAULT_FRAME_UPLOAD_BUDGET, DEFAULT_TEXTURE_BUDGET, SpriteId, SpriteKind, UploadBudget,
};

/// Records each way that get the largest face.
const SHARP_REACH: usize = 3;
/// Records each way that are always fetched.
const NEAR_REACH: usize = 5;
/// Records fetched ahead in the direction of travel.
const PREFETCH: usize = 32;
/// A face this much larger than 512 pixels still looks the same from a 512.
const STRETCH: f32 = 1.1;
/// Atlas bytes kept for sprites not painted this frame. GPUI drops idle
/// textures itself above 64 MiB without saying which, so ours leave earlier.
pub const DEFAULT_IDLE_TEXTURES: usize = 8 * 1024 * 1024;

/// Bytes of a cover's side face and reflection, padded as they are painted.
pub const SIDE_BYTES: usize = (226 * 226 + 130 * 26) * 4;

/// How many bytes of covers may be held where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Sprites and pending buffers in memory.
    pub cpu: usize,
    /// Sprites in the atlas that the last frame did not paint.
    pub idle: usize,
    /// All sprites in the atlas.
    pub textures: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { cpu: DEFAULT_CPU_BUDGET, idle: DEFAULT_IDLE_TEXTURES, textures: DEFAULT_TEXTURE_BUDGET }
    }
}

/// An image the stream can hold and count.
pub trait Sprite: Clone {
    /// Bytes of its pixels, in memory and in the atlas.
    fn bytes(&self) -> usize;
}

/// Where the stack is, for planning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The slot nearest the front.
    pub front: usize,
    pub count: usize,
    /// Mounted records each way.
    pub span: usize,
    /// Direction of travel, `1` or `-1`.
    pub travel: i32,
    /// Side of the front face in device pixels.
    pub face_px: f32,
    /// Revision of the record order: slots of another one mean nothing.
    pub rev: u64,
    /// Another view is on show, and the stack only has to be there when it is
    /// back.
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Need {
    request: CoverRequest,
    /// In use now: never evicted, and fetched whatever the memory.
    pinned: bool,
    slot: Option<usize>,
}

/// Every cover the window wants, most urgent first, each once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    needs: Vec<Need>,
    front: usize,
    rev: u64,
}

impl Plan {
    /// Merges the demand of the stack (`cover_at` gives each slot's art), the
    /// cover the `room` waits for, and the `thumbs` in view.
    pub fn new(
        r: &Reach,
        cover_at: impl Fn(usize) -> Option<CoverKey>,
        room: Option<CoverKey>,
        thumbs: &[CoverKey],
    ) -> Self {
        use VariantSize::{S128, S256, S512};
        let ahead = if r.travel < 0 { -1 } else { 1 };
        let need = |key, size, pinned, slot| Need { request: CoverRequest { key, size }, pinned, slot };
        let face = |off: isize, size, pinned| {
            let slot = r.front.checked_add_signed(off).filter(|s| *s < r.count)?;
            Some(need(cover_at(slot)?, size, pinned, Some(slot)))
        };
        // The records `from..=to` away, nearest first and ahead before behind.
        let around = |from: usize, to: usize| {
            (from..=to).flat_map(move |d| [d as isize * ahead, -(d as isize) * ahead])
        };

        let mut needs: Vec<Need> = Vec::with_capacity(64);
        needs.extend(face(0, S256, true));
        needs.extend(room.map(|key| need(key, S256, true, None)));
        needs.extend(around(1, r.span).filter_map(|off| face(off, S256, true)));
        if r.face_px > S256.px() as f32 {
            needs.extend(face(0, S512, true));
            needs.extend(around(1, SHARP_REACH).filter_map(|off| face(off, S512, true)));
        }
        let before_prefetch = needs.len();
        needs.extend(around(r.span + 1, NEAR_REACH).filter_map(|off| face(off, S256, false)));
        needs.extend((1..=PREFETCH as isize).filter_map(|d| face(d * ahead, S256, false)));
        let mut rows = Vec::with_capacity(thumbs.len());
        for key in thumbs.iter().copied() {
            // A larger face of the same cover serves the thumbnail too, unless it
            // comes late.
            match needs.iter_mut().find(|n| n.request.key == key && !r.hidden) {
                Some(n) => n.pinned = true,
                None => rows.push(need(key, S128, true, None)),
            }
        }
        let at = if r.hidden { 0 } else { before_prefetch };
        needs.splice(at..at, rows);
        let mut seen = HashSet::new();
        needs.retain(|n| seen.insert(n.request));
        Plan { needs, front: r.front, rev: r.rev }
    }

    /// Puts the cover `now` before everything else: it fills a face of `face_px`
    /// device pixels, larger than any in the stack. The cover that will be there
    /// `next` follows.
    pub fn feature(mut self, now: Option<CoverKey>, next: Option<CoverKey>, face_px: f32) -> Self {
        use VariantSize::{S256, S512, S1024};
        // The smaller ones first: they are there at once.
        let sizes = match face_px {
            px if px > S512.px() as f32 * STRETCH => &[S256, S512, S1024][..],
            px if px > S256.px() as f32 => &[S256, S512],
            _ => &[S256],
        };
        let next = next.filter(|key| Some(*key) != now);
        let (mut first, mut late) = (Vec::new(), None);
        for key in now.into_iter().chain(next) {
            let slot = self.needs.iter().find(|n| n.request.key == key).and_then(|n| n.slot);
            self.needs.retain(|n| n.request.key != key);
            for &size in sizes {
                let need = Need { request: CoverRequest { key, size }, pinned: true, slot };
                // The largest may have to be made from its original. That takes
                // a while, and nothing that shows waits for the next record's.
                if size == S1024 && Some(key) == next { late = Some(need) } else { first.push(need) }
            }
        }
        let shown = self.needs.iter().rposition(|n| n.pinned).map_or(0, |i| i + 1);
        self.needs.splice(shown..shown, late);
        self.needs.splice(0..0, first);
        self
    }

    /// Leaves out the largest square of the covers that are shown in their own shape: it would be
    /// made from the same original.
    pub fn without_large(mut self, whole: impl Fn(CoverKey) -> bool) -> Self {
        self.needs.retain(|n| n.request.size != VariantSize::S1024 || !whole(n.request.key));
        self
    }

    /// Puts the covers `open` before everything else, which stand side by side at
    /// `face_px` device pixels, and then those that may open next, `soon`.
    pub fn spread(mut self, open: &[CoverKey], soon: &[CoverKey], face_px: f32) -> Self {
        use VariantSize::{S256, S512};
        let slot = |key: CoverKey| self.needs.iter().find(|n| n.request.key == key).and_then(|n| n.slot);
        let need = |key, size, pinned| Need { request: CoverRequest { key, size }, pinned, slot: slot(key) };
        // All of them small first: they are there at once.
        let mut first: Vec<Need> = open.iter().map(|&key| need(key, S256, true)).collect();
        if face_px > S256.px() as f32 * STRETCH {
            first.extend(open.iter().map(|&key| need(key, S512, true)));
        }
        first.extend(soon.iter().map(|&key| need(key, S256, false)));
        first.append(&mut self.needs);
        let mut at: HashMap<CoverRequest, usize> = HashMap::new();
        for n in first {
            match at.get(&n.request) {
                // Whoever needs it now keeps it.
                Some(&i) => {
                    let had: &mut Need = &mut self.needs[i];
                    had.pinned |= n.pinned;
                }
                None => {
                    at.insert(n.request, self.needs.len());
                    self.needs.push(n);
                }
            }
        }
        self
    }

    /// The covers to have, most urgent first.
    pub fn requests(&self) -> Vec<CoverRequest> {
        self.needs.iter().map(|n| n.request).collect()
    }

    fn wants(&self, key: CoverKey, size: VariantSize) -> bool {
        self.needs.iter().any(|n| n.request == CoverRequest { key, size })
    }

    fn has(&self, key: CoverKey) -> bool {
        self.needs.iter().any(|n| n.request.key == key)
    }

    fn pinned(&self, key: CoverKey) -> bool {
        self.needs.iter().any(|n| n.pinned && n.request.key == key)
    }
}

/// A cover to bake on a worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub key: CoverKey,
    pub size: VariantSize,
    /// Also bake the side face and the reflection.
    pub derive: bool,
}

/// What a worker made of one cover.
pub struct Baked<I> {
    pub face: I,
    pub dim: Option<I>,
    pub mirror: Option<I>,
}

/// The sprites of one cover that may be painted this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Painted<I> {
    pub face: Option<I>,
    pub dim: Option<I>,
    pub mirror: Option<I>,
}

#[derive(Clone, Debug)]
struct Face<I> {
    size: VariantSize,
    image: I,
}

#[derive(Clone, Debug)]
struct Entry<I> {
    /// The face on screen.
    face: Option<Face<I>>,
    /// A better one, waiting for its upload.
    better: Option<Face<I>>,
    dim: Option<I>,
    mirror: Option<I>,
    /// The bake that makes `dim` and `mirror` has been kept.
    derived: bool,
    slot: Option<usize>,
}

impl<I> Default for Entry<I> {
    fn default() -> Self {
        Self { face: None, better: None, dim: None, mirror: None, derived: false, slot: None }
    }
}

impl<I: Sprite> Entry<I> {
    fn best(&self) -> Option<&Face<I>> {
        self.better.as_ref().or(self.face.as_ref())
    }

    /// Every sprite with its identity in the atlas.
    fn sprites(&self, key: CoverKey) -> impl Iterator<Item = (SpriteId, &I)> {
        let id = move |size, kind| SpriteId { key, size, kind };
        let faces = [&self.face, &self.better];
        faces
            .into_iter()
            .flatten()
            .map(move |f| (id(f.size, SpriteKind::Color), &f.image))
            .chain(self.dim.iter().map(move |i| (id(VariantSize::S256, SpriteKind::Dim), i)))
            .chain(self.mirror.iter().map(move |i| (id(VariantSize::S256, SpriteKind::Reflection), i)))
    }

    fn bytes(&self) -> usize {
        self.sprites(CoverKey(0)).map(|(_, i)| i.bytes()).sum()
    }
}

/// The covers held, on their way and on screen.
pub struct CoverStream<I> {
    plan: Plan,
    /// The newest batch, less what has been answered.
    sent: Vec<CoverRequest>,
    /// Covers being baked, with the bytes of what comes out.
    baking: HashMap<(CoverKey, VariantSize), (Job, usize)>,
    failed: HashSet<CoverRequest>,
    held: HashMap<CoverKey, Entry<I>>,
    budget: UploadBudget,
    painted: HashSet<SpriteId>,
    deferred: bool,
    /// Images to drop from the atlas.
    retired: Vec<I>,
    limits: Limits,
}

impl<I: Sprite> Default for CoverStream<I> {
    fn default() -> Self {
        Self::with_limits(Limits::default())
    }
}

impl<I: Sprite> CoverStream<I> {
    pub fn with_limits(limits: Limits) -> Self {
        Self {
            plan: Plan::default(),
            sent: Vec::new(),
            baking: HashMap::new(),
            failed: HashSet::new(),
            held: HashMap::new(),
            budget: UploadBudget::new(DEFAULT_FRAME_UPLOAD_BUDGET),
            painted: HashSet::new(),
            deferred: false,
            retired: Vec::new(),
            limits,
        }
    }

    // ------------------------------------------------------------ demand

    /// Replaces the demand. Returns the batch to send when it changes what the
    /// library should work on; an empty one cancels what is queued.
    #[must_use]
    pub fn demand(&mut self, plan: Plan) -> Option<Vec<CoverRequest>> {
        if plan != self.plan {
            if plan.rev != self.plan.rev {
                self.held.values_mut().for_each(|e| e.slot = None);
            }
            for n in &plan.needs {
                if let Some(e) = self.held.get_mut(&n.request.key)
                    && n.slot.is_some()
                {
                    e.slot = n.slot;
                }
            }
            self.plan = plan;
        }
        // Bytes that stay whatever happens: everything else can make room.
        let mut spent: usize = self
            .held
            .iter()
            .filter(|(k, _)| self.plan.has(**k))
            .map(|(_, e)| e.bytes())
            .sum::<usize>()
            + self.baking.values().map(|(_, b)| b).sum::<usize>();
        let mut batch: Vec<CoverRequest> = Vec::new();
        for n in &self.plan.needs {
            let CoverRequest { key, size } = n.request;
            // A small face without its side sprites is not finished: the bake that
            // was making them may have been dropped.
            let held = self.has(key, size) && (size != VariantSize::S256 || self.has_sides(key));
            let baking = self.baking.keys().any(|(k, s)| *k == key && s.px() >= size.px());
            if held || baking || self.failed.contains(&n.request) {
                continue;
            }
            spent += (size.px() * size.px() * 4) as usize;
            if size.px() >= VariantSize::S256.px() && !self.has_sides(key) && !batch.iter().any(|r| r.key == key) {
                spent += SIDE_BYTES;
            }
            if n.pinned || spent <= self.limits.cpu {
                batch.push(n.request);
            }
        }
        if batch == self.sent {
            return None;
        }
        self.sent = batch.clone();
        Some(batch)
    }

    /// A cover arrived as `bytes` of pixels. Returns the work to do on it, or
    /// `None` when nobody wants it any more.
    #[must_use]
    pub fn arrived(&mut self, key: CoverKey, size: VariantSize, bytes: usize) -> Option<Job> {
        self.answered(key, size);
        let derive = size.px() >= VariantSize::S256.px() && !self.has_sides(key);
        let useful = derive || !self.has(key, size);
        if !self.plan.wants(key, size) || !useful || self.baking.contains_key(&(key, size)) {
            return None;
        }
        let job = Job { key, size, derive };
        self.baking.insert((key, size), (job, bytes + if derive { SIDE_BYTES } else { 0 }));
        Some(job)
    }

    /// Whether the side sprites of `key` are held or being baked.
    fn has_sides(&self, key: CoverKey) -> bool {
        self.held.get(&key).is_some_and(|e| e.derived) || self.baking.values().any(|(j, _)| j.key == key && j.derive)
    }

    /// The bake of `job` finished. Returns whether its face was kept.
    pub fn baked(&mut self, job: Job, done: Baked<I>) -> bool {
        self.baking.remove(&(job.key, job.size));
        if !self.plan.has(job.key) {
            return false;
        }
        let slot = self.plan.needs.iter().find(|n| n.request.key == job.key).and_then(|n| n.slot);
        let entry = self.held.entry(job.key).or_default();
        entry.slot = slot.or(entry.slot);
        // The side sprites do not depend on the size of the face they came from.
        entry.dim = entry.dim.take().or(done.dim);
        entry.mirror = entry.mirror.take().or(done.mirror);
        entry.derived |= job.derive;
        let better = entry.best().is_none_or(|f| f.size.px() < job.size.px());
        if better {
            let face = Some(Face { size: job.size, image: done.face });
            if entry.face.is_none() {
                entry.face = face;
            } else {
                // One never painted has no tile to drop.
                entry.better = face;
            }
        }
        self.trim();
        better
    }

    /// The library could not load this cover.
    pub fn failed(&mut self, key: CoverKey, size: VariantSize) {
        self.answered(key, size);
        self.failed.insert(CoverRequest { key, size });
    }

    /// Failed covers may be asked for again: the library has changed.
    pub fn allow_retries(&mut self) {
        self.failed.clear();
    }

    fn answered(&mut self, key: CoverKey, size: VariantSize) {
        self.sent.retain(|r| *r != CoverRequest { key, size });
    }

    // ------------------------------------------------------------ queries

    /// What the newest batch still waits for.
    pub fn queued(&self) -> &[CoverRequest] {
        &self.sent
    }

    /// Whether a face of at least `size` is held.
    pub fn has(&self, key: CoverKey, size: VariantSize) -> bool {
        self.held.get(&key).and_then(Entry::best).is_some_and(|f| f.size.px() >= size.px())
    }

    /// Whether `key` failed, in any size, and nothing of it can be shown.
    pub fn is_missing(&self, key: CoverKey) -> bool {
        !self.held.contains_key(&key)
            && VariantSize::ALL.into_iter().any(|size| self.failed.contains(&CoverRequest { key, size }))
    }

    /// The best face of `key` in memory, to bake something else from.
    pub fn source(&self, key: CoverKey) -> Option<I> {
        self.held.get(&key).and_then(Entry::best).map(|f| f.image.clone())
    }

    /// Whether everything wanted has been answered, baked and painted.
    pub fn settled(&self) -> bool {
        self.sent.is_empty() && self.baking.is_empty() && !self.deferred
    }

    /// Bytes of sprites and pending buffers in memory.
    pub fn cpu_bytes(&self) -> usize {
        self.held.values().map(Entry::bytes).sum::<usize>() + self.baking.values().map(|(_, b)| b).sum::<usize>()
    }

    /// Bytes of sprites in the atlas.
    pub fn texture_bytes(&self) -> usize {
        self.uploaded().map(|(_, i)| i.bytes()).sum()
    }

    fn uploaded(&self) -> impl Iterator<Item = (SpriteId, &I)> {
        self.held
            .iter()
            .flat_map(|(k, e)| e.sprites(*k))
            .filter(|(id, _)| self.budget.contains(id.key, id.size, id.kind))
    }

    /// Whether an upload was put off in the last frame, so another is owed.
    pub fn deferred(&self) -> bool {
        self.deferred
    }

    /// Bytes of first uploads in the last frame, the reserved ones included.
    pub fn uploads(&self) -> usize {
        self.budget.used()
    }

    // ------------------------------------------------------------ painting

    /// Starts a frame. Paint the nearest covers first: uploads run out.
    pub fn begin_frame(&mut self) {
        self.budget.next_frame();
        self.painted.clear();
        self.deferred = false;
    }

    /// Charges `bytes` of this frame's uploads to images of other surfaces that
    /// it paints for the first time: the room's fields, the lights, the glass.
    pub fn reserve(&mut self, bytes: usize) {
        self.budget.reserve(bytes);
    }

    /// The sprites of `key` to paint now; `veiled` when its side face shows.
    /// A better face replaces the old one in the frame it can be uploaded.
    pub fn paint(&mut self, key: CoverKey, veiled: bool) -> Painted<I> {
        let Self { held, budget, painted, deferred, retired, .. } = self;
        let Some(entry) = held.get_mut(&key) else {
            return Painted { face: None, dim: None, mirror: None };
        };
        let mut admit = |budget: &mut UploadBudget, size: VariantSize, kind: SpriteKind, image: &I| {
            let ok = budget.admit_sprite(key, size, kind, image.bytes());
            if ok {
                painted.insert(SpriteId { key, size, kind });
            } else {
                *deferred = true;
            }
            ok.then(|| image.clone())
        };
        if let Some(better) = entry.better.take_if(|b| admit(budget, b.size, SpriteKind::Color, &b.image).is_some())
            && let Some(old) = entry.face.replace(better)
            && budget.evict(key, old.size, SpriteKind::Color)
        {
            retired.push(old.image);
        }
        let face = entry.face.as_ref().and_then(|f| admit(budget, f.size, SpriteKind::Color, &f.image));
        let mut side = |kind, image: &Option<I>| image.as_ref().and_then(|i| admit(budget, VariantSize::S256, kind, i));
        let dim = if veiled { side(SpriteKind::Dim, &entry.dim) } else { None };
        let mirror = side(SpriteKind::Reflection, &entry.mirror);
        Painted { face, dim, mirror }
    }

    /// Ends a frame. Returns the images to drop from the atlas: those evicted,
    /// those replaced, and the farthest idle ones above the atlas limits.
    #[must_use]
    pub fn end_frame(&mut self) -> Vec<I> {
        let mut idle: Vec<(usize, SpriteId, usize)> = self
            .uploaded()
            .filter(|(id, _)| !self.painted.contains(id))
            .map(|(id, i)| (self.distance(id.key), id, i.bytes()))
            .collect();
        let mut total: usize = idle.iter().map(|(_, _, b)| b).sum();
        if total > self.limits.idle {
            idle.sort_by_key(|(d, ..)| std::cmp::Reverse(*d));
            for (_, id, bytes) in idle {
                if total <= self.limits.idle {
                    break;
                }
                total -= bytes;
                let image = self
                    .held
                    .get(&id.key)
                    .and_then(|e| e.sprites(id.key).find(|(i, _)| *i == id).map(|(_, image)| image.clone()));
                self.budget.evict(id.key, id.size, id.kind);
                self.retired.extend(image);
            }
        }
        self.trim();
        std::mem::take(&mut self.retired)
    }

    /// Records between `key` and the front; unplaced covers are the farthest.
    fn distance(&self, key: CoverKey) -> usize {
        self.held.get(&key).and_then(|e| e.slot).map_or(usize::MAX, |s| s.abs_diff(self.plan.front))
    }

    /// Frees unpinned covers until the memory and atlas limits hold: those the
    /// plan has no use for first, or they would push out covers it then asks
    /// for again, and the farthest first among equals. A cover that only the
    /// atlas has no room for keeps its pixels.
    fn trim(&mut self) {
        let (mut cpu, mut atlas) = (self.cpu_bytes(), self.texture_bytes());
        let Limits { cpu: cpu_limit, textures: atlas_limit, .. } = self.limits;
        if cpu <= cpu_limit && atlas <= atlas_limit {
            return;
        }
        let mut free: Vec<(bool, usize, CoverKey)> = self
            .held
            .keys()
            .filter(|k| !self.plan.pinned(**k))
            .map(|k| (!self.plan.has(*k), self.distance(*k), *k))
            .collect();
        free.sort_by_key(|f| std::cmp::Reverse(*f));
        for (.., key) in free {
            let drop_pixels = cpu > cpu_limit;
            if !drop_pixels && atlas <= atlas_limit {
                break;
            }
            let Some(e) = self.held.get(&key) else { continue };
            for (id, image) in e.sprites(key) {
                // What the last frame painted is on screen and comes straight back.
                let shown = !drop_pixels && self.painted.contains(&id);
                if !shown && self.budget.evict(id.key, id.size, id.kind) {
                    atlas -= image.bytes();
                    self.retired.push(image.clone());
                }
            }
            if drop_pixels {
                cpu -= e.bytes();
                self.held.remove(&key);
            }
        }
    }
}
