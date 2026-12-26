#![cfg(target_os = "linux")]

//! The bus tests never reach the bus of the desktop.
use crate::common;

use std::process::Command;

use common::{full_name, is_child, isolated};

#[test]
fn only_a_launcher_makes_a_child() {
    const TEST: &str = "only_a_launcher_makes_a_child";
    if std::env::var_os("PHLOW_PROBE").is_some() {
        println!("\nchild={}", is_child());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("note");
    std::fs::write(&other, "/usr/bin/phlow\n").unwrap();
    for value in ["", "1", "/nonexistent", other.to_str().unwrap()] {
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &full_name(TEST), "--nocapture"])
            .env("PHLOW_PROBE", "1")
            .env("PHLOW_TEST_CHILD", value)
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("child=false"), "{value:?} passed for a launcher:\n{said}");
    }
    let mut ran = false;
    isolated(TEST, None, || {
        ran = true;
        assert!(is_child());
        assert!(std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap().contains("nonexistent"));
    });
    assert_eq!(ran, is_child(), "the body runs in the child alone");
}
