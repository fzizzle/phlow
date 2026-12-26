//! Cargo looks for no test files in a crate with `autotests = false`, so one that
//! nothing names would stop being tested without a word. The `all` program of each
//! such crate takes this in.

use std::path::Path;

#[test]
fn every_file_in_tests_is_run() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name: &str| std::fs::read_to_string(crate_dir.join(name)).unwrap();
    let (manifest, all) = (read("Cargo.toml"), read("tests/all.rs"));
    // The names of the programs of their own.
    let apart: Vec<&str> = manifest
        .split("[[test]]")
        .skip(1)
        .filter_map(|table| {
            let table = table.split("\n[").next().unwrap();
            table.lines().find_map(|line| line.strip_prefix("name = \"")?.strip_suffix('"'))
        })
        .collect();
    assert!(apart.contains(&"all"), "Cargo.toml names no program `all`");
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(crate_dir.join("tests")).unwrap() {
        let path = entry.unwrap().path();
        // Cargo would take a folder with a main.rs for a program too.
        let test = path.extension().is_some_and(|e| e == "rs") || path.join("main.rs").is_file();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        if !test || name == "all" {
            continue;
        }
        let module = all.lines().any(|line| line == format!("mod {name};"));
        if module == apart.contains(&name.as_str()) {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "each of these has to be a module of tests/all.rs or a [[test]], one of the two: {wrong:?}");
}
