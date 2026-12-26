//! The tests of this crate as one program, which links once instead of once a file.
//! A file that needs a process of its own is a `[[test]]` in Cargo.toml instead.

// Its helpers need zbus, which only Linux has here.
#[cfg(target_os = "linux")]
mod common;
mod config;
mod desktop;
mod inhibit;
mod isolation;
mod keeper;
mod mpris;
mod mpris_control;
mod mpris_covers;
mod mpris_interface;
mod mpris_stall;
mod portal;
mod state_file;
mod window;
#[path = "../../phlow-library/tests/every_file.rs"]
mod every_file;
