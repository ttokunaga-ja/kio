mod support;

use support::canonical_tempdir;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

const CHILD_ENV_DENYLIST: &[&str] = &[
    "GEMINI_API_KEY",
    "MISTRAL_API_KEY",
    "KIO_FIXED_NOW",
    "KIO_TEST_GEMINI_EMBED",
    "KIO_EVAL_DETERMINISTIC_EMBED",
    "KIO_TEST_LOCAL_OCR",
    "KIO_TEST_MISTRAL_OCR",
    "KIO_TEST_MARKDOWNIZE_ADAPTER",
];

const LOCAL_PEER_CA_PEM: &str = "-----BEGIN CERTIFICATE-----\nMIIBWTCB/6ADAgECAhR5P0J0YMFaZPlrOFyN8/jwpGzhqjAKBggqhkjOPQQDAjAh\nMR8wHQYDVQQDDBZyY2dlbiBzZWxmIHNpZ25lZCBjZXJ0MCAXDTc1MDEwMTAwMDAw\nMFoYDzQwOTYwMTAxMDAwMDAwWjAhMR8wHQYDVQQDDBZyY2dlbiBzZWxmIHNpZ25l\nZCBjZXJ0MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEGhIwEPQnvWSlH+iUQ5Ui\nq0khmBj4hlxmW+mTL5xjjyxwwopOnkxLs2AofasS2lYPdILzMaIeRE78g2S7Hz1n\nX6MTMBEwDwYDVR0RBAgwBocEfwAAATAKBggqhkjOPQQDAgNJADBGAiEA0GBG4uEL\nSJJea18R17+yhRTyn3rsD6PzDhdg7F/v2sQCIQCccgcgjDh+ABNajeb1deKZoqbx\nnP4qBrGe09azOI4jbg==\n-----END CERTIFICATE-----\n";

fn kio(dir: &TempDir, args: &[&str], env: &[(&str, &str)]) -> Command {
    let mut command = Command::cargo_bin("kio").unwrap();
    for name in CHILD_ENV_DENYLIST {
        command.env_remove(name);
    }
    command.envs(support::home_env(dir.path()));
    command.current_dir(dir.path()).args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    command
}

fn run(dir: &TempDir, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let mut full = vec!["--json"];
    full.extend_from_slice(args);
    let output = kio(dir, &full, env).output().unwrap();
    let success = output.status.success();
    let body = if success {
        &output.stdout
    } else {
        &output.stderr
    };
    (success, String::from_utf8_lossy(body).into_owned())
}

fn configure_local_ocr(dir: &TempDir, env: &[(&str, &str)]) {
    #[cfg(unix)]
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = dir.path().join(".test-config/kio/tools.toml");
    #[cfg(windows)]
    {
        let config_root = dir.path().join(".test-config");
        if !config_root.exists() {
            support::create_private_child_dir(dir.path(), ".test-config");
        }
        if !config.parent().unwrap().exists() {
            support::create_private_child_dir(&config_root, "kio");
        }
    }
    #[cfg(not(windows))]
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        config,
        "[markdown.paddleocr_vl_local]\nkind = \"offline_api\"\nurl = \"https://127.0.0.1:8443\"\nmodel = \"PaddleOCR-VL-0.9B\"\n",
    )
    .unwrap();
    #[cfg(windows)]
    let ca_path = dir.path().join(".test-config/kio/local-peer-ca.pem");
    #[cfg(not(windows))]
    let ca_path = dir.path().join("local-peer-ca.pem");
    #[cfg(windows)]
    support::write_private_fixture_file(
        ca_path.parent().unwrap(),
        "local-peer-ca.pem",
        LOCAL_PEER_CA_PEM.as_bytes(),
    );
    #[cfg(not(windows))]
    fs::write(&ca_path, LOCAL_PEER_CA_PEM).unwrap();
    #[cfg(unix)]
    fs::set_permissions(&ca_path, fs::Permissions::from_mode(0o600)).unwrap();
    let ca_path = ca_path.to_str().unwrap();
    let (ok, out) = run(
        dir,
        &["adapter", "trust", "register", "--ca-pem", ca_path, "--yes"],
        env,
    );
    assert!(ok, "{out}");
}

fn fixture() -> TempDir {
    let dir = canonical_tempdir();
    fs::write(
        dir.path().join("credentials_scan.pdf"),
        "%PDF-1.4\nscanned page\n",
    )
    .unwrap();
    dir
}

fn markdown_task(dir: &TempDir) -> Value {
    fs::read_to_string(dir.path().join(".kio/tasks.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|task| task["type"].as_str() == Some("markdownize"))
        .expect("secret OCR fixture must create a markdownize task")
}

#[test]
fn external_send_on_keeps_local_ocr_secret_candidates_held() {
    let dir = fixture();
    let local = [("KIO_TEST_LOCAL_OCR", "mock")];
    configure_local_ocr(&dir, &local);
    for args in [
        &["init"][..],
        &["adapter", "external-send", "on"],
        &["index"],
    ] {
        let (ok, out) = run(&dir, args, &local);
        assert!(ok, "{out}");
    }
    let task = markdown_task(&dir);
    assert_eq!(task["status"], "paused", "{task}");
    assert_eq!(task["fallback_reason"], "secrets_tier_b_hold", "{task}");
}
