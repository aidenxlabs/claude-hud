#[test]
fn partial_open_pipe() {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let base = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_claude-hud"))
        .env("CLAUDE_CONFIG_DIR", base.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(b"{\"model\":").unwrap();
    assert!(child.wait().unwrap().success());
    assert!(start.elapsed() < Duration::from_millis(1500));
}
