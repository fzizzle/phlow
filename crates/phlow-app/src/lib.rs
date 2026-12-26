//! The `phlow` binary's plain parts: the config file, the command-line flags,
//! what is remembered between runs, and the ties to the desktop.
//! `main.rs` wires them to the engines and hands the UI its inputs.

pub mod args;
pub mod config;
pub mod desktop;
pub mod document;
#[cfg(target_os = "linux")]
pub mod inhibit;
pub mod keeper;
#[cfg(target_os = "linux")]
pub mod mpris;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod state;
