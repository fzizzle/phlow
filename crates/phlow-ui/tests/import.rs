//! What the window says while there is no music yet.

use std::path::PathBuf;

use phlow_library::{ScanProgress, ScanReport};
use phlow_ui::import::{ImportStatus, ImportView, sweep};

fn roots() -> Vec<PathBuf> {
    vec!["/mnt/music".into(), "/srv/more".into()]
}

fn p(done: usize, total: usize) -> ScanProgress {
    ScanProgress { done, total }
}

#[test]
fn a_walk_without_a_total_is_indeterminate_then_counts() {
    let mut s = ImportStatus::default();
    assert_eq!(s.view(), ImportView::Waiting);
    s.progress(p(500, 0));
    assert_eq!(s.view(), ImportView::Walking);
    assert!(!s.settled());
    s.progress(p(50, 200));
    assert_eq!(s.view(), ImportView::Reading { done: 50, total: 200 });
    // Nothing moves once the scan has ended.
    s.finished(ScanReport::default());
    assert_eq!(s.view(), ImportView::Empty);
    assert!(s.settled());
}

#[test]
fn a_failed_scan_clears_progress_and_stays_an_error_until_the_next_scan() {
    let mut s = ImportStatus::default();
    s.progress(p(500, 0));
    s.failed("database is locked");
    assert_eq!(s.view(), ImportView::Failed("database is locked"));
    assert!(s.settled());
    let message = s.message(&roots()).unwrap();
    assert!(message.contains("database is locked") && !message.contains("No music found"), "{message}");

    s.progress(p(1, 0));
    assert_eq!(s.view(), ImportView::Walking);
    s.finished(ScanReport::default());
    assert_eq!(s.view(), ImportView::Empty);
}

#[test]
fn an_error_before_any_scan_or_before_a_rescan_counts_shows_too() {
    // The database would not open: no scan ever starts.
    let mut s = ImportStatus::default();
    s.failed("cannot open library.db");
    assert_eq!(s.view(), ImportView::Failed("cannot open library.db"));

    // A rescan that fails before its first progress report.
    let mut s = ImportStatus::default();
    s.finished(ScanReport::default());
    s.failed("disk error");
    assert_eq!(s.view(), ImportView::Failed("disk error"));
}

#[test]
fn an_error_building_the_result_of_a_scan_outlives_its_report() {
    // The library sends the error and then still reports the scan.
    let mut s = ImportStatus::default();
    s.progress(p(10, 10));
    s.failed("snapshot failed");
    s.finished(ScanReport { added: 10, ..Default::default() });
    assert_eq!(s.view(), ImportView::Failed("snapshot failed"));
}

#[test]
fn an_offline_folder_is_named_and_never_called_empty() {
    let mut s = ImportStatus::default();
    s.finished(ScanReport { offline_roots: vec!["/mnt/music".into()], ..Default::default() });
    assert_eq!(s.view(), ImportView::Offline(&["/mnt/music".into()]));
    let one = s.message(&roots()).unwrap();
    assert!(one.contains("/mnt/music is unavailable") && !one.contains("/srv/more"), "{one}");
    assert!(!one.contains("No music found"), "{one}");

    s.finished(ScanReport { offline_roots: roots(), ..Default::default() });
    let two = s.message(&roots()).unwrap();
    assert!(two.contains("/mnt/music and /srv/more are unavailable"), "{two}");
}

#[test]
fn the_empty_message_keeps_the_config_path_on_its_own_line() {
    let mut s = ImportStatus::default();
    s.finished(ScanReport::default());
    assert_eq!(
        s.message(&roots()).unwrap(),
        "No music found in /mnt/music, /srv/more.\nAdd folders in Settings."
    );
    s.finished(ScanReport { cancelled: true, ..Default::default() });
    assert_eq!(s.message(&roots()), None);
}

#[test]
fn the_indeterminate_sweep_stays_inside_the_track_and_never_fills_it() {
    for i in 0..400 {
        let (x, w) = sweep(i as f32 * 0.01);
        assert!(x >= 0.0 && w >= 0.0 && x + w <= 1.0 + 1e-5, "{x} {w}");
        assert!(w <= 0.31, "{w} reads as progress");
    }
}

// ---- the import experiment

use std::time::{Duration, Instant};

use phlow_ui::import::{Ask, Cause, Feedback, Note, away, count, number, troubles};

const LATER: Duration = Duration::from_secs(60);

fn failed(words: &[&str]) -> Vec<(PathBuf, String)> {
    words.iter().enumerate().map(|(i, w)| (format!("/mnt/music/{i}.mp3").into(), (*w).to_owned())).collect()
}

#[test]
fn a_first_import_is_said_at_once_and_says_what_can_play() {
    let (mut s, now) = (Feedback::default(), Instant::now());
    assert_eq!(s.note(0, 0, now), None);
    s.progress(p(500, 0), true, now);
    assert!(s.first_import());
    assert_eq!(s.note(0, 0, now), Some(Note::Looking { found: 500 }));
    s.progress(p(50, 3088), true, now);
    // Records are there by now. It is still the same import.
    s.progress(p(1240, 3088), false, now);
    let note = s.note(12, 0, now).unwrap();
    assert_eq!(note.words().0, "12 records ready to play, 1,240 of 3,088 songs read");
    assert!((note.done().unwrap() - 0.4016).abs() < 0.001);
    s.progress(p(3088, 3088), false, now);
    assert_eq!(s.note(12, 0, now), Some(Note::Sorting { total: 3088 }), "all read is not all done");
    s.finished(&ScanReport { added: 3088, ..Default::default() }, now);
    assert_eq!(s.note(241, 0, now).unwrap().words().0, "241 records ready to play");
    assert_eq!(s.note(241, 0, now + LATER), None);
}

#[test]
fn a_usual_scan_is_silent_unless_it_takes_long_or_was_asked_for() {
    let (mut s, now) = (Feedback::default(), Instant::now());
    s.progress(p(10, 0), false, now);
    assert_eq!(s.note(9, 0, now), None);
    let due = s.next_wake(now).unwrap();
    assert!(s.note(9, 0, due).is_some());
    s.finished(&ScanReport { unchanged: 10, ..Default::default() }, now);
    assert_eq!(s.note(9, 0, now), None);

    s.asks();
    s.progress(p(10, 0), false, now);
    assert!(s.note(9, 0, now).is_some());
    s.finished(&ScanReport { added: 12, missing: 1, ..Default::default() }, now);
    assert_eq!(s.note(9, 0, now).unwrap().words().0, "12 songs added, 1 gone");
    s.progress(p(10, 0), false, now);
    assert_eq!(s.note(9, 0, now).map(|n| n.done()), Some(None), "nobody asked for this one, so the result stays");
}

#[test]
fn a_folder_that_is_away_is_named_until_it_is_put_away_or_back() {
    let (mut s, now) = (Feedback::default(), Instant::now());
    let gone = ScanReport { offline_roots: vec!["/mnt/music".into()], ..Default::default() };
    s.finished(&gone, now);
    let note = s.note(9, 4, now + LATER).unwrap();
    assert_eq!(note.words().0, "/mnt/music is not available, so 4 records wait in ink");
    assert_eq!(note.ask(), Some(Ask::LookAgain));

    s.put_away(note);
    assert_eq!(s.note(9, 4, now), None);
    // Pressing play on such a record brings it back, with an answer.
    s.asks();
    s.progress(p(1, 0), false, now);
    s.finished(&gone, now);
    let again = s.note(9, 4, now).unwrap();
    assert_eq!(again.words().1, "/mnt/music is still not available");
    s.put_away(Note::Away { folders: vec!["/mnt/music".into()], records: 4, again: false });
    assert_eq!(s.note(9, 4, now), None);

    s.finished(&ScanReport { unchanged: 30, ..Default::default() }, now);
    assert_eq!(s.note(9, 0, now), None);
}

#[test]
fn a_file_that_cannot_be_opened_is_not_reported_as_damaged() {
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let wrapped = phlow_library::TagError::Parse(denied.into());
    assert_eq!(Cause::of(&wrapped.to_string()), Cause::NotAllowed);
}

#[test]
fn unread_songs_are_grouped_by_what_helps() {
    let files = failed(&[
        "tag I/O error: Permission denied (os error 13)",
        "tag parse error: failed to parse Mpeg file",
        "Phlow cannot play Opus yet",
        "tag I/O error: Permission denied (os error 13)",
        "tag I/O error: Input/output error (os error 5)",
        "IO error for operation on /mnt/music/4.mp3: No such file or directory (os error 2)",
    ]);
    let groups: Vec<_> = troubles(&files).into_iter().map(|t| (t.cause, t.files.len())).collect();
    assert_eq!(
        groups,
        [(Cause::NotAllowed, 2), (Cause::Drive, 1), (Cause::Gone, 1), (Cause::Kind, 1), (Cause::Unclear, 1)]
    );

    let (mut s, now) = (Feedback::default(), Instant::now());
    s.finished(&ScanReport { unchanged: 3, failed: files.clone(), ..Default::default() }, now);
    assert_eq!(s.note(9, 0, now).unwrap().words().0, "6 songs could not be read");
    assert_eq!(s.note(9, 0, now + LATER), None, "known from before, so it is only mentioned");
    s.finished(&ScanReport { added: 3, failed: files, ..Default::default() }, now);
    assert_eq!(s.note(9, 0, now + LATER).unwrap().ask(), Some(Ask::SeeUnread));
}

#[test]
fn an_empty_window_says_what_is_wrong_and_never_guesses() {
    let mut s = Feedback::default();
    let now = Instant::now();
    assert_eq!(s.notice(&roots(), true), None);
    s.progress(p(0, 0), true, now);
    assert_eq!(s.notice(&roots(), true).unwrap().lines, ["in /mnt/music and /srv/more"]);
    s.progress(p(5, 20), true, now);
    let n = s.notice(&roots(), true).unwrap();
    assert_eq!((n.title.as_str(), n.done, n.busy), ("Reading 20 songs", 0.25, true));

    s.failed("database is locked", now);
    let n = s.notice(&roots(), true).unwrap();
    assert!(n.lines[0] == "database is locked" && n.ask == Some(Ask::LookAgain));
    assert_eq!(s.notice(&roots(), false).unwrap().ask, None, "nothing is left that could look again");

    s.progress(p(0, 0), true, now);
    s.finished(&ScanReport { offline_roots: roots(), ..Default::default() }, now);
    assert_eq!(s.notice(&roots(), true).unwrap().title, "/mnt/music and /srv/more are not available");
    s.finished(&ScanReport { failed: failed(&["?", "?"]), ..Default::default() }, now);
    let n = s.notice(&roots(), true).unwrap();
    assert_eq!((n.title.as_str(), n.ask), ("None of the 2 songs could be read", Some(Ask::SeeUnread)));
    s.finished(&ScanReport::default(), now);
    assert!(s.notice(&roots(), true).unwrap().title.starts_with("No music in /mnt/music"));
    assert_eq!(s.notice(&[], true).unwrap().title, "No music folder yet");
}

#[test]
fn only_records_without_any_song_left_are_away() {
    let s = phlow_library::synthetic(300, 3);
    let paths: Vec<_> = s.tracks.iter().map(|t| t.path.to_path_buf()).collect();
    let root: PathBuf = paths[0].ancestors().filter(|a| paths.iter().all(|p| p.starts_with(a))).max_by_key(|a| a.as_os_str().len()).unwrap().into();
    assert!(away(&s, std::slice::from_ref(&root), &[]).is_empty());
    assert_eq!(away(&s, std::slice::from_ref(&root), std::slice::from_ref(&root)).len(), s.albums.len());
    // A folder inside it that is there has its records.
    let album = &s.albums[0];
    let own = s.tracks[album.tracks[0] as usize].path.parent().unwrap().to_path_buf();
    let gone = away(&s, &[root.clone(), own], &[root]);
    assert!(!gone.contains(&album.id));
}

#[test]
fn numbers_are_written_as_they_are_read() {
    assert_eq!([number(0), number(999), number(3088), number(1_234_567)], ["0", "999", "3,088", "1,234,567"]);
    assert_eq!([count(1, "song"), count(2, "song")], ["1 song", "2 songs"]);
}
