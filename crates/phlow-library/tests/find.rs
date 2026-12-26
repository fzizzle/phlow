//! The forgiving search on a small library with the names people get wrong.

use std::path::Path;

use phlow_library::{
    AlbumId, ArtistId, AudioFormat, LibraryCmd, LibraryConfig, LibraryEvent, RawAlbum, RawArtist, RawTrack, SearchStamp, Snapshot, TrackId, What, find, synthetic,
};

/// Records as (title, artist, year, genre, songs).
type Shelf = [(&'static str, &'static str, i32, &'static str, &'static [&'static str])];

const SHELF: &Shelf = &[
    ("A Night at the Opera", "Queen", 1975, "Rock", &["Bohemian Rhapsody", "Love of My Life", "'39"]),
    ("Rarities", "Queen", 1991, "Rock", &["Bohemian Rhapsody (Alternate Mix)", "Bohemian Rhapsody"]),
    ("Jazz", "Queen", 1978, "Rock", &["Don’t Stop Me Now", "Mustapha"]),
    ("Wish You Were Here", "Pink Floyd", 1975, "Progressive Rock", &["Wish You Were Here", "Have a Cigar"]),
    ("The Dark Side of the Moon", "Pink Floyd", 1973, "Progressive Rock", &["Money", "Time", "Us and Them"]),
    ("Pink Moon", "Nick Drake", 1972, "Folk", &["Pink Moon", "Road"]),
    ("Cash", "The Flying Lizards", 1979, "New Wave", &["Money"]),
    ("Love Deluxe", "Sade", 1992, "Jazz", &["No Ordinary Love", "Pearls"]),
    ("Kind of Blue", "Miles Davis", 1959, "Jazz", &["So What", "Blue in Green"]),
    ("Low End Theory", "Ron Carter", 1991, "Hip-Hop", &["Jazz (We’ve Got)"]),
    ("Multitude", "Stromae", 2022, "Pop", &["Santé", "L’enfer"]),
    ("Back in Black", "AC/DC", 1980, "Hard Rock", &["Hells Bells", "Back in Black"]),
    ("Automatic for the People", "R.E.M.", 1992, "Rock", &["Drive", "Nightswimming"]),
    ("Voodoo", "D'Angelo", 2000, "Soul", &["Untitled (How Does It Feel)"]),
    ("Homogenic", "Björk", 1997, "Electronic", &["Jóga", "Bachelorette"]),
    ("Butterfly", "Mariah Carey", 1997, "Pop", &["Honey", "Butterfly"]),
    ("1999", "Prince", 1982, "Funk", &["1999", "Little Red Corvette"]),
    ("÷", "Ed Sheeran", 2017, "Pop", &["Castle on the Hill"]),
    ("Who’s Next", "The Who", 1971, "Rock", &["Baba O’Riley"]),
];

fn shelf(albums: &Shelf) -> Snapshot {
    let mut artists: Vec<RawArtist> = Vec::new();
    let (mut raw, mut tracks) = (Vec::new(), Vec::new());
    for (i, (title, artist, year, genre, songs)) in albums.iter().enumerate() {
        let id = artists.iter().position(|a| &*a.name == *artist).unwrap_or_else(|| {
            let id = ArtistId(artists.len() as i64 + 1);
            artists.push(RawArtist { id, name: (*artist).into(), sort_name: (*artist).into() });
            artists.len() - 1
        });
        let album = AlbumId(i as i64 + 1);
        raw.push(RawAlbum { id: album, title: (*title).into(), artist: artists[id].id, year: Some(*year), cover: None, palette: None });
        for (n, song) in songs.iter().enumerate() {
            tracks.push(RawTrack {
                id: TrackId(i as i64 * 100 + n as i64 + 1),
                path: Path::new("/nowhere/x.flac").into(),
                title: (*song).into(),
                artist: (*artist).into(),
                album,
                track_no: Some(n as u32 + 1),
                disc_no: None,
                year: Some(*year),
                original_year: None,
                genre: Some((*genre).into()),
                duration_ms: 1000,
                format: AudioFormat::Flac,
            });
        }
    }
    Snapshot::from_parts(tracks, raw, artists, 1)
}

/// What is found, best first, as `kind title / whose record`.
fn found(s: &Snapshot, query: &str) -> Vec<String> {
    let best = find(s, query, 40).0.best.unwrap();
    best.iter()
        .map(|f| match f.what {
            What::Album(a) => format!("record {}", s.albums[a as usize].title),
            What::Artist(a) => format!("artist {}", s.artists[a as usize].name),
            What::Track(t) => {
                let t = &s.tracks[t as usize];
                format!("song {} / {}", t.title, s.albums[t.album as usize].title)
            }
        })
        .collect()
}

/// The title of the best answer as it was typed: [as typed], {typed otherwise}.
fn marked(s: &Snapshot, query: &str) -> String {
    let best = find(s, query, 40).0.best.unwrap();
    let title = match best[0].what {
        What::Album(a) => &s.albums[a as usize].title,
        What::Artist(a) => &s.artists[a as usize].name,
        What::Track(t) => &s.tracks[t as usize].title,
    };
    let (mut out, mut at) = (String::new(), 0);
    for m in &best[0].marks {
        let (open, close) = if m.exact { ('[', ']') } else { ('{', '}') };
        out += &title[at..m.range.start];
        out.push(open);
        out += &title[m.range.clone()];
        out.push(close);
        at = m.range.end;
    }
    out + &title[at..]
}

#[test]
fn a_fragment_that_is_half_right_finds_the_piece() {
    let s = shelf(SHELF);
    for (query, first) in [
        // The main recording, on the record it was made for, before its other mix.
        ("boheemian rapsody", "song Bohemian Rhapsody / A Night at the Opera"),
        ("rhapsody bohemian", "song Bohemian Rhapsody / A Night at the Opera"),
        ("wywh", "record Wish You Were Here"),
        ("stromay", "artist Stromae"),
        ("butter fly", "record Butterfly"),
        ("darkside of the moon", "record The Dark Side of the Moon"),
        ("acdc", "artist AC/DC"),
        ("rem", "artist R.E.M."),
        ("rem nightswiming", "song Nightswimming / Automatic for the People"),
        ("dangelo", "artist D'Angelo"),
        ("bjork joga", "song Jóga / Homogenic"),
        ("BJÖRK", "artist Björk"),
        ("sante", "song Santé / Multitude"),
        ("dont stop me now", "song Don’t Stop Me Now / Jazz"),
        ("the who", "artist The Who"),
        ("÷", "record ÷"),
    ] {
        assert_eq!(found(&s, query).first().map(String::as_str), Some(first), "{query}: {:?}", found(&s, query));
    }
}

#[test]
fn an_artist_and_a_title_mean_that_one() {
    let s = shelf(SHELF);
    for query in ["pink floyd money", "money pink floyd", "money by pink floyd", "pink floid mony", "pink floyd mon"] {
        assert_eq!(found(&s, query), ["song Money / The Dark Side of the Moon"], "{query}");
    }
    let money = found(&s, "money");
    assert_eq!(money.len(), 2, "without the artist it may be either: {money:?}");
    // The artist's name alone gives the artist and the records, not every song.
    assert_eq!(found(&s, "pink floyd")[0], "artist Pink Floyd");
    assert_eq!(found(&s, "pink floyd").len(), 3, "{:?}", found(&s, "pink floyd"));
}

#[test]
fn genres_and_decades_are_clues() {
    let s = shelf(SHELF);
    for query in ["jazz 1990s", "90s jazz", "jazz nineties", "jazz from the '90s"] {
        let all = found(&s, query);
        assert!(all.iter().any(|f| f == "record Love Deluxe") && all.iter().any(|f| f == "artist Sade"), "{query}: {all:?}");
        assert!(all.iter().all(|f| !f.contains("Kind of Blue") && f != "record Jazz"), "{query}: {all:?}");
    }
    let jazz = found(&s, "jazz");
    assert_eq!(jazz[0], "record Jazz", "the exact name first");
    assert!(jazz.iter().any(|f| f == "record Kind of Blue"), "{jazz:?}");
    assert_eq!(found(&s, "miles davis 1950s"), ["artist Miles Davis", "record Kind of Blue"]);
    assert_eq!(found(&s, "1999")[0], "record 1999", "a name that is a year");
    assert_eq!(found(&s, "prince 1980s")[0], "artist Prince");
    // The records alone, and only those.
    let (_, albums) = find(&s, "jazz 1990s", 40);
    let mut titles: Vec<&str> = albums.iter().map(|&a| &*s.albums[a as usize].title).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Love Deluxe", "Low End Theory"]);
}

#[test]
fn every_letter_on_the_way_there_finds_it() {
    let s = shelf(SHELF);
    for (whole, from, want) in
        [("jazz 1990s", 5, "record Love Deluxe"), ("bohemian rhapsody", 3, "song Bohemian Rhapsody / A Night at the Opera")]
    {
        for n in from..=whole.len() {
            assert!(found(&s, &whole[..n]).iter().any(|f| f == want), "{:?}: {:?}", &whole[..n], found(&s, &whole[..n]));
        }
    }
}

#[test]
fn letters_that_were_typed_otherwise_are_told_apart() {
    let s = shelf(SHELF);
    assert_eq!(marked(&s, "bohemian"), "[Bohemian] Rhapsody");
    assert_eq!(marked(&s, "bohemian rapsody"), "[Bohemian] [R]{h}[apsody]");
    assert_eq!(marked(&s, "wywh"), "[W]ish [Y]ou [W]ere [H]ere");
    assert_eq!(marked(&s, "dont stop"), "[Don’t Stop] Me Now");
    assert_eq!(marked(&s, "bjork"), "[Björk]");
    assert_eq!(marked(&s, "acdc"), "[AC/DC]");
}

#[test]
fn nothing_like_it_is_nothing() {
    let s = shelf(SHELF);
    for query in ["", "   ", "xyzzyq", "jazz 1920s", "…"] {
        assert_eq!(found(&s, query), Vec::<String>::new(), "{query:?}");
        assert!(find(&s, query, 40).1.is_empty(), "{query:?}");
    }
    assert!(found(&Snapshot::from_parts(vec![], vec![], vec![], 0), "money").is_empty());
}

#[test]
fn the_engine_answers_each_search_in_its_own_way() {
    let data = tempfile::tempdir().unwrap();
    let (library, events) =
        phlow_library::spawn(LibraryConfig { data_dir: data.path().to_path_buf(), roots: vec![] });
    let ask = |query: u64, forgiving: bool| {
        let (stamp, text) = (SearchStamp { query, snapshot: 0 }, "money".to_owned());
        library.send(if forgiving {
            LibraryCmd::Find { stamp, query: text }
        } else {
            LibraryCmd::Search { stamp, query: text }
        });
        loop {
            let e = events.recv_timeout(std::time::Duration::from_secs(10)).expect("no answer");
            if let LibraryEvent::SearchResults { stamp, hits, .. } = e {
                assert_eq!(stamp.query, query);
                return hits.best.is_some();
            }
        }
    };
    assert_eq!((ask(1, true), ask(2, false), ask(3, true)), (true, false, true));
    library.send(LibraryCmd::Shutdown);
}

#[test]
fn the_limit_leaves_the_best_and_all_the_records() {
    let s = synthetic(3_000, 3);
    let (all, albums) = find(&s, "mar", usize::MAX);
    let (few, same) = find(&s, "mar", 5);
    assert_eq!(few.best.unwrap()[..], all.best.unwrap()[..5]);
    assert_eq!(albums, same);
    assert!(albums.is_sorted());
}

/// `cargo test --release -p phlow-library --test all find:: -- --ignored --nocapture`
#[test]
#[ignore = "prints times"]
fn how_long_it_takes() {
    for n in [3_100, 200_000] {
        let s = synthetic(n, 1);
        let at = std::time::Instant::now();
        phlow_library::prepare_find(&s);
        println!("{n} songs: prepared in {:?}", at.elapsed());
        for query in ["m", "mar", "marinna kalo", "marinna kalo 1990s jaz"] {
            let mut took: Vec<_> = (0..30)
                .map(|_| {
                    let at = std::time::Instant::now();
                    std::hint::black_box(find(&s, query, 40));
                    at.elapsed()
                })
                .collect();
            took.sort_unstable();
            println!("  {query:?}: {:?}, at worst {:?}", took[15], took[29]);
        }
    }
}
