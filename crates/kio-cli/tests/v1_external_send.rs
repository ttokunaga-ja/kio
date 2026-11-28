use std::path::Path;
use std::process::{Command, Output};

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kio"))
        .current_dir(root)
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .arg("--json")
        .args(args)
        .output()
        .unwrap()
}

fn state(root: &Path) -> serde_json::Value {
    let output = run(root, &["adapter", "status"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn external_send_defaults_off_and_round_trips_without_a_scope() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert_eq!(state(root)["external_send"], "off");
    assert!(!root.join("data/kio/external-send").exists());
    assert!(
        run(root, &["adapter", "external-send", "on"])
            .status
            .success()
    );
    assert_eq!(state(root)["external_send"], "on");
    assert!(
        run(root, &["adapter", "external-send", "off"])
            .status
            .success()
    );
    assert_eq!(state(root)["external_send"], "off");
}

#[test]
fn external_send_rejects_unknown_persisted_state() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert!(
        run(root, &["adapter", "external-send", "off"])
            .status
            .success()
    );
    let leaf = root.join("data/kio/external-send/state");
    std::fs::write(&leaf, b"future-state\n").unwrap();
    assert!(!run(root, &["adapter", "status"]).status.success());
    assert!(
        !run(root, &["adapter", "external-send", "on"])
            .status
            .success()
    );
    assert_eq!(std::fs::read(leaf).unwrap(), b"future-state\n");
}

#[test]
fn removed_external_send_flags_and_subcommands_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        &["index", "--online"][..],
        &["adapter", "approve", "--all"],
        &["adapter", "revoke", "--all"],
    ] {
        let output = run(root.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
