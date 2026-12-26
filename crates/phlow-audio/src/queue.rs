//! The play queue: occurrences of tracks and a cursor. Pure data; the engine drives it.

use phlow_library::TrackId;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// One occurrence in the queue. The same song queued twice gets two keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QueueKey(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct QueueItem {
    pub key: QueueKey,
    pub track: TrackId,
    pub path: Arc<Path>,
}

/// The engine's one monotonic source of occurrence keys. Clones share the sequence, so the UI
/// can mint keys for a large queue on a worker before sending it.
#[derive(Clone, Debug)]
pub struct KeySeq(Arc<AtomicU64>);

impl KeySeq {
    pub fn new() -> KeySeq {
        KeySeq(Arc::new(AtomicU64::new(1)))
    }

    pub fn next(&self) -> QueueKey {
        QueueKey(self.0.fetch_add(1, Ordering::Relaxed))
    }

    /// The next `n` keys, for a queue that is built elsewhere.
    pub fn reserve(&self, n: usize) -> impl ExactSizeIterator<Item = QueueKey> + use<> {
        let first = self.0.fetch_add(n as u64, Ordering::Relaxed);
        (0..n).map(move |i| QueueKey(first + i as u64))
    }

    /// A new occurrence of `track`.
    pub fn item(&self, track: TrackId, path: Arc<Path>) -> QueueItem {
        QueueItem { key: self.next(), track, path }
    }
}

impl Default for KeySeq {
    fn default() -> Self {
        KeySeq::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrevAction {
    Restart,
    Previous,
}

/// Items are stored as a shared slice so a snapshot for subscribers or the decoder is a
/// reference-count bump; edits rebuild the slice.
#[derive(Clone, Debug)]
pub struct Queue {
    items: Arc<[QueueItem]>,
    cursor: Option<usize>,
}

impl Default for Queue {
    fn default() -> Self {
        Queue { items: Arc::from(Vec::new()), cursor: None }
    }
}

impl Queue {
    /// Replaces everything; the cursor goes to `start`, clamped to the last item.
    pub fn replace(&mut self, items: Vec<QueueItem>, start: usize) {
        self.cursor = if items.is_empty() { None } else { Some(start.min(items.len() - 1)) };
        self.items = Arc::from(items);
    }

    /// Adds to the end. Never moves the cursor, including on an empty queue.
    pub fn append(&mut self, items: Vec<QueueItem>) {
        if items.is_empty() {
            return;
        }
        let mut v = Vec::with_capacity(self.items.len() + items.len());
        v.extend_from_slice(&self.items);
        v.extend(items);
        self.items = Arc::from(v);
    }

    /// Removes a future entry. The current and past entries cannot be removed.
    pub fn remove(&mut self, key: QueueKey) -> bool {
        let Some(i) = self.index_of(key) else { return false };
        if self.cursor.is_some_and(|c| i <= c) {
            return false;
        }
        let mut v = self.items.to_vec();
        v.remove(i);
        self.items = Arc::from(v);
        true
    }

    /// Where an entry goes that is to follow `after`: next, if that is not still to come.
    fn place_after(&self, after: Option<QueueKey>) -> usize {
        let next = self.cursor.map_or(0, |c| c + 1);
        after.and_then(|key| self.index_of(key)).map_or(next, |i| (i + 1).max(next))
    }

    /// Adds after `after`, among what is still to come: right after the current entry where
    /// that is `None`, has passed or is gone. Never moves the cursor.
    pub fn insert(&mut self, items: Vec<QueueItem>, after: Option<QueueKey>) -> bool {
        if items.is_empty() {
            return false;
        }
        let at = self.place_after(after);
        self.items = [&self.items[..at], &items, &self.items[at..]].concat().into();
        true
    }

    /// Moves an entry that is still to come, to where `insert` would put it.
    pub fn move_after(&mut self, key: QueueKey, after: Option<QueueKey>) -> bool {
        let Some(from) = self.index_of(key) else { return false };
        if self.cursor.is_some_and(|c| from <= c) || after == Some(key) {
            return false;
        }
        let at = self.place_after(after);
        let to = if at > from { at - 1 } else { at };
        if to == from {
            return false;
        }
        let mut v = self.items.to_vec();
        let item = v.remove(from);
        v.insert(to, item);
        self.items = v.into();
        true
    }

    /// Replaces what comes after the current entry. Entries of `items` that have been reached
    /// already are not repeated.
    pub fn set_upcoming(&mut self, items: Vec<QueueItem>) -> bool {
        let Some(c) = self.cursor else { return false };
        let past = &self.items[..=c];
        let reached: HashSet<QueueKey> = past.iter().map(|i| i.key).collect();
        let mut v = past.to_vec();
        v.extend(items.into_iter().filter(|i| !reached.contains(&i.key)));
        if v[..] == self.items[..] {
            return false;
        }
        self.items = v.into();
        true
    }

    pub fn jump(&mut self, key: QueueKey) -> bool {
        match self.index_of(key) {
            Some(i) => {
                self.cursor = Some(i);
                true
            }
            None => false,
        }
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.cursor.map(|c| &self.items[c])
    }

    /// Advances and returns the new current item; None (and no move) at the last entry.
    #[allow(clippy::should_implement_trait)] // the planned interface; a queue is not an iterator
    pub fn next(&mut self) -> Option<&QueueItem> {
        let c = self.cursor?;
        if c + 1 >= self.items.len() {
            return None;
        }
        self.cursor = Some(c + 1);
        Some(&self.items[c + 1])
    }

    /// Restart past three seconds or at the first entry; otherwise step back.
    pub fn previous(&mut self, position_ms: u64) -> PrevAction {
        match self.cursor {
            Some(c) if c > 0 && position_ms <= 3_000 => {
                self.cursor = Some(c - 1);
                PrevAction::Previous
            }
            _ => PrevAction::Restart,
        }
    }

    pub fn peek_next(&self) -> Option<&QueueItem> {
        self.cursor.and_then(|c| self.items.get(c + 1))
    }

    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    pub fn snapshot(&self) -> Arc<[QueueItem]> {
        self.items.clone()
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn index_of(&self, key: QueueKey) -> Option<usize> {
        self.items.iter().position(|i| i.key == key)
    }
}
