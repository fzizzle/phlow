//! The tests of this crate as one program, which links once instead of once a file.
//! A file that needs a process of its own is a `[[test]]` in Cargo.toml instead.

mod common;
mod kit;
mod still_water;
#[path = "../../phlow-library/tests/every_file.rs"]
mod every_file;
