//! Integration tests: Coffret's bw module against the fake `bw` in `tests/fake-bw`.

use coffret::bw::{Bw, GenOpts};
use coffret::form::Form;
use coffret::model::{self, parse_folders, parse_items};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static N: AtomicU32 = AtomicU32::new(0);

/// A fake bw with its own scratch vault, selected through the FAKE_BW_DIR environment.
fn fake() -> (Bw, PathBuf) {
    let dir = std::env::temp_dir().join(format!("coffret-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let bw = Bw {
        path: format!("{}/tests/fake-bw", env!("CARGO_MANIFEST_DIR")),
        timeout: Duration::from_secs(20),
        env: vec![("FAKE_BW_DIR".into(), dir.display().to_string())],
    };
    (bw, dir)
}

fn unlocked() -> (Bw, String, PathBuf) {
    let (bw, dir) = fake();
    let s = bw.unlock("demo").unwrap();
    (bw, s, dir)
}

#[test]
fn status_unlock_and_wrong_password() {
    let (bw, dir) = fake();
    assert_eq!(bw.status().unwrap()["status"], "locked");
    assert!(bw.unlock("nope").unwrap_err().contains("Invalid master password"));
    let key = bw.unlock("demo").unwrap();
    assert!(!key.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_is_required_and_checked() {
    let (bw, s, dir) = unlocked();
    assert!(bw.load_all("wrong").unwrap_err().contains("locked"));
    assert!(bw.run(&["list", "items"], None, &[]).is_err());
    assert!(bw.load_all(&s).is_ok());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn load_parses_items_folders_and_trash() {
    let (bw, s, dir) = unlocked();
    let d = bw.load_all(&s).unwrap();
    assert_eq!(parse_items(&d["items"]).len(), 7);
    assert_eq!(parse_items(&d["trash"]).len(), 1);
    assert_eq!(parse_folders(&d["folders"]).len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn create_edit_trash_restore_purge() {
    let (bw, s, dir) = unlocked();
    let mut f = Form::new(1, model::blank(1), &[], None);
    f.set_text("name", "Test Site");
    f.set_text("login.username", "tester");
    bw.create_item(&s, &f.to_value()).unwrap();
    let d = bw.load_all(&s).unwrap();
    let item = parse_items(&d["items"]).into_iter().find(|i| i.name() == "Test Site").unwrap();
    assert_eq!(item.username(), "tester");

    // Edit through the form: unknown fields survive.
    let mut f = Form::new(1, item.raw.clone(), &[], Some(item.id().into()));
    f.set_text("name", "Test Site 2");
    bw.edit_item(&s, item.id(), &f.to_value()).unwrap();
    let d = bw.load_all(&s).unwrap();
    let again = parse_items(&d["items"]).into_iter().find(|i| i.id() == item.id()).unwrap();
    assert_eq!(again.name(), "Test Site 2");

    bw.delete_item(&s, item.id(), false).unwrap();
    let d = bw.load_all(&s).unwrap();
    assert!(parse_items(&d["trash"]).iter().any(|i| i.id() == item.id()));
    bw.restore_item(&s, item.id()).unwrap();
    let d = bw.load_all(&s).unwrap();
    assert!(parse_items(&d["items"]).iter().any(|i| i.id() == item.id()));
    bw.delete_item(&s, item.id(), false).unwrap();
    bw.delete_item(&s, item.id(), true).unwrap();
    let d = bw.load_all(&s).unwrap();
    assert!(!parse_items(&d["trash"]).iter().any(|i| i.id() == item.id()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn edit_keeps_fields_coffret_does_not_show() {
    let (bw, s, dir) = unlocked();
    let d = bw.load_all(&s).unwrap();
    let item = parse_items(&d["items"]).into_iter().find(|i| i.name() == "Demo Bank").unwrap();
    let mut f = Form::new(1, item.raw.clone(), &[], Some(item.id().into()));
    f.set_text("login.username", "changed@example.com");
    bw.edit_item(&s, item.id(), &f.to_value()).unwrap();
    let d = bw.load_all(&s).unwrap();
    let after = parse_items(&d["items"]).into_iter().find(|i| i.id() == item.id()).unwrap();
    assert_eq!(after.username(), "changed@example.com");
    assert_eq!(after.raw["x-unknown"], json!({"keep": "me"}));
    assert_eq!(after.raw["passwordHistory"], item.raw["passwordHistory"]);
    assert_eq!(after.raw["fields"], item.raw["fields"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn folders_create_rename_delete() {
    let (bw, s, dir) = unlocked();
    bw.create_folder(&s, "Temp").unwrap();
    let folders = parse_folders(&bw.load_all(&s).unwrap()["folders"]);
    let id = folders.iter().find(|f| f.name == "Temp").unwrap().id.clone();
    bw.rename_folder(&s, &id, "Temp2").unwrap();
    let folders = parse_folders(&bw.load_all(&s).unwrap()["folders"]);
    assert!(folders.iter().any(|f| f.name == "Temp2"));
    bw.delete_folder(&s, &id).unwrap();
    let folders = parse_folders(&bw.load_all(&s).unwrap()["folders"]);
    assert!(!folders.iter().any(|f| f.id == id));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn generator_and_errors() {
    let (bw, s, dir) = unlocked();
    let pw = bw.generate(Some(&s), &GenOpts { length: 24, ..GenOpts::default() }).unwrap();
    assert_eq!(pw.len(), 24);
    let pp = bw.generate(Some(&s), &GenOpts { passphrase: true, words: 3, ..GenOpts::default() }).unwrap();
    assert_eq!(pp.split('-').count(), 3);
    // Simulated failure comes through as the error text.
    let e = bw.run(&["sync"], Some(&s), &[("FAKE_BW_FAIL", "sync")]).unwrap_err();
    assert!(e.contains("simulated failure"), "{e}");
    // Unauthenticated status.
    let st = bw.run(&["status"], None, &[("FAKE_BW_STATUS", "unauthenticated")]).unwrap();
    let v: Value = serde_json::from_str(&st).unwrap();
    assert_eq!(v["status"], "unauthenticated");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn timeout_kills_a_slow_bw() {
    let (mut bw, dir) = fake();
    bw.timeout = Duration::from_millis(300);
    let e = bw.run(&["status"], None, &[("FAKE_BW_DELAY", "5")]).unwrap_err();
    assert!(e.contains("timed out"), "{e}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ssh_keys_are_created_and_edited() {
    let (bw, s, dir) = unlocked();
    // bw refuses an SSH key item without its key, and so does the fake.
    let mut bare = model::blank(5);
    bare["name"] = "No key".into();
    assert!(bw.create_item(&s, &bare).unwrap_err().contains("required"));

    let mut base = model::blank(5);
    base["sshKey"] = coffret::sshgen::generate().unwrap();
    let key = base["sshKey"].clone();
    let mut f = Form::new(5, base, &[], None);
    f.set_text("name", "Server key");
    bw.create_item(&s, &f.to_value()).unwrap();
    let d = bw.load_all(&s).unwrap();
    let item = parse_items(&d["items"]).into_iter().find(|i| i.name() == "Server key").unwrap();
    assert_eq!(item.raw["sshKey"], key);

    // Editing renames it and keeps the key as it is.
    let mut f = Form::new(5, item.raw.clone(), &[], Some(item.id().to_string()));
    f.set_text("name", "Renamed key");
    f.set_text("notes", "deploy");
    bw.edit_item(&s, item.id(), &f.to_value()).unwrap();
    let d = bw.load_all(&s).unwrap();
    let item = parse_items(&d["items"]).into_iter().find(|i| i.name() == "Renamed key").unwrap();
    assert_eq!(item.raw["sshKey"], key);
    assert_eq!(item.raw["notes"], "deploy");
    let _ = std::fs::remove_dir_all(dir);
}
