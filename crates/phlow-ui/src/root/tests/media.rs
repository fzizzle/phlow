//! Media keys and players on the bus. The engine has their commands already when
//! the window hears of them: it only has to know what they mean.

use super::songs::many;
use super::*;
use crate::state::View;
use phlow_audio::AudioCmd;

const SONG: QueueKey = QueueKey(2);

fn seek_to() -> AudioCmd {
    AudioCmd::SeekTo { key: SONG, ms: 500, final_seek: true }
}

impl App<'_> {
    /// A command comes from the bus, as the bridge delivers it.
    fn media(&mut self, cmd: AudioCmd) {
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::Media(cmd));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    fn explicit(&mut self) -> bool {
        self.read(|r| r.browse.explicit_playback())
    }
}

#[gpui::test]
fn a_media_key_before_there_is_a_song_leaves_the_opening_cue(cx: &mut TestAppContext) {
    let none = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start(cx, none, MotionPref::Full);
    let _ = app.sent();
    for cmd in [AudioCmd::Play, AudioCmd::Toggle, AudioCmd::Next, AudioCmd::Previous, AudioCmd::Pause, seek_to()] {
        app.media(cmd);
    }
    assert!(!app.explicit());
    assert_eq!(app.sent(), [""; 0]);
    app.adopt(library(&TITLES, 1, |_| None));
    assert_eq!(app.sent(), ["replace 3 from 1 false"], "the opening record is cued");
}

#[gpui::test]
fn a_media_key_that_plays_counts_as_the_users_own(cx: &mut TestAppContext) {
    for cmd in [AudioCmd::Play, AudioCmd::Toggle, AudioCmd::Next, AudioCmd::Previous] {
        let mut app = open(cx, library(&TITLES, 1, |_| None));
        app.plays_album("Alpha");
        app.heard(AudioEvent::Error { key: SONG, message: "no such file".into() });
        assert!(!app.explicit() && app.read(|r| r.player.fault().is_some()));
        app.media(cmd.clone());
        assert!(app.explicit(), "{cmd:?}");
        assert!(app.read(|r| r.player.fault().is_none()), "{cmd:?} tries again");
        assert_eq!(app.sent(), [""; 0], "{cmd:?} is not sent twice");
    }
}

#[gpui::test]
fn a_media_pause_is_no_play_and_a_media_seek_is_one(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.media(AudioCmd::Pause);
    assert!(!app.explicit());
    app.media(seek_to());
    assert!(app.explicit());
    assert_eq!(app.sent(), [""; 0]);
}

/// Songs that are being lined up when a key is pressed are out of date, as they
/// are after a press in the window. A seek says nothing about what plays.
#[gpui::test]
fn a_media_key_wins_over_songs_that_are_being_lined_up(cx: &mut TestAppContext) {
    let mut app = open(cx, many(20, 1));
    app.plays_album("A03");
    app.tap("3");
    assert_eq!(app.view(), View::Songs);
    let mut queues = |cmd: AudioCmd| {
        app.root.update(app.cx, |r, cx| {
            r.play_songs(1, cx);
            r.inbox.lock().unwrap().push(UiEvent::Media(cmd));
            r.drain(cx);
        });
        app.cx.run_until_parked();
        app.sent().iter().filter(|s| s.starts_with("replace")).count()
    };
    for cmd in [AudioCmd::Pause, AudioCmd::Play, AudioCmd::Toggle, AudioCmd::Next, AudioCmd::Previous] {
        assert_eq!(queues(cmd.clone()), 0, "{cmd:?}");
    }
    assert_eq!(queues(seek_to()), 1);
}
