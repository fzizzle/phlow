//! The tests of this crate as one program, which links once instead of once a file.
//! A file that needs a process of its own is a `[[test]]` in Cargo.toml instead.

mod common;
mod art;
mod db;
mod engine;
mod find;
mod identity;
mod photos;
mod roots;
mod scan;
mod snapshot;
mod tags;
mod text;
mod every_file;
