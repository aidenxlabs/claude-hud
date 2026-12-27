use host::storage;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn refresh(root: &Path, target: &Path) {
    let hud = storage::hud(root);
    fs::create_dir_all(&hud).unwrap();
    storage::save(
        &hud.join("config.json"),
        &json!({"display":{"externalUsageWritePath":target}}),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_claude-hud"))
        .env("CLAUDE_CONFIG_DIR", root)
        .env_remove("CLAUDE_HUD_DISABLE")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(br#"{"model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":30,"resets_at":1900000000}}}"#).unwrap();
    assert!(child.wait().unwrap().success());
}
#[test]
fn protected_targets() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    for n in [
        "settings.json",
        ".credentials.json",
        "claude-hud.json",
        "plugins/claude-hud/config.undo.json",
    ] {
        let p = root.join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "{}").unwrap();
        refresh(&root, &p);
        assert_eq!(fs::read_to_string(p).unwrap(), "{}", "{n}");
    }
    let cfg = storage::hud(&root).join("config.json");
    refresh(&root, &cfg);
    assert!(storage::config(&cfg)["display"].is_object());
}
#[test]
fn snapshot_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let p = root.join("usage.json");
    refresh(&root, &p);
    assert_eq!(storage::object(&p)["five_hour"]["used_percentage"], 30);
}
#[cfg(unix)]
#[test]
fn linked_parent() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    std::os::unix::fs::symlink(&root, root.join("redirect")).unwrap();
    refresh(&root, &root.join("redirect/usage.json"));
    assert!(!root.join("usage.json").exists());
}
#[test]
fn install_entry() {
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_claude-hud"))
        .env("CLAUDE_CONFIG_DIR", home.path())
        .arg("install")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(home.path().join("settings.json").exists());
}

#[test]
fn oversized_and_unsafe_config() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = storage::hud(root);
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("config.json");
    for raw in [
        "x".repeat(65537),
        r#"{"a":{"__proto__":true}}"#.into(),
        r#"{"a":[[[[[[[[[1]]]]]]]]]}"#.into(),
    ] {
        fs::write(&p, &raw).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_claude-hud"))
            .env("CLAUDE_CONFIG_DIR", root)
            .args(["set", "display.showTools=true"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(fs::read_to_string(&p).unwrap(), raw);
    }
}
#[cfg(windows)]
#[test]
fn junction_parent() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let redirected = root.join("redirect");
    assert!(
        Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&redirected)
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
    refresh(root, &redirected.join("usage.json"));
    assert!(!root.join("usage.json").exists());
}

#[cfg(windows)]
#[test]
fn snapshot_guards_prevent_ancestor_rename_until_drop() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original");
    let moved = temp.path().join("moved");
    let nested = original.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let guards = storage::snapshot_guards(&nested.join("usage.json")).unwrap();
    fs::rename(&original, &moved).expect_err("a guarded ancestor must stay in place");
    fs::rename(&nested, &moved).expect_err("the guarded parent must stay in place");
    drop(guards);
    fs::rename(&original, &moved).unwrap();
    assert!(moved.join("nested").is_dir());
}

#[cfg(windows)]
#[test]
fn snapshot_is_written_and_replaced_while_guarded() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("usage.json");
    for n in [1, 2] {
        storage::save_snapshot(&path, &json!({"n": n})).unwrap();
        assert_eq!(storage::object(&path)["n"], n);
    }
}
