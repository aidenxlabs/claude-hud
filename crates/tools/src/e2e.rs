//! Offline end-to-end test. Only prepare() needs access to the public distribution.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;
const VERSION: &str = "2.1.310";
const SHA: &str = "8c90b0170d08fdb370db282c61d74897b834fc2569dd14c35eb1e491212dc6de";
pub fn prepare(dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let tgz = dir.join("claude.tgz");
    if !tgz.exists() {
        let url = format!(
            "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/-/claude-code-linux-x64-{VERSION}.tgz"
        );
        let mut response = ureq::get(&url).call()?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        std::io::copy(
            &mut response.body_mut().as_reader().take(512 << 20),
            &mut tmp,
        )?;
        tmp.persist_noclobber(&tgz)?;
    }
    let mut file = fs::File::open(&tgz)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    ensure!(
        format!("{:x}", hash.finalize()) == SHA,
        "Claude Code checksum mismatch"
    );
    use std::io::Seek;
    file.rewind()?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for item in archive.entries()? {
        let mut item = item?;
        if item.path()?.as_ref() == Path::new("package/claude")
            && item.header().entry_type().is_file()
        {
            let mut bin = tempfile::NamedTempFile::new_in(dir)?;
            std::io::copy(&mut item, &mut bin)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                bin.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o755))?;
            }
            let path = dir.join("claude");
            bin.persist(&path)?;
            return Ok(path);
        }
    }
    bail!("pinned Claude executable missing")
}

fn reply(model: &str, seq: usize, commands: &[String]) -> String {
    let now = chrono::Utc::now().timestamp();
    let mut body = String::new();
    let mut emit = |kind: &str, mut data: Value| {
        data["type"] = json!(kind);
        body.push_str(&format!("event: {kind}\ndata: {data}\n\n"));
    };
    let usage = json!({"input_tokens":1200,"output_tokens":7,"cache_creation_input_tokens":300,"cache_read_input_tokens":40000});
    emit(
        "message_start",
        json!({"message":{"id":format!("msg_{seq}"),"type":"message","role":"assistant","model":model,"content":[],"stop_reason":null,"stop_sequence":null,"usage":usage}}),
    );
    if commands.is_empty() {
        emit(
            "content_block_start",
            json!({"index":0,"content_block":{"type":"text","text":""}}),
        );
        emit(
            "content_block_delta",
            json!({"index":0,"delta":{"type":"text_delta","text":"mock reply"}}),
        );
        emit("content_block_stop", json!({"index":0}));
    } else {
        for (i, cmd) in commands.iter().enumerate() {
            emit(
                "content_block_start",
                json!({"index":i,"content_block":{"type":"tool_use","name":"Bash","id":format!("toolu_{seq}_{i}"),"input":{}}}),
            );
            emit(
                "content_block_delta",
                json!({"index":i,"delta":{"type":"input_json_delta","partial_json":json!({"command":cmd,"description":"hud"}).to_string()}}),
            );
            emit("content_block_stop", json!({"index":i}));
        }
    }
    emit(
        "message_delta",
        json!({"delta":{"stop_reason":if commands.is_empty(){"end_turn"}else{"tool_use"},"stop_sequence":null},"usage":{"output_tokens":7}}),
    );
    emit("message_stop", json!({}));
    format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/event-stream\r\nanthropic-ratelimit-unified-status: allowed\r\nanthropic-ratelimit-unified-5h-utilization: 0.25\r\nanthropic-ratelimit-unified-5h-reset: {}\r\nanthropic-ratelimit-unified-7d-utilization: 0.41\r\nanthropic-ratelimit-unified-7d-reset: {}\r\nContent-Length: {}\r\n\r\n{body}",
        now + 5400,
        now + 259200,
        body.len()
    )
}
#[derive(Default, Debug)]
enum Step {
    #[default]
    Prompt,
    Doctor(usize),
    Permissions(usize),
    InvalidPrompt,
    Done,
}

#[derive(Default)]
struct Api {
    seq: usize,
    step: Step,
    bin: Option<PathBuf>,
}
impl Api {
    fn commands(&mut self, messages: &Value) -> Vec<String> {
        self.seq += 1;
        let Some(bin) = &self.bin else { return vec![] };
        let bin = bin.to_string_lossy();
        let result = |seq: usize, index: usize| {
            let id = format!("toolu_{seq}_{index}");
            messages
                .as_array()?
                .iter()
                .flat_map(|msg| msg["content"].as_array().into_iter().flatten())
                .find(|b| b["type"] == "tool_result" && b["tool_use_id"] == id)
        };
        match self.step {
            Step::Prompt => {
                let prompt = messages.to_string();
                if prompt.contains("is my status line set up?") {
                    if !prompt.contains("Run `hud doctor` first.") || !prompt.contains(bin.as_ref())
                    {
                        self.step = Step::InvalidPrompt;
                        return vec![];
                    }
                    self.step = Step::Doctor(self.seq);
                    return vec![format!("\"{bin}\" doctor")];
                }
            }
            Step::Doctor(seq) => {
                if let Some(block) = result(seq, 0)
                    && block["is_error"] != true
                    && block["content"].to_string().contains("findings")
                {
                    self.step = Step::Permissions(self.seq);
                    return vec![
                        format!("\"{bin}\" preview --width 60"),
                        format!("\"{bin}\" set display.showTools=true"),
                    ];
                }
            }
            Step::Permissions(seq) => {
                if let (Some(preview), Some(write)) = (result(seq, 0), result(seq, 1))
                    && preview["is_error"] != true
                    && preview["content"]
                        .to_string()
                        .contains("Preview at 60 columns")
                    && write["is_error"] == true
                    && ["approval", "permission"]
                        .iter()
                        .any(|word| write["content"].to_string().to_lowercase().contains(word))
                {
                    self.step = Step::Done;
                }
            }
            _ => {}
        }
        vec![]
    }
}
fn handle(mut stream: TcpStream, state: &Mutex<Api>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    let mut r = BufReader::new(&stream);
    let mut request = String::new();
    r.read_line(&mut request)?;
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse()?;
        }
    }
    ensure!(len <= 16 << 20, "large mock request");
    let mut data = vec![0; len];
    r.read_exact(&mut data)?;
    let body = serde_json::from_slice::<Value>(&data).unwrap_or_default();
    let simple = |status: &str, v: Value| {
        let data = v.to_string();
        format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
            data.len()
        )
    };
    let answer = if request.starts_with("POST /v1/messages/count_tokens") {
        simple("200 OK", json!({"input_tokens":42}))
    } else if request.starts_with("POST /v1/messages") {
        let mut state = state.lock().unwrap();
        if body["stream"] == true {
            let commands = state.commands(&body["messages"]);
            reply(
                body["model"].as_str().unwrap_or("claude-sonnet-5-5"),
                state.seq,
                &commands,
            )
        } else {
            simple(
                "200 OK",
                json!({"id":"msg_0","type":"message","role":"assistant","model":body["model"],"content":[{"type":"text","text":"mock reply"}],"stop_reason":"end_turn","usage":{"input_tokens":1200,"output_tokens":7}}),
            )
        }
    } else {
        simple("404 Not Found", json!({"type":"error"}))
    };
    stream.write_all(answer.as_bytes())?;
    Ok(())
}
pub fn mock() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = thread::spawn(move || handle(listener.accept()?.0, &Mutex::new(Api::default())));
    let mut client = TcpStream::connect(addr)?;
    client
        .write_all(b"POST /v1/messages HTTP/1.1\r\nContent-Length: 15\r\n\r\n{\"stream\":true}")?;
    let mut response = String::new();
    client.read_to_string(&mut response)?;
    server.join().unwrap()?;
    print!("{response}");
    Ok(())
}

static STYLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\x1b\[([0-9;]*)m|\x1b\]8;(id=[^;\p{Cc}]*)?;([^\p{Cc}]*)\x1b\\").unwrap()
});

fn checked_row(line: &str, pane: bool) -> Result<String> {
    let mut open = false;
    for cap in STYLE.captures_iter(line) {
        if let Some(target) = cap.get(3) {
            let target = target.as_str();
            ensure!(pane || cap.get(2).is_none(), "unexpected link parameters");
            if target.is_empty() {
                ensure!(open, "unmatched link close");
                open = false;
            } else {
                ensure!(
                    !open && url::Url::parse(target).is_ok_and(|u| u.scheme() == "file"),
                    "unsafe link"
                );
                open = true;
            }
        }
    }
    ensure!(!open, "unclosed link");
    let plain = STYLE.replace_all(line, "");
    ensure!(!plain.chars().any(char::is_control) && !line.chars().any(|c|matches!(c,'\u{61c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{206f}')),"unsafe control sequence");
    ensure!(
        plain.width() <= if pane { 100 } else { 96 },
        "wide terminal row"
    );
    Ok(plain.into_owned())
}

fn launcher(raw: &str) -> Result<()> {
    let mut context = false;
    for row in raw.split('\n') {
        context |= checked_row(row, false)?.contains("Context");
    }
    ensure!(context, "missing launcher context");
    Ok(())
}

fn html(text: &str) -> String {
    let mut page = String::from(
        "<!doctype html><meta charset=utf-8><title>Claude HUD terminal</title><style>body{background:#161b22;color:#e6edf3}pre{font:14px/18px monospace}.dim{opacity:.65}.bold{font-weight:bold}",
    );
    for (i, color) in [
        "1e1e1e", "e05561", "8cc265", "d18f52", "4aa5f0", "c162de", "42b3c2", "e6e6e6", "5c6370",
        "ff616e", "a5e075", "f0a45d", "4dc4ff", "de73ff", "4cd1e0", "ffffff",
    ]
    .iter()
    .enumerate()
    {
        page.push_str(&format!(".fg{i}{{color:#{color}}}"));
    }
    page.push_str("</style><pre>");
    let escape = |s: &str| {
        s.chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect::<String>()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut start = 0;
    let mut styled = false;
    let mut fg = String::new();
    let mut weight = "";
    for cap in STYLE.captures_iter(text) {
        let m = cap.get(0).unwrap();
        page.push_str(&escape(&text[start..m.start()]));
        start = m.end();
        if let Some(sgr) = cap.get(1) {
            if styled {
                page.push_str("</span>");
            }
            for code in sgr
                .as_str()
                .split(';')
                .map(|v| v.parse::<u8>().unwrap_or_default())
            {
                match code {
                    0 => {
                        fg.clear();
                        weight = ""
                    }
                    1 => weight = "bold",
                    2 => weight = "dim",
                    22 => weight = "",
                    30..=37 => fg = format!("fg{}", code - 30),
                    90..=97 => fg = format!("fg{}", code - 82),
                    39 => fg.clear(),
                    _ => {}
                }
            }
            styled = !fg.is_empty() || !weight.is_empty();
            if styled {
                page.push_str(&format!("<span class=\"{fg} {weight}\">"));
            }
        }
    }
    page.push_str(&escape(&text[start..]));
    if styled {
        page.push_str("</span>");
    }
    page.push_str("</pre>");
    page
}

fn save_screen(text: &str, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    fs::write(out.join("screen.ans"), text)?;
    fs::write(out.join("screen.html"), html(text))?;
    Ok(())
}

pub fn screen(text: &str, out: &Path, p95: u128) -> Result<()> {
    save_screen(text, out)?;
    ensure!(p95 < 300, "status line p95 {p95} ms exceeds budget");
    let lines: Vec<_> = text.split('\n').collect();
    let start = lines
        .iter()
        .rposition(|line| STYLE.replace_all(line, "").contains("────────────────────"))
        .map_or(0, |i| i + 1);
    let block = &lines[start..];
    let last = |label: &str| {
        block
            .iter()
            .rposition(|line| STYLE.replace_all(line, "").contains(label))
    };
    let context = last("Context").context("missing HUD context row")?;
    // Usage has its own row after context unless the two are merged.
    let end = last("Usage ").map_or(context, |usage| usage.max(context));
    let mut rows = Vec::new();
    for line in &block[..=end] {
        let plain = checked_row(line, true)?;
        if !plain.trim().is_empty() {
            rows.push(plain);
        }
    }
    ensure!(
        rows.len() >= 2 && regex::Regex::new(r"\[[^\]]+\].*proj.*git:\(main\)")?.is_match(&rows[0]),
        "missing model, project or branch on first HUD row"
    );
    ensure!(
        rows.iter().any(|l| l
            .split_once("Usage ")
            .is_some_and(|(_, tail)| tail.contains("25%"))),
        "missing usage"
    );
    Ok(())
}

#[cfg(unix)]
fn isolated_path(root: &Path, claude: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::symlink;
    let dir = root.join("bare-bin");
    fs::create_dir(&dir)?;
    symlink(claude, dir.join("claude"))?;
    // Never add a host directory to PATH: the runner itself may have Node installed.
    for name in [
        "sh", "bash", "git", "tmux", "cat", "pwd", "uname", "env", "which", "id", "ps", "date",
        "head", "tail", "tr", "grep", "sed", "awk", "cut", "sort", "readlink", "realpath",
        "dirname", "basename", "ls", "find", "mkdir", "rm", "mv", "cp", "chmod", "touch", "mktemp",
        "sleep", "wc", "xargs", "printf", "test", "diff",
    ] {
        if let Some(exe) = ["/usr/bin", "/bin"]
            .iter()
            .map(|p| Path::new(p).join(name))
            .find(|p| p.is_file())
        {
            symlink(exe, dir.join(name))?;
        }
    }
    Ok(dir)
}
#[cfg(not(unix))]
fn isolated_path(_: &Path, _: &Path) -> Result<PathBuf> {
    bail!("Linux required")
}

fn latency(times: &mut [u128; 40]) -> u128 {
    times.sort_unstable();
    times[38]
}
fn checked(cmd: &mut Command) -> Result<String> {
    let r = cmd.output()?;
    ensure!(
        r.status.success(),
        "{}: {}",
        cmd.get_program().to_string_lossy(),
        String::from_utf8_lossy(&r.stderr)
    );
    Ok(String::from_utf8_lossy(&r.stdout).into_owned())
}
fn loopback_only(dev: &str) -> bool {
    let mut lines = dev.lines();
    if !lines.next().is_some_and(|s| {
        s.split_whitespace()
            .eq(["Inter-|", "Receive", "|", "Transmit"])
    }) || !lines
        .next()
        .is_some_and(|s| s.trim_start().starts_with("face |bytes"))
    {
        return false;
    }
    let Some(("lo", counters)) = lines.next().and_then(|s| s.trim().split_once(':')) else {
        return false;
    };
    let mut fields = counters.split_whitespace();
    fields.clone().count() == 16
        && fields.all(|s| s.parse::<u64>().is_ok())
        && lines.next().is_none()
}

/// CI runs this with only the loopback device in a private Linux network namespace.
pub fn integration(base: &Path, package: &Path, out: &Path) -> Result<()> {
    ensure!(
        cfg!(target_os = "linux") && cfg!(target_arch = "x86_64"),
        "Linux x86-64 required"
    );
    ensure!(
        loopback_only(&fs::read_to_string("/proc/self/net/dev")?),
        "requires isolated network"
    );
    let bin = base.canonicalize()?.join("claude");
    ensure!(bin.is_file(), "prepare the pinned Claude Code first");
    let work = tempfile::tempdir()?;
    let home = work.path().join("my plugins");
    let proj = home.join("proj");
    fs::create_dir_all(&proj)?;
    fs::write(
        home.join(".claude.json"),
        serde_json::to_vec(
            &json!({"hasCompletedOnboarding":true,"projects":{proj.to_string_lossy().as_ref():{"hasTrustDialogAccepted":true}}}),
        )?,
    )?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let state = Arc::new(Mutex::new(Api::default()));
    let service = state.clone();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let api = service.clone();
            thread::spawn(move || {
                let _ = handle(s, &api);
            });
        }
    });
    let path = isolated_path(work.path(), &bin)?;
    let command = |exe: &str| {
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .env("PATH", &path)
            .env("HOME", &home)
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("TZ", "UTC")
            .env("TMUX_TMPDIR", work.path())
            .env("ANTHROPIC_BASE_URL", &url)
            .env("CLAUDE_CODE_OAUTH_TOKEN", "sk-ant-oat01-fake-e2e-token")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(&proj);
        for key in [
            "DISABLE_AUTOUPDATER",
            "DISABLE_TELEMETRY",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
            "CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL",
        ] {
            cmd.env(key, "1");
        }
        cmd
    };
    checked(command("git").args(["init", "-q", "-b", "main"]))?;
    checked(command("git").args([
        "-c",
        "user.name=e2e",
        "-c",
        "user.email=test@example.com",
        "commit",
        "--allow-empty",
        "-qm",
        "test",
    ]))?;
    checked(
        command("claude")
            .args(["plugin", "marketplace", "add"])
            .arg(package.canonicalize()?),
    )?;
    checked(command("claude").args(["plugin", "install", "claude-hud@claude-hud"]))?;
    let cache = home.join(".claude/plugins/cache/claude-hud/claude-hud");
    let installed = fs::read_dir(cache)?
        .flatten()
        .map(|d| d.path().join("bin/x86_64-unknown-linux-gnu/claude-hud"))
        .find(|p| p.is_file())
        .context("plugin did not install")?;
    checked(command(installed.to_str().unwrap()).arg("install"))?;
    let settings: Value = serde_json::from_slice(&fs::read(home.join(".claude/settings.json"))?)?;
    let line = settings["statusLine"]["command"]
        .as_str()
        .context("no installed command")?;
    let tmux = |args: &[&str]| {
        checked(
            command("tmux")
                .args(["-L", "hud-e2e", "-f", "/dev/null"])
                .args(args),
        )
    };
    let wait = |s: &str| -> Result<String> {
        for _ in 0..120 {
            let text = tmux(&["capture-pane", "-p", "-t", "t"])?;
            if text.contains(s) {
                return Ok(text);
            }
            thread::sleep(Duration::from_millis(250));
        }
        bail!("timeout awaiting {s}");
    };
    tmux(&[
        "new-session",
        "-d",
        "-s",
        "t",
        "-x",
        "100",
        "-y",
        "24",
        "claude",
    ])?;
    let result = (|| -> Result<String> {
        wait("Context")?;
        tmux(&["send-keys", "-t", "t", "say hi", "Enter"])?;
        wait("mock reply")?;
        wait("Usage")?;
        tmux(&["capture-pane", "-e", "-p", "-t", "t"])
    })();
    let capture = match &result {
        Ok(screen) => save_screen(screen, out),
        Err(_) => tmux(&["capture-pane", "-e", "-p", "-t", "t"]).and_then(|s| save_screen(&s, out)),
    };
    let _ = tmux(&["kill-server"]);
    let terminal = result?;
    capture?;
    let input=json!({"cwd":proj,"model":{"display_name":"Sonnet 5.5"},"context_window":{"used_percentage":4,"context_window_size":200000},"rate_limits":{"five_hour":{"used_percentage":25,"resets_at":chrono::Utc::now().timestamp()+5400}}}).to_string();
    let mut times = [0; 40];
    for i in 0..43 {
        let start = Instant::now();
        let mut child = command("sh")
            .args(["-c", line])
            .env("COLUMNS", "100")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(input.as_bytes())?;
        let r = child.wait_with_output()?;
        ensure!(r.status.success(), "installed launcher failed");
        if i >= 3 {
            times[i - 3] = (start.elapsed().as_secs_f64() * 1000.).round() as u128;
        }
        launcher(std::str::from_utf8(&r.stdout)?)?;
    }
    let p95 = latency(&mut times);
    screen(&terminal, out, p95)?;
    // Claude Code runs a local marketplace's skill from its own directory, not the plugin cache.
    state.lock().unwrap().bin = Some(
        package
            .canonicalize()?
            .join("bin/x86_64-unknown-linux-gnu/claude-hud"),
    );
    checked(command("claude").env("TERM", "dumb").args([
        "-p",
        "/hud is my status line set up?",
        "--output-format",
        "text",
    ]))?;
    let state = state.lock().unwrap();
    ensure!(
        matches!(state.step, Step::Done),
        "/hud read-only skill check failed at {:?}",
        state.step
    );
    println!("Claude Code {VERSION}, status line p95 {p95} ms, read-only skill verified");
    Ok(())
}

pub fn screenshot(out: &Path) -> Result<()> {
    ensure!(out.join("screen.html").is_file(), "missing screen.html");
    let out = out.canonicalize()?;
    let chrome = std::env::var("CHROME").unwrap_or_else(|_| "google-chrome".into());
    checked(
        Command::new(chrome)
            .args([
                "--headless",
                "--disable-gpu",
                "--hide-scrollbars",
                "--window-size=1024,500",
            ])
            .arg(format!("--screenshot={}", out.join("screen.png").display()))
            .arg(format!("file://{}", out.join("screen.html").display())),
    )?;
    ensure!(
        out.join("screen.png").metadata()?.len() > 0,
        "no screenshot"
    );
    Ok(())
}

#[test]
fn network_namespace_must_have_exactly_loopback() {
    let lo = "Inter-| Receive | Transmit\n face |bytes packets\n    lo: 1 2 3 0 0 0 0 0 1 2 3 0 0 0 0 0\n";
    assert!(loopback_only(lo));
    assert!(!loopback_only(""));
    assert!(!loopback_only(&lo.replace("1 2 3", "invalid")));
    assert!(!loopback_only(&format!("{lo} eth0: 0 0 0\n")));
    assert!(!loopback_only(&format!("{lo} malformed\n")));
}

#[test]
fn two_slow_samples_fail_the_status_line_budget() {
    let mut times = [10; 40];
    times[0] = 400;
    assert_eq!(latency(&mut times), 10);
    times[0] = 300;
    assert_eq!(latency(&mut times), 300);
}

#[test]
fn raw_status_line_links_must_close_on_the_same_line() {
    let open = "\x1b]8;;file:///tmp\x1b\\";
    let close = "\x1b]8;;\x1b\\";
    assert!(launcher(&format!("{open}Context{close}\n")).is_ok());
    assert!(launcher(&format!("{open}Context\n{close}")).is_err());
    assert!(launcher("Context\x1b[2J").is_err());
    assert!(launcher(&format!("Context{}", "界".repeat(45))).is_err());
}

#[cfg(unix)]
#[test]
fn isolated_path_has_shell_and_no_node() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = isolated_path(tmp.path(), Path::new("/bin/sh")).unwrap();
    assert!(
        Command::new("sh")
            .env_clear()
            .env("PATH", dir)
            .args([
                "-c",
                "command -v claude && command -v git && ! command -v node && ! command -v npm"
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn skill_requires_expanded_prompt_and_successful_doctor_then_preview() {
    let bin = "/my plugins/bin/x86_64-unknown-linux-gnu/claude-hud";
    let prompt = json!([{"role":"user","content":format!("Run `hud doctor` first. {bin} The user asked: is my status line set up?")}]);
    let api = || Api {
        bin: Some(bin.into()),
        ..Default::default()
    };
    let mut fake = api();
    assert!(
        fake.commands(&json!([{"content":"is my status line set up?"}]))
            .is_empty()
    );
    assert!(fake.commands(&prompt).is_empty());
    for error in [true, false] {
        let mut state = api();
        assert_eq!(state.commands(&prompt), [format!("\"{bin}\" doctor")]);
        let result = |id: &str, text: &str, failed: bool| json!({"type":"tool_result","tool_use_id":id,"content":text,"is_error":failed});
        let doctor = json!([{"content":[result("toolu_1_0","findings",false)]}]);
        let commands = state.commands(&doctor);
        assert_eq!(
            commands,
            [
                format!("\"{bin}\" preview --width 60"),
                format!("\"{bin}\" set display.showTools=true")
            ]
        );
        state.commands(&json!([{"content":[result("toolu_2_0","Preview at 60 columns",error),result("toolu_2_1","permission denied",true)]}]));
        assert_eq!(matches!(state.step, Step::Done), !error);
    }
}
