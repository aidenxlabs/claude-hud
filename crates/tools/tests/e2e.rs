use std::process::Command;
#[test]
fn pinned_artifact_is_checked_before_unpack() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("claude.tgz"), b"wrong").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tools"))
        .args(["verify", "prepare", d.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("checksum mismatch"));
    assert!(!d.path().join("claude").exists());
}
#[test]
fn offline_fake_sse() {
    let out = Command::new(env!("CARGO_BIN_EXE_tools"))
        .args(["verify", "mock"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    for s in ["mock reply", "message_stop", "content_block_delta", "0.25"] {
        assert!(text.contains(s));
    }
}

#[test]
fn screen_and_latency_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let screen = dir.path().join("terminal");
    std::fs::write(&screen, "[Opus] proj git:(main)\nContext 5% | Usage 25%\n").unwrap();
    let check = |n: &str| {
        Command::new(env!("CARGO_BIN_EXE_tools"))
            .args([
                "verify",
                "screen",
                screen.to_str().unwrap(),
                dir.path().to_str().unwrap(),
                n,
            ])
            .output()
            .unwrap()
    };
    assert!(!check("300").status.success());
    assert!(dir.path().join("screen.ans").exists());
    assert!(dir.path().join("screen.html").exists());
    assert!(check("299").status.success());
    assert!(dir.path().join("screen.html").exists());
    std::fs::write(
        &screen,
        "[Opus] proj git:(main)\nContext 5% | Usage 25%\u{1b}]52;;bad\u{7}\n",
    )
    .unwrap();
    assert!(!check("10").status.success());
}

#[test]
fn screenshot_requires_saved_screen() {
    let d = tempfile::tempdir().unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_tools"))
        .args(["verify", "screenshot"])
        .arg(d.path())
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("missing screen.html"));
}

#[test]
fn screen_is_scoped_to_hud_and_preserves_only_safe_styling_in_html() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("input");
    let check = |text: &str| {
        std::fs::write(&path, text).unwrap();
        Command::new(env!("CARGO_BIN_EXE_tools"))
            .args(["verify", "screen"])
            .arg(&path)
            .arg(tmp.path())
            .arg("45")
            .output()
            .unwrap()
            .status
            .success()
    };
    let model = "[Opus] proj git:(main)";
    let context = "Context 5% | Usage 25%";
    let rule = "─".repeat(30);
    let pane = format!(
        "\x1b[2J<script>bad</script>\n{rule}\n\x1b[36m[Opus]\x1b[0m \x1b]8;id=1;file:///tmp\x1b\\proj\x1b]8;;\x1b\\ git:(main)\n{context}\n\x1b[2J"
    );
    assert!(check(&pane));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("screen.ans")).unwrap(),
        pane
    );
    let html = std::fs::read_to_string(tmp.path().join("screen.html")).unwrap();
    assert!(html.contains("<span class=") && html.contains("[Opus]"));
    assert!(!html.contains("<script>") && !html.contains('\x1b'));
    assert!(check(&format!(
        "{rule}\n{model}\nContext 5%\nUsage 25%\nauto mode on"
    )));
    for invalid in [
        format!("{model}\n{context}\n{rule}\nno hud"),
        format!("{rule}\nwrong row\n{model}\n{context}"),
        format!("{rule}\n{model} {context}"),
        format!("{rule}\n{model}\nContext 5%"),
        format!("{rule}\n{model}\nUsage 25%"),
        format!("{rule}\n{model}\nContext 5%\nUsage 25%\u{202e}"),
        format!("{rule}\n[missing bracket proj git:(main)\n{context}"),
        format!("{rule}\n\x1b]8;;file:///tmp\x1b\\{model}\n{context}"),
        format!("{rule}\n\x1b]8;;file:///tmp\x1b\\{model}\n\x1b]8;;\x1b\\{context}"),
        format!("{rule}\n{model}\n{context}\u{202e}"),
    ] {
        assert!(!check(&invalid), "{invalid:?}");
    }
}
