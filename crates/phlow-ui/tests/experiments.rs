//! The experiments that are chosen, the switch, and where their panel stands.

use phlow_ui::experiments::{ListeningStyle, panel_layout};
use phlow_ui::layout::frame;
use phlow_ui::style_picture::tiles_height;
use phlow_ui::{Experiment, Experiments};

#[test]
fn nothing_is_tried_at_first() {
    let e = Experiments::default();
    assert!(!e.on && e.count() == 0 && Experiment::ALL.into_iter().all(|x| !e.active(x) && !e.chosen(x)));
}

#[test]
fn the_switch_keeps_the_choice() {
    let mut e = Experiments::default();
    assert!(!e.switch(true) && !e.on, "there is nothing to go to");
    e.toggle(Experiment::Playbar);
    e.toggle(Experiment::Queue);
    assert!(e.on, "what is chosen is seen");
    let chosen = e;
    assert!(e.switch(false) && !e.switch(false));
    assert!(Experiment::ALL.into_iter().all(|x| !e.active(x) && e.chosen(x) == chosen.chosen(x)));
    assert!(e.switch(true));
    assert_eq!(e, chosen);

    // Taking one out while the player is as it is does not switch it on.
    e.switch(false);
    e.toggle(Experiment::Queue);
    assert!(!e.on && e.count() == 1);
    e.toggle(Experiment::Search);
    assert!(e.on && e.active(Experiment::Search) && e.active(Experiment::Playbar) && !e.active(Experiment::Queue));
    for x in [Experiment::Search, Experiment::Playbar] {
        e.toggle(x);
    }
    assert_eq!(e, Experiments::default(), "without any it is as before");
}

#[test]
fn only_what_behaves_differently_is_told() {
    let two = Experiments::with([Experiment::Albums, Experiment::Help]);
    let mut off = two;
    off.switch(false);
    let told = |now: Experiments, before| now.changed(before).collect::<Vec<_>>();
    assert_eq!(told(two, Experiments::default()), [(Experiment::Albums, true), (Experiment::Help, true)]);
    assert_eq!(told(off, two), [(Experiment::Albums, false), (Experiment::Help, false)]);
    assert_eq!(told(off, Experiments::default()), []);
    let mut three = two;
    three.toggle(Experiment::Import);
    assert_eq!(told(three, two), [(Experiment::Import, true)]);
}

#[test]
fn names_are_read_back_and_say_what_is_wrong() {
    for e in Experiment::ALL {
        assert_eq!(Experiment::from_key(e.key()), Some(e));
        let (name, about) = e.words();
        // As wide as the panel has room for.
        assert!(name.chars().count() <= 24 && about.chars().count() <= 44, "{name}: {about}");
    }
    assert_eq!(Experiments::parse("all"), Ok(Experiments::with(Experiment::ALL)));
    assert_eq!(Experiments::parse("songs, playbar"), Ok(Experiments::with([Experiment::Playbar, Experiment::Songs])));
    assert_eq!(Experiments::parse(""), Ok(Experiments::default()));
    assert_eq!(Experiments::parse("songs,playbat"), Err("playbat".to_owned()));
}

#[test]
fn artwork_names_choose_a_single_listening_experiment() {
    for style in ListeningStyle::ALL {
        let mut choice = Experiments::parse(&format!("playbar,{}", style.key())).unwrap();
        assert_eq!(choice.count(), 2);
        assert!(choice.active(Experiment::Listening) && choice.active(Experiment::Playbar));
        assert_eq!(choice.listening_style, style);
        choice.switch(false);
        assert_eq!(choice.listening_style, style);
        assert!(!choice.active(Experiment::Listening));
    }
    let both = Experiments::parse("overtones,line-by-line").unwrap();
    assert_eq!(both.count(), 1);
    assert_eq!(both.listening_style, ListeningStyle::LineByLine);
    assert_eq!(Experiments::parse("listening").unwrap().listening_style, ListeningStyle::Sleeve);
    // As it was saved while there were two of it.
    assert_eq!(ListeningStyle::from_key("line-by-line-ridges"), Some(ListeningStyle::LineByLine));
}

#[test]
fn the_panel_is_whole_in_every_window() {
    for (w, h) in [(320.0, 400.0), (420.0, 880.0), (840.0, 1400.0), (1440.0, 960.0), (3840.0, 2160.0)] {
        let l = panel_layout(&frame(w, h), true);
        let p = l.panel;
        assert!(p.x >= 0.0 && p.x + p.w <= w && p.y + p.h <= h, "{w}x{h}: {p:?}");
        assert!(l.finish.y >= p.y && l.finish.y + l.finish.h <= l.switch.y);
        assert!(l.switch.y + l.switch.h <= l.rows.y && l.rows.y + l.rows.h <= l.foot.y);
        assert!((l.foot.y + l.foot.h - p.y - p.h).abs() < 0.01 && l.rows.h >= l.row);
        let all = Experiment::ALL.len() as f32 * l.row + tiles_height(l.rows.w, ListeningStyle::ALL.len());
        assert!(l.rows.h <= all && (h < 1000.0 || l.rows.h == all), "{w}x{h}: {:?}", l.rows);
        let peek = panel_layout(&frame(w, h), false);
        assert_eq!((peek.panel.x, peek.panel.y, peek.panel.w), (p.x, p.y, p.w));
        assert_eq!(peek.finish, peek.switch, "either of them shows by itself");
        assert!(peek.panel.h < 80.0 && peek.switch.y + peek.switch.h < peek.panel.y + peek.panel.h);
    }
}
