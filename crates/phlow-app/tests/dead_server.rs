//! The settings while a music folder is on a server that does not answer. The calls
//! into the system are caught on their way, which only Linux makes this easy.
#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::ffi::{CStr, c_char, c_void};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use phlow_app::keeper::{Files, Keeper};
use phlow_ui::MotionPref;
use phlow_ui::settings::{Change, SettingsCmd, SettingsEvent, Spot};

/// While it is set, nothing under a folder called `nas` answers.
static HANGS: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn next(name: &CStr) -> *mut c_void {
    let next = unsafe { dlsym(-1isize as *mut c_void, name.as_ptr()) };
    assert!(!next.is_null());
    next
}

fn hang(path: *const c_char) {
    let of_nas = !path.is_null() && unsafe { CStr::from_ptr(path) }.to_bytes().windows(4).any(|w| w == b"/nas");
    while of_nas && HANGS.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Under this name the standard library follows links.
#[unsafe(no_mangle)]
unsafe extern "C" fn realpath(path: *const c_char, out: *mut c_char) -> *mut c_char {
    hang(path);
    let real: unsafe extern "C" fn(*const c_char, *mut c_char) -> *mut c_char =
        unsafe { std::mem::transmute(next(c"realpath")) };
    unsafe { real(path, out) }
}

/// Under this name it opens a folder.
#[unsafe(no_mangle)]
unsafe extern "C" fn opendir(path: *const c_char) -> *mut c_void {
    hang(path);
    let real: unsafe extern "C" fn(*const c_char) -> *mut c_void = unsafe { std::mem::transmute(next(c"opendir")) };
    unsafe { real(path) }
}

#[test]
fn a_dead_server_holds_up_no_setting() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let cfg = home.join(".config/phlow");
    fs::create_dir_all(&cfg).unwrap();
    let config = cfg.join("config.toml");
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    for name in ["nas/inner", "b"] {
        fs::create_dir_all(at(name)).unwrap();
    }
    fs::write(&config, format!("music_dirs = [\"{}\"]\n", at("nas"))).unwrap();
    let files = Files { config: config.clone(), themes: cfg.join("themes"), home, library: dir.path().join("library"), writes: true };
    let (keeper, ..) = Keeper::open(files);
    let mut seen = keeper.state().saved.clone();
    let (keeping, ends) = keeper.start(None);
    HANGS.store(true, Ordering::SeqCst);
    let edit = |id, seen: &_, change| ends.ask.send(SettingsCmd::Edit { id, seen: Clone::clone(seen), change }).unwrap();
    let t = Instant::now();
    edit(1, &seen, Change::AddFolder(at("b")));
    edit(2, &seen, Change::Motion(MotionPref::Reduced));
    loop {
        match ends.heard.recv_timeout(Duration::from_secs(8)).expect("the settings wait for the server") {
            SettingsEvent::File(state) if state.answers == 2 => {
                seen = state.saved;
                break;
            }
            SettingsEvent::File(_) => {}
            said => panic!("{said:?}"),
        }
    }
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    assert_eq!((seen.folders.clone(), seen.motion), (vec![at("nas"), at("b")], MotionPref::Reduced));
    // What is there by its name is known without the server. One that is on it is not added.
    edit(3, &seen, Change::AddFolder(at("nas/inner")));
    let words = loop {
        if let SettingsEvent::Said { at: Spot::Folders, words, .. } = ends.heard.recv_timeout(Duration::from_secs(8)).unwrap() {
            break words;
        }
    };
    assert!(words.contains("does not answer"), "{words}");
    // The end waits for none of them, and what was asked for last is stored.
    fs::create_dir(at("c")).unwrap();
    edit(4, &seen, Change::AddFolder(at("nas/inner")));
    edit(5, &seen, Change::AddFolder(at("nas/inner")));
    edit(6, &seen, Change::AddFolder(at("c")));
    edit(7, &seen, Change::Motion(MotionPref::Full));
    let t = Instant::now();
    keeping.finish();
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains(&at("b")) && text.contains(&at("c")) && text.contains("full") && !text.contains("inner"), "{text}");
    HANGS.store(false, Ordering::SeqCst);
}
