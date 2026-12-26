//! The tests of this crate as one program, which links once instead of once a file.
//! A file that needs a process of its own is a `[[test]]` in Cargo.toml instead.

mod common;
mod art;
mod artists;
mod bridge;
mod caption;
mod cost;
mod edges;
mod experiments;
mod fade;
mod filing;
mod glass;
mod header;
mod held_rail;
mod help;
mod icons;
mod import;
mod inlay;
mod layout;
mod light;
mod listening;
mod player;
mod rail;
mod room;
mod ruler;
mod search;
mod songs;
mod stack;
mod state;
mod stream;
mod text;
mod text_input;
mod tooltip;
mod wall;
#[path = "../../phlow-library/tests/every_file.rs"]
mod every_file;
