//! Filesystem watcher for library roots.
//!
//! Uses `notify` 9 + `notify-debouncer-full` 0.8 with a 400 ms debounce window.
//! Relevant changes or watcher overflow triggers a coalesced rescan via the engine's
//! scan coordinator. Changes in hidden folders do not: the scan passes over them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, event::{CreateKind, MetadataKind, ModifyKind, RemoveKind}};
use notify_debouncer_full::{
    Config, DebounceEventResult, Debouncer, NoCache, new_debouncer_opt,
};

use crate::scan::{absolutize, is_hidden};

pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(400);

/// How the words begin that say what is not watched.
const NO_WATCHER: &str = "failed to start file watcher: ";
const UNWATCHED: &str = "failed to watch ";

/// Whether an error of the library is only about watching its folders. They are
/// scanned all the same, and a change in them shows at the next scan.
pub fn is_warning(message: &str) -> bool {
    message.starts_with(NO_WATCHER) || message.starts_with(UNWATCHED)
}

/// Recursive debounced watcher across all existing library roots.
pub struct LibraryWatcher {
    debouncer: Debouncer<RecommendedWatcher, NoCache>,
}

impl LibraryWatcher {
    /// Starts watching every existing directory in `roots` recursively.
    ///
    /// Returns the live watcher along with any non-fatal per-root watch errors.
    /// `on_change` hears whether a root itself went, and the watch on it too: it was
    /// unmounted, moved or deleted.
    pub fn start<F>(roots: &[PathBuf], on_change: F) -> Result<(Self, Vec<String>), String>
    where
        F: Fn(bool) + Send + 'static,
    {
        let seen_from: Vec<PathBuf> = roots.iter().filter_map(|r| absolutize(r).ok()).collect();
        // We rescan on either half of a rename. No need for a second
        // recursive walk (including symlinks) to pair paths by file ID.
        let mut debouncer = new_debouncer_opt::<_, RecommendedWatcher, NoCache>(
            Config::default().with_timeout(WATCH_DEBOUNCE),
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    let went = |kind| matches!(kind, EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
                    let lost = events.iter().any(|e| went(e.kind) && e.paths.iter().any(|p| seen_from.contains(p)));
                    if lost || events.iter().any(|e| e.need_rescan() || (relevant(e.kind, &e.paths) && concerns(&e.paths, &seen_from))) {
                        on_change(lost);
                    }
                }
                // On overflow or watcher errors, rescan the roots so no change is missed.
                Err(_errors) => {
                    on_change(false);
                }
            },
            NoCache::new(),
        )
        .map_err(|e| format!("{NO_WATCHER}{e}"))?;

        let mut warnings = Vec::new();
        for root in roots {
            // Roots that do not exist (or are not directories, e.g. an unmounted drive)
            // are intentionally not watched; the scanner reports them as offline roots,
            // and the engine looks for them and starts anew once they are there.
            if !root.is_dir() {
                continue;
            }
            if let Err(err) = debouncer.watch(root, RecursiveMode::Recursive) {
                warnings.push(format!("{UNWATCHED}{}: {err}", root.display()));
            }
        }

        Ok((Self { debouncer }, warnings))
    }

    /// Stops the underlying debouncer thread and waits for it to finish.
    pub fn stop(self) {
        self.debouncer.stop();
    }
}

// Only discard known irrelevant events. Keep ambiguous paths, folder
// changes, moves, and all overflow and root-loss notifications.
fn relevant(kind: EventKind, paths: &[PathBuf]) -> bool {
    use crate::photos::folders::is_picture_name;
    use crate::scan::{is_audio_extension, sidecar_priority};
    match kind {
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime | MetadataKind::Extended)) => false,
        EventKind::Create(CreateKind::File) | EventKind::Remove(RemoveKind::File)
        | EventKind::Modify(ModifyKind::Data(_)) => paths.is_empty() || paths.iter().any(|path| {
            is_audio_extension(path)
                || path.file_name().and_then(|n| n.to_str()).is_none_or(|n| sidecar_priority(n).is_some() || is_picture_name(n))
        }),
        _ => true,
    }
}

/// Whether an event at `paths` can change what a scan of `roots` finds.
fn concerns(paths: &[PathBuf], roots: &[PathBuf]) -> bool {
    let hidden = |path: &Path| {
        let mut over = roots.iter().filter(|root| path.starts_with(root)).peekable();
        over.peek().is_some() && over.all(|root| is_hidden(path, root))
    };
    paths.is_empty() || !paths.iter().all(|path| hidden(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_preserves_music_sidecars_and_structural_events() {
        let file = EventKind::Create(CreateKind::File);
        let check = |kind, path: &str| relevant(kind, &[PathBuf::from(path)]);
        assert!(!check(file, "notes.txt"));
        assert!(!check(file, "unfinished.part"));
        assert!(check(file, "music.FLAC"));
        assert!(check(file, "Folder.JPEG"));
        assert!(check(file, "Artist.PNG"));
        assert!(check(EventKind::Remove(RemoveKind::File), "artist.jpg"));
        assert!(check(EventKind::Create(CreateKind::Folder), "disc.1"));
        assert!(check(EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any)), "temp.part"));
        assert!(check(EventKind::Any, "drive"));
        assert!(!check(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended)), "music.mp3"));
        // On a Mac a song that nobody could read may be one that we can read now.
        assert!(check(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Ownership)), "music.mp3"));
    }

    #[test]
    fn only_what_is_hidden_from_every_folder_is_no_concern() {
        let roots = ["/m/.music", "/m/.music/.live"].map(PathBuf::from);
        let concern = |paths: &[&str]| concerns(&paths.iter().map(PathBuf::from).collect::<Vec<_>>(), &roots);
        assert!(concern(&["/m/.music/a/01.mp3"]) && concern(&["/m/.music"]));
        assert!(!concern(&["/m/.music/.Trash-1000/01.mp3"]) && !concern(&["/m/.music/a/._01.mp3"]));
        assert!(concern(&["/m/.music/.live/01.mp3"]), "a folder of its own");
        assert!(!concern(&["/m/.music/.live/.old/01.mp3"]));
        assert!(concern(&["/m/.music/.Trash-1000/01.mp3", "/m/.music/01.mp3"]), "out of the trash");
        assert!(concern(&["/elsewhere/.x"]) && concern(&[]));
    }

    #[test]
    fn what_is_not_watched_is_a_warning_and_a_failed_scan_is_not() {
        for words in [
            "failed to watch /mnt/music: OS file watch limit reached. about [\"/mnt/music\"]",
            "failed to start file watcher: Too many open files",
        ] {
            assert!(is_warning(words), "{words}");
        }
        assert!(is_warning(&format!("{UNWATCHED}/mnt/music: no")) && is_warning(&format!("{NO_WATCHER}no")));
        for words in ["database is locked", "i/o error: failed to watch", ""] {
            assert!(!is_warning(words), "{words}");
        }
    }
}
