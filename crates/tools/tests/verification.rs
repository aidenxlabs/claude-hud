use std::process::Command;
fn tool(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tools"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn benchmark_summary() {
    let out = tool(&[
        "benchmark",
        "--summarize",
        "1,8,4,3,5,6,7,2,9,10,11,12,13,14,15,16,17,18,19,100",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "10.5 19.0");
}
#[test]
fn reject_bad_manifest() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".claude-plugin")).unwrap();
    for (name, raw) in [
        ("plugin", r#"{"version":"0.1.0"}"#),
        ("marketplace", r#"{"metadata":{"version":"0.1.1"}}"#),
    ] {
        std::fs::write(dir.path().join(format!(".claude-plugin/{name}.json")), raw).unwrap();
    }
    let out = tool(&["verify", "manifests", dir.path().to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("version mismatch"));
}
#[test]
fn no_unknown_imports() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.wasm");
    // (module (import "wasi" "io" (func)))
    std::fs::write(
        &path,
        b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x02\x0b\x01\x04wasi\x02io\0\0",
    )
    .unwrap();
    let out = tool(&["verify", "imports", path.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unauthorized import"));
}
