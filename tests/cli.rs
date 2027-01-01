//! Runs the built program the way a user or a script does. With `cargo test --release`
//! this is the same binary that ships.
//!
//! Nothing here passes `--yes`: clearing would count towards this computer's real totals.
//! What clearing removes is covered in `src/clean/auto.rs`.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn tidydeps(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tidydeps")).args(args).output().expect("the program starts")
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

/// A project last committed to 200 days ago, with 3 MB of dependencies.
fn old_project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("tidydeps-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let app = root.join("app");
    fs::create_dir_all(app.join("node_modules").join("x")).unwrap();
    fs::create_dir_all(app.join(".git").join("logs")).unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    fs::write(app.join("node_modules").join("x").join("blob"), vec![0u8; 3_000_000]).unwrap();
    let then = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 200 * 86_400;
    let line = format!("{} {} Dev <dev@example.com> {then} +0000\tcommit: work\n", "0".repeat(40), "1".repeat(40));
    fs::write(app.join(".git").join("logs").join("HEAD"), line).unwrap();
    root
}

#[test]
fn reports_the_version_in_cargo_toml() {
    // The updater compares this with the published version.
    let o = tidydeps(&["--version"]);
    assert!(o.status.success());
    assert_eq!(text(&o).trim(), format!("tidydeps {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn scan_reports_json() {
    let root = old_project("scan");
    let o = tidydeps(&["scan", root.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let items: serde_json::Value = serde_json::from_str(&text(&o)).expect("valid JSON");
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["label"], "node_modules");
    assert_eq!(items[0]["idle_days"], 200);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn clean_without_yes_removes_nothing() {
    let root = old_project("clean");
    let o = tidydeps(&["clean", root.to_str().unwrap(), "--older-than", "90d"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(text(&o).contains("Would clear 1 items"), "{}", text(&o));
    assert!(root.join("app/node_modules/x/blob").exists());
    let o = tidydeps(&["clean", root.to_str().unwrap(), "--older-than", "1y"]);
    assert!(text(&o).contains("Would clear 0 items"), "200 days isn't a year: {}", text(&o));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn bad_usage_exits_with_2() {
    assert_eq!(tidydeps(&["clean", "--bogus"]).status.code(), Some(2));
    assert_eq!(tidydeps(&["scan", "no-such-folder-here"]).status.code(), Some(2));
}

#[test]
fn the_same_folder_twice_counts_once() {
    let root = old_project("twice");
    let r = root.to_str().unwrap();
    let mut spellings = vec![r.to_string(), format!("{r}/"), root.join("app").join("..").to_str().unwrap().to_string()];
    if cfg!(windows) {
        spellings.push(r.to_uppercase());
    }
    for other in spellings {
        let o = tidydeps(&["scan", r, &other, "--json"]);
        let items: serde_json::Value = serde_json::from_str(&text(&o)).unwrap();
        assert_eq!(items.as_array().unwrap().len(), 1, "{r} and {other}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_relative_folder_is_reported_in_full() {
    let root = old_project("relative");
    let o = Command::new(env!("CARGO_BIN_EXE_tidydeps")).args(["scan", ".", "--json"]).current_dir(&root).output().unwrap();
    let items: serde_json::Value = serde_json::from_str(&text(&o)).unwrap();
    let path = PathBuf::from(items[0]["path"].as_str().unwrap());
    assert!(path.is_absolute(), "{}", path.display());
    assert!(path.ends_with("app/node_modules"));
    fs::remove_dir_all(root).unwrap();
}
