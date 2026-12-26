//! `cargo run --release -p phlow-library --example synthetic -- DIR SONGS`
//!
//! Writes a data folder with a made-up library of that many songs, for
//! `PHLOW_QA_DATA` of `qa/shoot.sh`. The songs are under `/synthetic`, where
//! nothing is: the app keeps them as a folder that is unplugged.

use std::path::Path;

use phlow_library::{Db, write_synthetic};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, songs] = &args[..] else { panic!("usage: synthetic DIR SONGS") };
    let mut db = Db::open(Path::new(dir)).expect("a folder that can be written");
    write_synthetic(&mut db, songs.parse().expect("a number of songs"), 21).expect("an empty folder");
}
