//! Per-frame unique first-paint texture upload budgeting for cover sprites.

use std::collections::HashSet;

use phlow_library::{CoverKey, VariantSize};

/// Default per-frame first-paint upload budget (8 MiB).
pub const DEFAULT_FRAME_UPLOAD_BUDGET: usize = 8 * 1024 * 1024;
/// Default CPU decoded/baked cover memory budget (24 MiB). It holds what is near the front.
/// What was passed is read from the library again: a fling through 300 records showed no cover late.
pub const DEFAULT_CPU_BUDGET: usize = 24 * 1024 * 1024;
/// Default GPU atlas texture budget (384 MiB).
pub const DEFAULT_TEXTURE_BUDGET: usize = 384 * 1024 * 1024;

/// Sprite kind derived from a cover variant so each baked image has a distinct upload identity.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpriteKind {
    Color,
    Dim,
    Reflection,
    Room,
}

/// Unique identity of an uploaded sprite in the texture atlas.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SpriteId {
    pub key: CoverKey,
    pub size: VariantSize,
    pub kind: SpriteKind,
}

/// Reserves per-frame upload bytes for unique first paints.
///
/// Repeated requests for an already-admitted `(CoverKey, VariantSize, SpriteKind)`
/// succeed without consuming additional budget; new textures that would exceed
/// `limit` are deferred (`false`) until a subsequent frame.
#[derive(Clone, Debug)]
pub struct UploadBudget {
    limit: usize,
    used: usize,
    admitted: HashSet<SpriteId>,
}

impl UploadBudget {
    /// Create an upload budget capped at `bytes` of unique first-paint uploads per frame.
    pub fn new(bytes: usize) -> Self {
        Self {
            limit: bytes,
            used: 0,
            admitted: HashSet::new(),
        }
    }

    /// Admit a primary colour cover sprite against the per-frame budget.
    pub fn admit(&mut self, key: CoverKey, size: VariantSize, bytes: usize) -> bool {
        self.admit_sprite(key, size, SpriteKind::Color, bytes)
    }

    /// Admit a cover sprite of a specific [`SpriteKind`] against the per-frame budget.
    pub fn admit_sprite(
        &mut self,
        key: CoverKey,
        size: VariantSize,
        kind: SpriteKind,
        bytes: usize,
    ) -> bool {
        let id = SpriteId { key, size, kind };
        if self.admitted.contains(&id) {
            return true;
        }
        let Some(total) = self.used.checked_add(bytes) else {
            return false;
        };
        if total > self.limit {
            return false;
        }
        self.used = total;
        self.admitted.insert(id);
        true
    }

    /// Charge `bytes` uploaded by something without an identity here.
    pub fn reserve(&mut self, bytes: usize) {
        self.used = self.used.saturating_add(bytes);
    }

    /// Start a new frame, resetting the per-frame byte counter while keeping
    /// already-uploaded sprites resident (so they do not count as first paints again).
    pub fn next_frame(&mut self) {
        self.used = 0;
    }

    /// Mark a retired sprite as evicted from the atlas so any future upload
    /// counts as a first paint again.
    pub fn evict(&mut self, key: CoverKey, size: VariantSize, kind: SpriteKind) -> bool {
        self.admitted.remove(&SpriteId { key, size, kind })
    }

    /// Mark all variants and derived sprites for `key` as evicted.
    pub fn evict_cover(&mut self, key: CoverKey) {
        self.admitted.retain(|id| id.key != key);
    }

    /// Clear both per-frame usage and admitted sprite history.
    pub fn reset(&mut self) {
        self.used = 0;
        self.admitted.clear();
    }

    /// Bytes reserved so far in the current frame.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Per-frame byte limit.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Remaining upload bytes available in the current frame.
    pub fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.used)
    }

    /// True if this sprite identity is already admitted / resident.
    pub fn contains(&self, key: CoverKey, size: VariantSize, kind: SpriteKind) -> bool {
        self.admitted.contains(&SpriteId { key, size, kind })
    }
}
