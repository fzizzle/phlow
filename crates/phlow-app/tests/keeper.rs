//! The keeper of config.toml, on temporary folders.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use phlow_app::config::template;
use phlow_app::keeper::{Ends, Files, Keeper, Keeping};
use phlow_ui::MotionPref;
use phlow_ui::settings::{Change, FileState, Saved, SettingsCmd, SettingsEvent, Spot};

const PAPER: &str = "[meta]\nname = \"Paper\"\n[palette]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\naccent = \"#cba6f7\"\n";

struct Run {
    dir: tempfile::TempDir,
    files: Files,
    running: Option<(Keeping, Ends)>,
    id: u64,
}

impl Run {
    fn new() -> Run {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let cfg = home.join(".config/phlow");
        fs::create_dir_all(&cfg).unwrap();
        let files = Files { config: cfg.join("config.toml"), themes: cfg.join("themes"), home, library: dir.path().join("library"), writes: true };
        Run { dir, files, running: None, id: 0 }
    }

    fn with(text: &str) -> Run {
        let run = Run::new();
        run.put(text);
        run
    }

    fn put(&self, text: &str) {
        fs::write(&self.files.config, text).unwrap();
    }

    /// A library that was scanned with `roots`, and one song in `/nas`.
    fn library(&self, roots: &[&str]) {
        let db = phlow_library::Db::open(&self.files.library).unwrap();
        db.conn().execute("INSERT INTO file (path, size, mtime_ns) VALUES ('/nas/a.mp3', 1, 1)", []).unwrap();
        for (i, root) in roots.iter().enumerate() {
            db.conn().execute("INSERT INTO meta VALUES (?1, ?2)", (format!("folder:{i:06}"), root)).unwrap();
        }
    }

    fn text(&self) -> String {
        fs::read_to_string(&self.files.config).unwrap()
    }

    fn start(&mut self) -> FileState {
        let (keeper, ..) = Keeper::open(self.files.clone());
        let state = keeper.state().clone();
        self.running = Some(keeper.start(None));
        state
    }

    fn ask(&self, cmd: SettingsCmd) {
        self.running.as_ref().unwrap().1.ask.send(cmd).unwrap();
    }

    fn edit(&mut self, seen: &Saved, change: Change) -> u64 {
        self.id += 1;
        self.ask(SettingsCmd::Edit { id: self.id, seen: seen.clone(), change });
        self.id
    }

    fn heard(&self) -> &Receiver<SettingsEvent> {
        &self.running.as_ref().unwrap().1.heard
    }

    /// The state that is heard first and is as it should be.
    fn until(&self, right: impl Fn(&FileState) -> bool) -> FileState {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            match self.heard().recv_deadline(end).expect("the state never came") {
                SettingsEvent::File(state) if right(&state) => return state,
                _ => {}
            }
        }
    }

    fn said(&self) -> (Spot, String, Option<Change>) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let SettingsEvent::Said { at, words, again } = self.heard().recv_deadline(end).expect("nothing was said") {
                return (at, words, again);
            }
        }
    }

    fn quiet(&self) {
        std::thread::sleep(Duration::from_millis(250));
        let heard: Vec<_> = self.heard().try_iter().collect();
        assert!(heard.is_empty(), "{heard:?}");
    }

    fn finish(&mut self) {
        self.running.take().unwrap().0.finish();
    }
}

#[test]
fn a_missing_file_is_made_and_read_back() {
    let mut run = Run::new();
    fs::remove_dir(run.files.config.parent().unwrap()).unwrap();
    let state = run.start();
    assert_eq!(run.text(), template(&Saved::default(), true));
    assert_eq!(state.saved, Saved::default());
    assert_eq!(state.folders, Some(vec![run.files.home.join("Music")]));
    assert!(state.problems.is_empty());
    run.quiet();
}

#[test]
fn changes_come_one_after_the_other_and_finish_waits_for_them() {
    let mut run = Run::with("# mine\nmotion = \"full\" # always\n");
    let seen = run.start().saved;
    run.edit(&seen, Change::Motion(MotionPref::Reduced));
    run.edit(&Saved { motion: MotionPref::Reduced, ..seen.clone() }, Change::Motion(MotionPref::System));
    run.edit(&seen, Change::ArtistPhotos(true));
    run.edit(&seen, Change::Theme("paper".into()));
    let last = run.until(|s| s.answers == 4);
    assert!(last.saved.artist_photos && last.saved.theme == "paper");
    run.edit(&last.saved, Change::RemoveFolder("~/Music".into()));
    run.finish();
    let want = "# mine\nmotion = \"system\" # always\nartist_photos = true\ntheme = \"paper\"\nmusic_dirs = []\n";
    assert_eq!(run.text(), want);
    // Nothing of its own is left beside it.
    assert_eq!(fs::read_dir(run.files.config.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn what_is_changed_elsewhere_stays() {
    let mut run = Run::with("artist_photos = false\ntheme = \"a\"\nmusic_dirs = [\"/a\", \"/b\"]\n");
    let seen = run.start().saved;
    // Not looked at yet: the window still thinks it is as it was.
    run.put("artist_photos = false # now\ntheme = \"b\"\nmusic_dirs = [\"/c\", \"/b\"]\n");
    run.edit(&seen, Change::Theme("c".into()));
    run.edit(&seen, Change::ArtistPhotos(true));
    let id = run.edit(&seen, Change::RemoveFolder("/b".into()));
    let state = run.until(|s| s.answers == id);
    assert_eq!((state.saved.theme.as_str(), state.saved.artist_photos), ("b", true));
    assert_eq!(run.text(), "artist_photos = true # now\ntheme = \"b\"\nmusic_dirs = [\"/c\"]\n");
}

#[test]
fn a_save_in_an_editor_is_heard_and_its_own_is_not() {
    let mut run = Run::with("");
    let seen = run.start().saved;
    run.put("theme = \"t10\"\n");
    assert_eq!(run.until(|_| true).saved.theme, "t10");
    // The way many editors save.
    let beside = run.files.config.with_extension("new");
    fs::write(&beside, "theme = \"t11\"\n").unwrap();
    fs::rename(&beside, &run.files.config).unwrap();
    assert_eq!(run.until(|_| true).saved.theme, "t11");
    let id = run.edit(&Saved { theme: "t11".into(), ..seen }, Change::Theme("t12".into()));
    run.until(|s| s.answers == id);
    run.quiet();
}

#[test]
fn a_mistake_is_said_and_nothing_is_written_until_it_is_gone() {
    let broken = "music_dirs = [\"/a\"]\nartist_photos = maybe\n";
    let mut run = Run::with("music_dirs = [\"/a\"]\nartist_photos = true\n");
    let seen = run.start().saved;
    run.put(broken);
    let state = run.until(|s| !s.problems.is_empty());
    assert_eq!(state.problems[0].at.unwrap().0, 2);
    assert_eq!((state.saved.clone(), state.folders), (seen.clone(), Some(vec!["/a".into()])));
    run.edit(&seen, Change::Motion(MotionPref::Full));
    let (at, words, again) = run.said();
    assert_eq!((at, again), (Spot::Motion, Some(Change::Motion(MotionPref::Full))));
    assert!(words.contains("line 2"), "{words}");
    assert_eq!(run.text(), broken);
    run.put("music_dirs = [\"/a\"]\nartist_photos = false\n");
    assert!(run.until(|s| s.problems.is_empty()).saved == Saved { artist_photos: false, ..seen });
}

#[test]
fn folders_are_not_known_before_a_file_says_them() {
    let mut run = Run::with("music_dirs = [\n");
    assert_eq!(run.start().folders, None);
    run.put("music_dirs = [\"/a\"]\n");
    assert_eq!(run.until(|_| true).folders, Some(vec!["/a".into()]));
    // A link to a disk that is not there is no reason to use others.
    let mut run = Run::new();
    symlink(run.dir.path().join("gone/phlow.toml"), &run.files.config).unwrap();
    let state = run.start();
    assert!(state.folders.is_none() && state.problems.len() == 1, "{state:?}");
}

#[test]
fn nothing_is_written_behind_a_link_that_leads_nowhere() {
    // The folder of the target is there: an empty mount point.
    let mut run = Run::new();
    let mount = run.dir.path().join("mnt");
    fs::create_dir(&mount).unwrap();
    let real = mount.join("phlow.toml");
    symlink(&real, &run.files.config).unwrap();
    let state = run.start();
    assert!(state.folders.is_none() && state.problems[0].words.contains("link"), "{state:?}");
    run.edit(&state.saved, Change::ArtistPhotos(true));
    assert!(run.said().1.starts_with("Not saved"));
    run.ask(SettingsCmd::Look);
    run.until(|s| s.answers == 1);
    assert!(!real.exists());
    // It comes, and goes again while Phlow runs.
    let mine = "# mine\nmusic_dirs = [\"/nas\"]\n";
    fs::write(&real, mine).unwrap();
    let there = run.until(|s| s.problems.is_empty());
    assert_eq!(there.folders, Some(vec!["/nas".into()]));
    fs::remove_file(&real).unwrap();
    run.edit(&there.saved, Change::ArtistPhotos(true));
    assert!(run.said().1.contains("link"));
    let gone = run.until(|s| s.answers == 2 && !s.problems.is_empty());
    assert_eq!((gone.folders, gone.saved.artist_photos), (there.folders, false));
    run.finish();
    assert!(!real.exists());
}

#[test]
fn an_editor_that_has_emptied_the_file_may_finish() {
    use std::io::Write;
    let mut run = Run::with("artist_photos = false\n");
    let seen = run.start().saved;
    let mut editor = fs::File::create(&run.files.config).unwrap();
    run.edit(&seen, Change::ArtistPhotos(true));
    std::thread::sleep(Duration::from_millis(250));
    editor.write_all(b"# all that I wrote\nartist_photos = false\n").unwrap();
    drop(editor);
    run.finish();
    assert_eq!(run.text(), "# all that I wrote\nartist_photos = true\n");
}

#[test]
fn a_file_that_names_no_folders_takes_none_away() {
    // While Phlow runs.
    for text in ["", "\n", "# Phlow settings.\n", "colour_strength = 50\n"] {
        let mut run = Run::with("# Phlow settings.\nmusic_dirs = [\"/nas\"]\n");
        let seen = run.start().saved;
        run.put(text);
        run.quiet();
        // A change from the page keeps them too, and adds to them.
        fs::create_dir_all(run.files.home.join("New")).unwrap();
        run.edit(&seen, Change::AddFolder("~/New".into()));
        let state = run.until(|s| s.answers == 1);
        assert_eq!(state.folders, Some(vec!["/nas".into(), run.files.home.join("New")]));
        run.finish();
        assert!(run.text().contains("music_dirs = [\"/nas\", \"~/New\"]"));
    }
    // At start the library knows them.
    for text in ["", "# Phlow settings.\n", "artist_photos = true\n"] {
        let mut run = Run::with(text);
        run.library(&["/nas"]);
        let state = run.start();
        assert_eq!((state.folders, state.saved.folders), (Some(vec!["/nas".into()]), vec!["/nas".to_string()]));
        assert_eq!(run.text(), text);
    }
    // So it does where the file is gone, or was broken and is being mended.
    let mut run = Run::new();
    run.library(&["/nas"]);
    assert_eq!(run.start().folders, Some(vec!["/nas".into()]));
    assert!(run.text().contains("\nmusic_dirs = [\"/nas\"]\n"));
    let mut run = Run::with("music_dirs = [\"/nas\"\n");
    run.library(&["/nas"]);
    assert_eq!(run.start().folders, None);
    run.put("");
    assert_eq!(run.until(|_| true).folders, Some(vec!["/nas".into()]));
}

#[test]
fn where_nobody_knows_the_folders_the_library_waits() {
    // It is from before they were remembered.
    for text in [None, Some(""), Some("artist_photos = false\n")] {
        let mut run = Run::new();
        if let Some(text) = text {
            run.put(text);
        }
        run.library(&[]);
        let state = run.start();
        assert!(state.folders.is_none() && state.saved.folders.is_empty() && state.problems.is_empty(), "{state:?}");
        run.edit(&state.saved, Change::ArtistPhotos(true));
        let state = run.until(|s| s.answers == 1);
        assert!(state.saved.artist_photos && state.folders.is_none() && !run.text().contains("\nmusic_dirs"), "{}", run.text());
        fs::create_dir_all(run.files.home.join("Music")).unwrap();
        run.edit(&state.saved, Change::AddFolder("~/Music".into()));
        assert_eq!(run.until(|s| s.answers == 2).folders, Some(vec![run.files.home.join("Music")]));
    }
    // A file that names them counts, whatever the library knows.
    let mut run = Run::with("music_dirs = []\n");
    run.library(&["/nas"]);
    assert_eq!(run.start().folders, Some(vec![]));
}

#[test]
fn a_file_that_goes_is_made_again_from_what_is_in_use() {
    let mut run = Run::with("motion = \"full\"\nmusic_dirs = [\"/a\"]\n");
    let seen = run.start().saved;
    fs::remove_file(&run.files.config).unwrap();
    run.quiet();
    // So does one that an editor has just emptied.
    run.put("");
    run.quiet();
    let id = run.edit(&seen, Change::ArtistPhotos(true));
    let state = run.until(|s| s.answers == id);
    let saved = Saved { artist_photos: true, ..seen };
    assert_eq!(state.saved, saved);
    assert_eq!(run.text(), template(&saved, true));
}

#[test]
fn the_file_behind_a_link_is_written_and_the_link_stays() {
    let mut run = Run::new();
    let dots = run.dir.path().join("dots");
    fs::create_dir(&dots).unwrap();
    let real = dots.join("phlow.toml");
    fs::write(&real, "artist_photos = false\n").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("../../../dots/phlow.toml", &run.files.config).unwrap();
    let seen = run.start().saved;
    run.edit(&seen, Change::ArtistPhotos(true));
    run.until(|s| s.saved.artist_photos);
    assert!(fs::symlink_metadata(&run.files.config).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&real).unwrap(), "artist_photos = true\n");
    assert_eq!(fs::metadata(&real).unwrap().mode() & 0o777, 0o640);
    // A change there is heard here.
    fs::write(&real, "artist_photos = false\n").unwrap();
    run.until(|s| !s.saved.artist_photos);
}

#[test]
fn a_file_that_may_not_be_written_is_left_alone() {
    let mut run = Run::with("artist_photos = false\n");
    fs::set_permissions(&run.files.config, fs::Permissions::from_mode(0o444)).unwrap();
    let seen = run.start().saved;
    run.edit(&seen, Change::ArtistPhotos(true));
    let (at, words, again) = run.said();
    assert_eq!((at, again), (Spot::Photos, Some(Change::ArtistPhotos(true))));
    assert!(words.starts_with("Not saved"), "{words}");
    assert!(!run.until(|s| s.answers == 1).saved.artist_photos);
    assert_eq!(run.text(), "artist_photos = false\n");
}

#[test]
fn a_folder_is_added_if_it_is_a_new_one() {
    let mut run = Run::with("music_dirs = [\"~/Music\"] # mine\n");
    let home = run.files.home.clone();
    for dir in ["Music/live", "Audio/old"] {
        fs::create_dir_all(home.join(dir)).unwrap();
    }
    fs::write(home.join("song.mp3"), "").unwrap();
    let seen = run.start().saved;
    let at = |dir: &str| home.join(dir).to_str().unwrap().to_owned();
    for (dir, why) in [
        (at("Music"), "~/Music is there already"),
        ("~/Music/".into(), "already"),
        (at("Music/live"), "~/Music/live is in ~/Music"),
        ("~".into(), "~/Music is in ~"),
        (at("None"), "~/None cannot be read: it is not there"),
        (at("song.mp3"), "cannot be read"),
        ("Audio".into(), "must start with"),
    ] {
        let id = run.edit(&seen, Change::AddFolder(dir));
        let (at, words, again) = run.said();
        assert!(at == Spot::Folders && words.contains(why) && again.is_none(), "{words}");
        // The window hears that this was its answer.
        assert_eq!(run.until(|s| s.answers == id).saved, seen);
    }
    run.edit(&seen, Change::AddFolder(at("Audio/")));
    assert_eq!(run.until(|s| s.answers == 8).saved.folders, ["~/Music", "~/Audio"]);
    assert_eq!(run.text(), "music_dirs = [\"~/Music\", \"~/Audio\"] # mine\n");
}

#[test]
fn a_folder_is_the_same_through_a_link() {
    let mut run = Run::with("music_dirs = [\"~/Music\", \"~/Away/songs\"]\n");
    let home = run.files.home.clone();
    let data = run.dir.path().join("data");
    fs::create_dir_all(data.join("Music/live")).unwrap();
    fs::create_dir(data.join("drive")).unwrap();
    symlink(data.join("Music"), home.join("Music")).unwrap();
    // The folder in it is on a drive that is not there right now.
    symlink(data.join("drive"), home.join("Away")).unwrap();
    let seen = run.start().saved;
    for (dir, why) in [("", "is in"), ("Music", "already"), ("Music/live", "is in ~/Music"), ("drive", "~/Away/songs is in")] {
        run.edit(&seen, Change::AddFolder(data.join(dir).to_str().unwrap().into()));
        let words = run.said().1;
        assert!(words.contains(why), "{dir}: {words}");
    }
    assert_eq!(run.text(), "music_dirs = [\"~/Music\", \"~/Away/songs\"]\n");
}

#[test]
fn a_run_that_only_looks_writes_nothing() {
    let mut run = Run::new();
    run.files.writes = false;
    let state = run.start();
    assert_eq!((state.saved.clone(), state.folders), (Saved::default(), Some(vec![run.files.home.join("Music")])));
    run.edit(&state.saved, Change::ArtistPhotos(true));
    assert!(run.said().1.starts_with("Not saved"));
    run.finish();
    assert!(!run.files.config.exists());
    run.put("artist_photos = true\n");
    assert!(run.start().saved.artist_photos);
}

/// Nothing is made of the moment between: not other folders, and no word to the window.
#[test]
fn a_file_that_is_empty_for_a_moment_is_not_one_without_settings() {
    let mut run = Run::with("music_dirs = [\n");
    assert_eq!(run.start().folders, None);
    run.put("");
    std::thread::sleep(Duration::from_millis(150));
    run.put("music_dirs = [\"/a\"]\n");
    assert_eq!(run.until(|_| true).folders, Some(vec!["/a".into()]));
}

/// The window may not ask anything, or be gone already.
#[test]
fn the_files_are_looked_after_whether_or_not_somebody_asks() {
    let run = Run::with("theme = \"a\"\n");
    let (keeper, ..) = Keeper::open(run.files.clone());
    let (keeping, ends) = keeper.start(None);
    drop(ends.ask);
    run.put("theme = \"b\"\n");
    let SettingsEvent::File(state) = ends.heard.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!() };
    assert_eq!(state.saved.theme, "b");
    keeping.finish();
}

#[test]
fn every_theme_that_can_be_read_can_be_chosen() {
    let mut run = Run::with("");
    let names = |s: &FileState| s.themes.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    let state = run.start();
    assert_eq!(names(&state), ["glass"]);
    let glass = phlow_theme::builtin_glass().tokens;
    assert_eq!(state.themes[0].colours, [glass.surface_base, glass.text_primary, glass.accent]);
    fs::create_dir(&run.files.themes).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // By the name of the file: that is what stands in the config.
    let put = |name: &str, text: &str| fs::write(run.files.themes.join(name), text).unwrap();
    put("paper.toml", PAPER);
    let state = run.until(|s| s.themes.len() == 2);
    assert_eq!(names(&state), ["glass", "paper"]);
    assert_eq!(state.themes[1].colours[0].to_hex(), "#1E1E2E");
    for (name, text) in [("Neon.toml", PAPER), (".#neon.toml", PAPER), ("broken.toml", "[meta"), ("notes.txt", PAPER)] {
        put(name, text);
    }
    assert_eq!(names(&run.until(|s| s.themes.len() == 3)), ["glass", "Neon", "paper"]);
    fs::remove_file(run.files.themes.join("paper.toml")).unwrap();
    run.until(|s| names(s) == ["glass", "Neon"]);
    // One's own Glass is on in place of the one that is built in.
    put("glass.toml", PAPER);
    let state = run.until(|s| s.themes[0].colours[0].to_hex() == "#1E1E2E");
    assert_eq!(names(&state), ["glass", "Neon"]);
}

#[test]
fn the_theme_follows_its_file_and_its_name() {
    let mut run = Run::with("theme = \"mine\"\n");
    let (keeper, theme, wrong) = Keeper::open(run.files.clone());
    assert_eq!(theme.name, phlow_theme::builtin_glass().name);
    assert!(wrong.unwrap().message.contains("mine"));
    run.running = Some(keeper.start(None));
    let themes = run.running.as_ref().unwrap().1.themes.clone();
    let next = || themes.recv_timeout(Duration::from_secs(20)).expect("no theme came");
    // The folder and the file come while it runs.
    fs::create_dir(&run.files.themes).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mine = run.files.themes.join("mine.toml");
    fs::write(&mine, PAPER).unwrap();
    let saved = Instant::now();
    assert_eq!(next().unwrap().name, "Paper");
    assert!(saved.elapsed() < Duration::from_secs(1));
    // A mistake is said once, and the next good one counts again.
    fs::write(&mine, "[meta\nname=1").unwrap();
    let e = next().unwrap_err();
    assert_eq!((&e.file, e.line), (&mine, 1));
    fs::write(&mine, PAPER.replace("Paper", "Other")).unwrap();
    assert_eq!(next().unwrap().name, "Other");
    // Others are not looked at, and a file that is touched is the same.
    fs::write(run.files.themes.join("other.toml"), PAPER).unwrap();
    fs::write(&mine, PAPER.replace("Paper", "Other")).unwrap();
    assert!(themes.recv_timeout(Duration::from_millis(300)).is_err());
    // So is one that is empty for a moment, as an editor may leave it.
    fs::write(&mine, "").unwrap();
    assert!(themes.recv_timeout(Duration::from_millis(300)).is_err());
    run.put("theme = \"glass\"\n");
    assert_eq!(next().unwrap().name, phlow_theme::builtin_glass().name);
}
