//! Where Tab goes: the header, the content, the index and the deck, in that
//! order, in every view and on every sheet. That each stop shows that it has the
//! keyboard is looked at in the window itself, with `--pose tour:POSE`.

use super::*;
use crate::state::{SavedView, View};

impl App<'_> {
    /// Every key that has a meaning without music does what it does.
    pub(super) fn keys_are_heard(&mut self) {
        let view = self.view();
        self.tap("?");
        self.frame();
        assert!(self.read(|r| r.browse.help_open), "{view:?}: the sheet of keys");
        self.tap("escape");
        self.frame();
        assert!(!self.read(|r| r.browse.help_open), "{view:?}: Esc");
        self.tap("/");
        self.frame();
        assert!(self.read(|r| r.searching()), "{view:?}: search");
        self.tap("escape");
        self.frame();
        assert!(!self.read(|r| r.searching()), "{view:?}: Esc from search");
        let focused = |app: &mut Self| app.cx.update(|window, cx| window.focused(cx));
        let before = focused(self);
        self.tap("tab");
        assert!(focused(self) != before, "{view:?}: Tab");
    }

    /// Every stop from the first one of the header on, or of a sheet.
    pub(super) fn stops(&mut self, first: &str) -> Vec<String> {
        self.cx.update(|window, _| window.activate_window());
        let (w, h) = self.read(|r| r.last_size);
        let mut all: Vec<String> = Vec::new();
        for _ in 0..80 {
            self.tap("tab");
            let root = self.root.clone();
            let (name, _) = self.cx.update(|window, cx| root.read(cx).stop(&frame(w, h), window));
            if all.first() == Some(&name) {
                // Back goes the same way.
                let mut back = vec![name];
                for _ in 1..all.len() {
                    self.tap("shift-tab");
                    let root = self.root.clone();
                    back.push(self.cx.update(|window, cx| root.read(cx).stop(&frame(w, h), window)).0);
                }
                back[1..].reverse();
                assert_eq!(back, all);
                return all;
            }
            if !all.is_empty() || name == first {
                all.push(name);
            }
        }
        panic!("Tab never comes round: {all:?}");
    }

    fn at_size(&mut self, w: f32, h: f32) {
        self.cx.simulate_resize(size(px(w), px(h)));
        self.frame();
    }
}

const HEADER: &str = "Header(Albums) Header(Artists) Header(Songs) Header(Search) Header(Keyboard) Header(Settings)";
const DECK: &str = "Deck(Title) Deck(Artist) Deck(Previous) Deck(Play) Deck(Next) Deck(Seek) Deck(Queue) Deck(Expand)";
const WIDE_DECK: &str = "Deck(Title) Deck(Artist) Deck(Album) Deck(Previous) Deck(Play) Deck(Next) Deck(Seek) \
                         Deck(Speaker) Deck(Volume) Deck(Queue) Deck(Expand)";

fn named(parts: &[&str]) -> Vec<String> {
    parts.iter().flat_map(|p| p.split_whitespace()).map(String::from).collect()
}

#[gpui::test]
fn tab_goes_from_the_header_over_the_content_and_the_index_to_the_deck(cx: &mut TestAppContext) {
    let albums: Vec<_> = TITLES.iter().zip(TITLES.iter().rev()).map(|(t, a)| (*t, *a, 3)).collect();
    let mut app = open(cx, records(&albums, 1));
    app.plays_album("Alpha");
    let back = "Header(Back)";
    let sorts = "Sort(Title) Sort(Artist) Sort(Album) Sort(Year) Sort(Duration)";
    for (size, deck) in [((840.0, 1400.0), DECK), ((1600.0, 1000.0), WIDE_DECK)] {
        app.at_size(size.0, size.1);
        app.tap("1");
        assert_eq!(app.stops("Header(Albums)"), named(&[HEADER, "Covers Artist Append AlbumSongs Strip Letters", deck]));
        app.tap("2");
        assert_eq!(app.stops("Header(Albums)"), named(&[HEADER, "Names Letters", deck]));
        app.tap("3");
        assert_eq!(app.stops("Header(Albums)"), named(&[HEADER, sorts, "Songs", deck]));
        // One artist's records: Back stands first.
        app.tap("2");
        app.tap("enter");
        app.settle();
        assert_eq!(app.stops(back)[..7], named(&[back, HEADER]));
        app.tap("escape");
        app.tap("escape");
    }
}

#[gpui::test]
fn the_volume_over_the_queue_comes_before_the_queue(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.tap("f");
    assert_eq!(app.stops("Deck(Speaker)"), named(&["Deck(Speaker) Deck(Volume) Queue", DECK]));
    app.at_size(1600.0, 1000.0);
    assert_eq!(app.stops("Queue"), named(&["Queue", WIDE_DECK]));
    app.tap("escape");
    app.at_size(840.0, 1400.0);
    app.tap("q");
    assert_eq!(app.stops("Deck(Speaker)"), named(&["Deck(Speaker) Deck(Volume) CloseQueue Queue"]));
}

#[gpui::test]
fn the_search_field_shows_that_tab_led_to_it(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.tap("/");
    let ringed = |app: &mut App| app.read(|r| r.search.tabbed);
    assert!(!ringed(&mut app), "it has its caret");
    assert_eq!(app.stops("CloseSearch"), named(&["CloseSearch SearchField"]));
    let field = app.read(|r| r.search.focus.clone());
    let close = app.read(|r| r.handle(Tip::CloseSearch));
    let on = |app: &mut App, h: &gpui::FocusHandle| app.cx.update(|window, _| h.is_focused(window));
    // Round once and one stop back.
    assert!(on(&mut app, &field) && ringed(&mut app));
    app.tap("tab");
    assert!(on(&mut app, &close) && !ringed(&mut app));
    app.tap("shift-tab");
    assert!(on(&mut app, &field) && ringed(&mut app));
    app.cx.simulate_input("a");
    assert!(!ringed(&mut app), "whoever types looks at the words");
}

#[gpui::test]
fn the_keyboard_works_before_there_is_music(cx: &mut TestAppContext) {
    let mut app = open(cx, Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 1)));
    app.frame();
    app.keys_are_heard();
    for (key, view) in [("3", View::Songs), ("2", View::Artists), ("1", View::Albums { scope: None }), ("3", View::Songs)] {
        app.tap(key);
        app.frame();
        assert_eq!(app.view(), view);
        app.keys_are_heard();
    }
    // The list that comes has the keyboard, with nothing pressed for it.
    app.adopt(records(&TITLES.map(|t| (t, "Tester", 1)), 2));
    app.frame();
    let row = app.read(|r| r.browse.songs.selected_row());
    app.tap("down");
    assert!(app.read(|r| r.browse.songs.selected_row()) != row);
    app.tap("1");
    app.settle();
    app.tap("right");
    app.settle();
    assert!(app.on_covers());
}

#[gpui::test]
fn the_keyboard_works_in_a_remembered_list_before_there_is_music(cx: &mut TestAppContext) {
    for view in [SavedView::Artists, SavedView::Songs] {
        let mut app = start_again(cx, SavedBrowse { view, album_id: None, artist_id: None });
        app.frame();
        app.keys_are_heard();
    }
}
