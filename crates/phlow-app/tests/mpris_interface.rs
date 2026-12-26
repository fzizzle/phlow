#![cfg(target_os = "linux")]

//! What the bus says the two interfaces are, against the MPRIS 2.2 specification.
use crate::common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::*;
use crossbeam_channel::unbounded;
use phlow_app::mpris::spawn_mpris_handle;

/// One line for each member: what it is, its name, its types and, for a property, its access. An
/// argument is `in` or `out`. A property that says nothing of its changes is marked.
const ROOT: &[&str] = &[
    "method Quit",
    "method Raise",
    "property CanQuit b read",
    "property CanRaise b read",
    "property CanSetFullscreen b read",
    "property DesktopEntry s read",
    "property Fullscreen b readwrite",
    "property HasTrackList b read",
    "property Identity s read",
    "property SupportedMimeTypes as read",
    "property SupportedUriSchemes as read",
];

const PLAYER: &[&str] = &[
    "method Next",
    "method OpenUri in:s",
    "method Pause",
    "method Play",
    "method PlayPause",
    "method Previous",
    "method Seek in:x",
    "method SetPosition in:o in:x",
    "method Stop",
    "property CanControl b read EmitsChangedSignal=false",
    "property CanGoNext b read",
    "property CanGoPrevious b read",
    "property CanPause b read",
    "property CanPlay b read",
    "property CanSeek b read",
    "property LoopStatus s readwrite",
    "property MaximumRate d read",
    "property Metadata a{sv} read",
    "property MinimumRate d read",
    "property PlaybackStatus s read",
    "property Position x read EmitsChangedSignal=false",
    "property Rate d readwrite",
    "property Shuffle b readwrite",
    "property Volume d readwrite",
    "signal Seeked x",
];

/// The members of `interface` in `xml`, as the lists above have them.
fn members(xml: &str, interface: &str) -> BTreeSet<String> {
    let start = xml.find(&format!("<interface name=\"{interface}\"")).expect("the interface is there");
    let body = &xml[start..start + xml[start..].find("</interface>").unwrap()];
    let attr = |tag: &str, name: &str| {
        let from = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[from..from + tag[from..].find('"')?].to_owned())
    };
    let mut all: Vec<String> = Vec::new();
    for tag in body.split('<').skip(2).filter(|t| !t.starts_with(['/', '!'])) {
        let get = |name: &str| attr(tag, name).unwrap_or_else(|| panic!("no {name} in <{tag}"));
        match tag.split([' ', '/', '>']).next().unwrap() {
            "property" => all.push(format!("property {} {} {}", get("name"), get("type"), get("access"))),
            "arg" => {
                let way = attr(tag, "direction").map_or_else(String::new, |d| format!("{d}:"));
                let line = all.last_mut().unwrap();
                *line += &format!(" {way}{}", get("type"));
            }
            "annotation" => {
                let name = get("name").rsplit('.').next().unwrap().to_owned();
                let line = all.last_mut().unwrap();
                *line += &format!(" {name}={}", get("value"));
            }
            member @ ("method" | "signal") => all.push(format!("{member} {}", get("name"))),
            other => panic!("<{other}> is not expected"),
        }
    }
    all.into_iter().collect()
}

#[test]
fn the_interfaces_are_those_of_the_specification() {
    isolated("the_interfaces_are_those_of_the_specification", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let audio = spawn_null_audio();
        let snap = phlow_ui::empty_shared_snapshot();
        let mpris = spawn_mpris_handle(audio, snap, dir.path().to_path_buf(), unbounded().0).unwrap();
        let name = mpris.bus_name(Duration::from_secs(5)).unwrap();
        let xml: String = futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let path = "/org/mpris/MediaPlayer2";
            let asks = Some("org.freedesktop.DBus.Introspectable");
            conn.call_method(Some(name.as_str()), path, asks, "Introspect", &()).await.unwrap().body().deserialize().unwrap()
        });
        for (interface, expected) in [("org.mpris.MediaPlayer2", ROOT), ("org.mpris.MediaPlayer2.Player", PLAYER)] {
            let expected: BTreeSet<String> = expected.iter().map(|s| s.to_string()).collect();
            let found = members(&xml, interface);
            let only = |a: &BTreeSet<String>, b: &BTreeSet<String>| a.difference(b).cloned().collect::<Vec<_>>();
            assert_eq!((only(&found, &expected), only(&expected, &found)), (vec![], vec![]), "{interface}: has, lacks");
        }
        mpris.stop();
    });
}
