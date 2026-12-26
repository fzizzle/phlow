//! Shared test builders for the library crate's integration tests.

use std::path::PathBuf;

#[allow(dead_code)]
pub fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lib")
}

#[allow(dead_code)]
pub fn fixture_path(rel: &str) -> PathBuf {
    fixture_root().join(rel)
}
