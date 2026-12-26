//! The configuration file as text, and the command-line flags. No test touches
//! ~/.config.

use std::path::{Path, PathBuf};

use phlow_app::args::parse_args;
use phlow_app::config::{Folders, expand, read, template, written};
use phlow_app::document;
use phlow_ui::MotionPref;
use phlow_ui::settings::{Change, Saved};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn good(text: &str) -> Saved {
    let read = read(text, &Saved::default());
    assert!(read.problems.is_empty(), "{text}\n{:?}", read.problems);
    read.saved
}

fn edit(text: &str, change: &Change) -> Result<String, String> {
    document::edit(text, change, &Saved::default())
}

fn add(dir: &str) -> Change {
    Change::AddFolder(dir.into())
}

fn remove(dir: &str) -> Change {
    Change::RemoveFolder(dir.into())
}

#[test]
fn a_new_file_says_what_it_was_made_with() {
    assert_eq!(good(&template(&Saved::default(), true)), Saved::default());
    assert_eq!(good(""), Saved::default());
    let mine = Saved {
        folders: vec!["~/Audio \"old\"".into(), "/mnt/nas\\x".into()],
        theme: "paper".into(),
        motion: MotionPref::Reduced,
        artist_photos: true,
    };
    assert_eq!(good(&template(&mine, true)), mine);
    // Where nobody knows the folders it says nothing about them.
    let read = read(&template(&mine, false), &Saved::default());
    assert_eq!((read.folders, read.saved), (Folders::NotNamed, Saved { folders: vec!["~/Music".into()], ..mine }));
}

#[test]
fn home_is_short_in_the_file_and_long_in_use() {
    let home = Path::new("/home/me");
    assert_eq!(expand("~//Audio", home), PathBuf::from("/home/me/Audio"));
    for (short, long) in [("~", "/home/me"), ("~/Audio", "/home/me/Audio"), ("/mnt/nas", "/mnt/nas")] {
        assert_eq!(expand(short, home), PathBuf::from(long));
        assert_eq!(written(Path::new(long), home).as_deref(), Some(short));
    }
    // Not in it, though it begins the same.
    assert_eq!(written(Path::new("/home/mel"), home).as_deref(), Some("/home/mel"));
}

#[test]
fn a_mistake_keeps_what_was_there_and_says_where_it_is() {
    let before = Saved {
        folders: vec!["/mine".into()],
        theme: "paper".into(),
        motion: MotionPref::Full,
        artist_photos: true,
    };
    let broken = read("theme = \"glass\"\nartist_photos = fals\n", &before);
    assert_eq!(broken.saved, before);
    assert_eq!(broken.folders, Folders::Unclear);
    assert_eq!(broken.problems.len(), 1);
    assert_eq!(broken.problems[0].at.unwrap().0, 2);
    assert!(!broken.problems[0].words.contains('\n'));

    // One wrong value is one problem, and the others count.
    let text = "motion = \"sideways\"\nphotos = 1\n  artist_photos = \"yes\"\ntheme = 4\n";
    let read = read(text, &before);
    // It does not name the folders, so they are those from before.
    assert_eq!((read.folders, read.saved), (Folders::NotNamed, before.clone()));
    let at: Vec<_> = read.problems.iter().map(|p| p.at.unwrap()).collect();
    assert_eq!(at, [(4, 9), (1, 10), (3, 19)]);
    assert!(read.problems[1].to_string().starts_with("config.toml, line 1, column 10: motion must be"));
    assert_eq!(read.problems[2].to_string(), "config.toml, line 3, column 19: artist_photos must be true or false");

    // Folders that are not known are not the usual ones.
    for text in ["music_dirs = \"~/Music\"", "music_dirs = [1]", "music_dirs = [\"Music\"]", "music_dirs = [\"\"]"] {
        let read = phlow_app::config::read(text, &before);
        assert!(read.folders == Folders::Unclear && read.problems.len() == 1, "{text}");
        assert_eq!(read.saved.folders, before.folders);
    }
    let none = phlow_app::config::read("music_dirs = []", &before);
    assert!(none.folders == Folders::Named && none.saved.folders.is_empty());
}

#[test]
fn one_value_changes_and_no_other_character() {
    let text = "\u{feff}# mine\r\n\r\n  artist_photos   =  false # or true\r\nmotion='full'\r\ntheme = '''paper'''\r\n\r\n[songs]\r\nartist_photos = 1\r\n";
    let photos = edit(text, &Change::ArtistPhotos(true)).unwrap();
    assert_eq!(photos, text.replace("false", "true"));
    let motion = edit(&photos, &Change::Motion(MotionPref::System)).unwrap();
    assert_eq!(motion, photos.replace("'full'", "\"system\""));
    let theme = edit(&motion, &Change::Theme("glass".into())).unwrap();
    assert_eq!(theme, motion.replace("'''paper'''", "\"glass\""));
    // What is there already is not written again.
    assert_eq!(edit(text, &Change::Theme("paper".into())).unwrap(), text);
    assert_eq!(edit(text, &add("~/Music")).unwrap(), text);
}

#[test]
fn a_new_key_goes_behind_the_others_and_before_the_tables() {
    for (text, want) in [
        ("", "artist_photos = true\n"),
        ("theme = \"glass\"", "theme = \"glass\"\nartist_photos = true\n"),
        ("theme = \"glass\"\r\n", "theme = \"glass\"\r\nartist_photos = true\r\n"),
        ("theme = \"glass\"\n# the end\n", "theme = \"glass\"\n# the end\n\nartist_photos = true\n"),
        (
            "theme = \"glass\"\n\n# About songs.\n# More.\n[songs]\nbpm = 1\n",
            "theme = \"glass\"\n\nartist_photos = true\n\n# About songs.\n# More.\n[songs]\nbpm = 1\n",
        ),
        ("a.b = [\n[1],\n]\n[[x]]\n", "a.b = [\n[1],\n]\nartist_photos = true\n\n[[x]]\n"),
        ("[a.b]\nc = 1\n[a]\nd = 1\n", "artist_photos = true\n\n[a.b]\nc = 1\n[a]\nd = 1\n"),
    ] {
        assert_eq!(edit(text, &Change::ArtistPhotos(true)).unwrap(), want);
    }
    // The folders in use are meant where none is named, so they stay.
    let used = Saved { folders: vec!["/a".into(), "/b".into()], ..Saved::default() };
    let with = |change| document::edit("artist_photos = true\n", &change, &used).unwrap();
    assert_eq!(with(add("/nas")), "artist_photos = true\nmusic_dirs = [\"/a\", \"/b\", \"/nas\"]\n");
    assert_eq!(with(remove("/a")), "artist_photos = true\nmusic_dirs = [\"/b\"]\n");
    assert_eq!(with(Change::ArtistPhotos(false)), "artist_photos = false\n");
    assert_eq!(edit("", &add("/nas")).unwrap(), "music_dirs = [\"~/Music\", \"/nas\"]\n");
    assert_eq!(edit("", &remove("~/Music")).unwrap(), "music_dirs = []\n");
}

#[test]
fn a_folder_comes_in_the_way_the_list_is_written() {
    for (list, want) in [
        ("[]", r#"["/new"]"#),
        ("[ \"/a\" ]", r#"[ "/a", "/new" ]"#),
        (r#"["/a",]"#, r#"["/a", "/new",]"#),
        ("[\n    # none yet\n]", "[\n    # none yet\n    \"/new\",\n]"),
        (
            "[\n  \"/a\", # one, two\n  # \"/b\",\n]",
            "[\n  \"/a\", # one, two\n  \"/new\",\n  # \"/b\",\n]",
        ),
        ("[\n  \"/a\" # one, two\n]", "[\n  \"/a\", # one, two\n  \"/new\"\n]"),
        ("[\n  \"/a\",\n  \"/b\"]", "[\n  \"/a\",\n  \"/b\", \"/new\"]"),
    ] {
        let text = format!("music_dirs = {list} # my music\nartist_photos = true\n");
        let want = format!("music_dirs = {want} # my music\nartist_photos = true\n");
        assert_eq!(edit(&text, &add("/new")).unwrap(), want);
    }
}

#[test]
fn a_folder_goes_and_the_comments_stay() {
    for (list, want) in [
        (r#"["/x"]"#, "[]"),
        (r#"["/x", "/a"]"#, r#"["/a"]"#),
        (r#"["/a", "/x"]"#, r#"["/a"]"#),
        (r#"["/a", "/x", "/b"]"#, r#"["/a", "/b"]"#),
        (r#"["/x", "/a", "/x"]"#, r#"["/a"]"#),
        (r#"["/x", "/x"]"#, "[]"),
        ("[\n  \"/a\",\n  \"/x\",\n]", "[\n  \"/a\",\n]"),
        ("[\n  \"/a\",\n  \"/x\"\n]", "[\n  \"/a\",\n]"),
        ("[\n  \"/x\", # the old drive\n  \"/a\",\n]", "[\n  # the old drive\n  \"/a\",\n]"),
        ("[\n  # good ones\n  '/x',\n  \"/a\",\n]", "[\n  # good ones\n  \"/a\",\n]"),
    ] {
        for nl in ["\n", "\r\n"] {
            let text = format!("music_dirs = {list} # my music\nartist_photos = true\n").replace('\n', nl);
            let want = format!("music_dirs = {want} # my music\nartist_photos = true\n").replace('\n', nl);
            let got = edit(&text, &remove("/x"));
            assert_eq!(got.as_deref(), Ok(want.as_str()), "{text}");
        }
    }
}

#[test]
fn a_comment_is_never_lost() {
    let odd = "music_dirs = [\n    \"/x\" # the old drive\n  , \"/a\"\n]\n";
    assert!(edit(odd, &remove("/x")).unwrap_err().contains("unusual"));
    assert!(edit(odd, &remove("/a")).unwrap().contains("# the old drive"));
    // What only looks like one is none, and what comes after it is seen.
    let text = "a = \"\\\"# no\"\nb = '# no\\'\nc = \"\"\"\n# no \\\"\"\"\"\"\nd = '''# ''no'''''\n";
    let text = format!("{text}music_dirs = [\"/#x\" # yes\n, \"/a\"]\n");
    assert!(edit(&text, &remove("/#x")).is_err());
    let gone = edit(&text, &remove("/a")).unwrap();
    assert!(gone.starts_with(&text[..text.find("music").unwrap()]) && gone.contains("# yes"), "{gone}");
}

#[test]
fn a_file_with_a_mistake_is_not_changed() {
    let said = edit("artist_photos = true\nmotion = \"sideways\"\n", &Change::ArtistPhotos(false)).unwrap_err();
    assert!(said.contains("line 2"), "{said}");
    assert!(edit("artist_photos = \n", &Change::Theme("paper".into())).is_err());
}

/// Files of other builds have settings that this one does not know.
#[test]
fn what_this_version_does_not_know_survives_every_change() {
    let text = "# mine, and only mine\ncolour_strength = 7_0 # loud\nflat = true\n\n  listening_light = 'grooves'\t# as is\n\
        music_dirs = [\n  \"/a\", # the old drive\n  \"/b\",\n]\ntheme = \"paper\"\nmotion = \"full\"\n\
        artist_photos = false # not yet\nfuture = { a = [1, 2,], b = 1979-05-27 }\n\n# About columns.\n[songs]\nmotion = \"x\"\n";
    for (change, old, new) in [
        (Change::Theme("mine \"2\"".into()), "theme = \"paper\"", "theme = 'mine \"2\"'"),
        (Change::Motion(MotionPref::Reduced), "\"full\"", "\"reduced\""),
        (Change::ArtistPhotos(true), "false # not yet", "true # not yet"),
        (add("/new"), "  \"/b\",\n", "  \"/b\",\n  \"/new\",\n"),
        (remove("/a"), "  \"/a\", # the", "  # the"),
    ] {
        let want = text.replace(old, new);
        assert_ne!(want, text);
        assert_eq!(edit(text, &change).as_deref(), Ok(want.as_str()), "{change:?}");
    }
    assert_eq!(good(text).theme, "paper");
}

#[test]
fn flags_override_and_mute_comes_from_either_source() {
    let a = parse_args(
        args(&[
            "--mute", "--library", "/a", "--library", "/b", "--data", "/d", "--width", "840", "--height", "1400",
            "--pose", "rest", "--bench", "--seconds", "300",
        ]),
        false,
    )
    .unwrap();
    assert!(a.mute && a.bench);
    assert_eq!(a.library, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
    assert_eq!(a.data, Some(PathBuf::from("/d")));
    assert_eq!((a.width, a.height), (Some(840.0), Some(1400.0)));
    assert_eq!(a.pose.as_deref(), Some("rest"));
    assert!(parse_args(args(&[]), true).unwrap().mute, "PHLOW_MUTE=1");
    assert!(!parse_args(args(&[]), false).unwrap().mute);
    assert!(parse_args(args(&["--width", "wide"]), false).is_err());
    assert_eq!(a.seconds, Some(300.0));
    assert!(parse_args(args(&["--seconds", "0"]), false).is_err());
    assert!(parse_args(args(&["--library"]), false).is_err());
    assert!(parse_args(args(&["--loud"]), false).is_err());
}

#[test]
fn experiments_are_named_or_all() {
    use phlow_ui::{Experiment, Experiments};
    let parse = |v: &str| parse_args(args(&["--experiments", v]), false);
    assert_eq!(parse_args(args(&[]), false).unwrap().experiments, None, "those of the last run");
    assert_eq!(parse("all").unwrap().experiments, Some(Experiments::with(Experiment::ALL)));
    assert_eq!(parse("playbar,queue").unwrap().experiments, Some(Experiments::with([Experiment::Playbar, Experiment::Queue])));
    assert!(parse("teleport").unwrap_err().contains("teleport"));
    assert!(parse_args(args(&["--experiments"]), false).is_err());
}

#[test]
fn the_finish_of_a_run_can_be_said() {
    use phlow_ui::Finish;
    let parse = |v: &[&str]| parse_args(args(v), false);
    assert_eq!(parse(&[]).unwrap().finish, None, "that of the last run");
    assert_eq!(parse(&["--finish", "flat"]).unwrap().finish, Some(Finish::Flat));
    assert_eq!(parse(&["--finish", "glass"]).unwrap().finish, Some(Finish::Glass));
    assert!(parse(&["--finish", "velvet"]).unwrap_err().contains("velvet"));
    assert!(parse(&["--finish"]).is_err());
}

#[test]
fn a_folder_that_stands_there_twice_goes_twice() {
    for (before, after) in [
        // Behind the list are letters of more than one byte.
        ("music_dirs = [\n    \"/x\",\n    \"/x\",\n]\n#éééééééé\n", "music_dirs = [\n]\n#éééééééé\n"),
        ("music_dirs = [\n    \"/x\",\n    \"/x\",\n]\n#-éééééééé\n", "music_dirs = [\n]\n#-éééééééé\n"),
        ("music_dirs = [\"/a\", \"/x\", \"/x\"] # ü, ü\n", "music_dirs = [\"/a\"] # ü, ü\n"),
        ("music_dirs = [\"/x\", \"/x\", \"/a\"] # ü, ü\n", "music_dirs = [\"/a\"] # ü, ü\n"),
        ("music_dirs = [\"/x\", \"/a\", \"/x\",] # ü, ü\n", "music_dirs = [\"/a\", ] # ü, ü\n"),
        ("music_dirs = [\n  \"/x\", # é\n  \"/x\" # ö\n]\n", "music_dirs = [\n  # é\n  # ö\n]\n"),
    ] {
        assert_eq!(edit(before, &remove("/x")).as_deref(), Ok(after), "{before}");
    }
}
