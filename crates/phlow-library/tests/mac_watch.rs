//! What FSEvents says of rights, owners and pictures of artists, with real files on a Mac.
#![cfg(target_os = "macos")]

mod common;

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use phlow_library::engine::spawn;
use phlow_library::{LibraryCmd, LibraryConfig, LibraryEvent};

/// The scans that end until nothing is heard for a while, and what else was said.
fn scans(heard: &Receiver<LibraryEvent>) -> (usize, Vec<String>) {
    let (mut scans, mut said) = (0, Vec::new());
    let end = Instant::now() + Duration::from_secs(12);
    while let Ok(event) = heard.recv_deadline(end.min(Instant::now() + Duration::from_millis(1500))) {
        match event {
            LibraryEvent::ScanFinished(report) => {
                scans += 1;
                said.push(format!("{report:?}"));
            }
            LibraryEvent::Snapshot(s) => said.push(format!("{} songs", s.tracks.len())),
            _ => {}
        }
    }
    assert!(Instant::now() < end, "it never comes to rest: {said:?}");
    (scans, said)
}

fn run(program: &str, args: &[&str], path: &Path) {
    assert!(Command::new(program).args(args).arg(path).status().unwrap().success(), "{program} {args:?}");
}

#[test]
fn rights_groups_and_pictures_of_artists_start_a_scan() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    let artist = lib.join("Artist");
    std::fs::create_dir_all(artist.join("Record")).unwrap();
    // A file for each step: FSEvents gives what it lately said of a file once more with the next.
    let song = |n: u32| artist.join(format!("Record/{n:02}.mp3"));
    for n in 1..=4 {
        std::fs::copy(common::fixture_path("Élan/Café/01.mp3"), song(n)).unwrap();
    }
    let (picture, old) = (artist.join("artist.jpg"), artist.join("artist.png"));
    std::fs::write(&old, []).unwrap();
    run("chmod", &["000"], &song(2));
    if let Some(s) = std::env::var_os("PHLOW_WATCH_AGE") {
        std::thread::sleep(Duration::from_secs(s.to_str().unwrap().parse().unwrap()));
    }

    let (engine, heard) = spawn(LibraryConfig { data_dir: dir.path().join("data"), roots: vec![lib.clone()] });
    println!("start: {:?}", scans(&heard));
    let steps: [(&str, &[&str], &Path); 8] = [
        ("xattr", &["-w", "phlow.test", "1"], &song(4)),
        ("chmod", &["000"], &song(1)),
        ("chmod", &["644"], &song(1)),
        ("chmod", &["644"], &song(2)),
        ("chgrp", &["everyone"], &song(3)),
        ("touch", &[], &picture),
        ("touch", &[], &old),
        ("rm", &[], &picture),
    ];
    let mut silent = Vec::new();
    for (program, args, path) in steps {
        run(program, args, path);
        let (count, said) = scans(&heard);
        println!("{program} {args:?} {}: {count} scans, {said:?}", path.file_name().unwrap().display());
        if count == 0 && program != "xattr" {
            silent.push(format!("{program} {args:?}"));
        }
    }
    assert!(silent.is_empty(), "no scan after {silent:?}");
    engine.send(LibraryCmd::Shutdown);
}
