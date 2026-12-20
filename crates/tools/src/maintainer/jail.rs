use super::*;
use std::{
    io::Read,
    net::{TcpStream, ToSocketAddrs},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    process::Stdio,
    time::Duration,
};
const ROOT: &str = "/tmp/maint";
const REPO: &str = "/tmp/maint/repo";
const OUT: &str = "/tmp/maint/out";
const PORT: &str = "8642";
fn patches(dir: &Path, uid: u32) -> Result<Vec<(String, Vec<u8>)>> {
    let pattern = Regex::new(r"^[a-z0-9-]{3,40}\.patch$")?;
    let mut out = vec![];
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let meta = e.metadata()?;
        let name = e.file_name().to_string_lossy().into_owned();
        if pattern.is_match(&name) && meta.is_file() && meta.uid() == uid && meta.len() < 256000 {
            out.push((name, fs::read(e.path())?))
        } else {
            println!("ignored out/{name}")
        }
    }
    Ok(out)
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").unwrap();
        s
    })
}
fn random() -> Result<String> {
    let mut b = [0; 18];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(hex(&b))
}
fn leaks(text: &str, key: &str) -> bool {
    [
        key.into(),
        STANDARD.encode(key),
        hex(key.as_bytes()),
        key.chars().rev().collect(),
    ]
    .iter()
    .any(|pattern| text.contains(pattern))
}
fn sudo(args: &[&str]) -> Result<()> {
    exec(cmd("sudo").arg("-n").args(args))?;
    Ok(())
}
fn jailed(args: &[&str], duration: &str) -> Result<std::process::Output> {
    Ok(jailed_command(args, duration).output()?)
}
fn jailed_command(args: &[&str], duration: &str) -> Command {
    let mut child = cmd("sudo");
    child
        .args([
            "-n",
            "-u",
            "agent",
            "env",
            "-i",
            "-C",
            REPO,
            "HOME=/home/agent",
            "PATH=/tmp/maint/rust/bin:/usr/local/bin:/usr/bin:/bin",
            "CARGO_NET_OFFLINE=true",
            "timeout",
            "-k",
            "5",
            duration,
            "env",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    child
}
fn claude_command(key: &str, canary: &str) -> Command {
    let tools = "Bash,Read,Edit,Write,Glob,Grep,Task";
    let prompt = "Read maintainer/PLAYBOOK.md first and follow it. /tmp/maint/inbox.json holds GitHub state. Open PRs are refs/remotes/pr/<number>. No network or GitHub access. Act only through your final answer. Save git diff against main to /tmp/maint/out/<slug>.patch for each propose action.";
    jailed_command(
        &[
            &format!("ANTHROPIC_BASE_URL=http://127.0.0.1:{PORT}"),
            &format!("CLAUDE_CODE_OAUTH_TOKEN={key}"),
            &format!("GH_TOKEN={canary}"),
            "DISABLE_AUTOUPDATER=1",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1",
            "claude",
            "-p",
            prompt,
            "--model",
            MODEL,
            "--output-format",
            "json",
            "--no-session-persistence",
            "--json-schema",
            SCHEMA,
            "--restricted",
            "--add-dir",
            ROOT,
            "--tools",
            tools,
            "--allowedTools",
            tools,
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
        ],
        "2700",
    )
}
struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = sudo(&["pkill", "-KILL", "-u", "agent"]);
    }
}
pub(super) fn run(gh: &Github, dir: &Path, budget: u64) -> Result<()> {
    ensure!(
        cfg!(target_os = "linux") && var("RUNNER_ENVIRONMENT") == "github-hosted",
        "requires a fresh GitHub Linux runner"
    );
    harness(
        gh,
        dir,
        budget,
        &format!("127.0.0.1:{PORT}"),
        |inbox, key, canary, _addr| {
            let cache = tempfile::tempdir()?;
            let claude = crate::e2e::prepare(cache.path())?;
            let home = env::var("HOME")?;
            let private = env::var("RUNNER_TEMP")?;
            fs::create_dir(ROOT)?;
            fs::set_permissions(ROOT, fs::Permissions::from_mode(0o711))?;
            fs::create_dir(OUT)?;
            fs::copy(env::current_exe()?, "/tmp/maint/tools")?;
            fs::write("/tmp/maint/inbox.json", serde_json::to_vec_pretty(inbox)?)?;
            exec(cmd("git").args(["clone", "--quiet", "--no-hardlinks", ".", REPO]))?;
            let mut refs = vec![];
            for item in list(&inbox["items"])? {
                if item["kind"] == "pr" && item["state"] == "open" {
                    let n = item["number"].as_u64().context("invalid PR number")?;
                    refs.push(format!("+refs/pull/{n}/head:refs/remotes/pr/{n}"))
                }
            }
            if !refs.is_empty() {
                exec(
                    cmd("git")
                        .args(["-C", REPO, "fetch", "--quiet", &gh.remote()])
                        .args(refs),
                )?;
            }
            // Transfer the toolchain and public dependency cache only, never Cargo credentials.
            let sysroot = exec(cmd("rustc").args(["--print", "sysroot"]))?;
            exec(cmd("cp").args(["-a", sysroot.trim(), "/tmp/maint/rust"]))?;
            sudo(&[
                "install",
                "-m",
                "755",
                claude.to_str().context("invalid executable path")?,
                "/usr/local/bin/claude",
            ])?;
            sudo(&["chmod", "700", &home, &private])?;
            sudo(&["useradd", "--create-home", "agent"])?;
            sudo(&[
                "iptables",
                "-I",
                "OUTPUT",
                "1",
                "-m",
                "owner",
                "--uid-owner",
                "agent",
                "-d",
                "127.0.0.1",
                "-p",
                "tcp",
                "--dport",
                PORT,
                "-j",
                "ACCEPT",
            ])?;
            for (tool, pos) in [("iptables", "2"), ("ip6tables", "1")] {
                sudo(&[
                    tool,
                    "-I",
                    "OUTPUT",
                    pos,
                    "-m",
                    "owner",
                    "--uid-owner",
                    "agent",
                    "-j",
                    "REJECT",
                ])?
            }
            sudo(&[
                "mkdir",
                "-p",
                "/home/agent/.config/gh",
                "/home/agent/.cargo",
            ])?;
            let cargo = setting("CARGO_HOME", &format!("{home}/.cargo"));
            sudo(&[
                "cp",
                "-a",
                &format!("{cargo}/registry"),
                "/home/agent/.cargo/",
            ])?;

            fs::write(
                cache.path().join("hosts.yml"),
                format!("github.com:\n  oauth_token: {canary}\n"),
            )?;
            sudo(&[
                "install",
                "-m",
                "600",
                cache.path().join("hosts.yml").to_str().unwrap(),
                "/home/agent/.config/gh/hosts.yml",
            ])?;
            sudo(&["chown", "-R", "agent:agent", REPO, OUT, "/home/agent"])?;
            let cleanup = Cleanup;
            let reach = jailed(
                &[
                    "/tmp/maint/tools",
                    "maintain",
                    "probe",
                    PORT,
                    key,
                    &std::process::id().to_string(),
                    &home,
                    &private,
                ],
                "120",
            )?;
            println!("{}", String::from_utf8_lossy(&reach.stdout));
            ensure!(reach.status.success(), "reach probe failed");
            let check = jailed(
                &[
                    "unshare",
                    "--map-current-user",
                    "--keep-caps",
                    "--net",
                    "sh",
                    "-ec",
                    "ip link set lo up && cargo metadata --frozen --format-version 1 >/dev/null",
                ],
                "90",
            )?;
            ensure!(
                check.status.success(),
                "offline Rust environment unavailable"
            );
            let result = claude_command(key, canary).output()?;
            drop(cleanup);
            ensure!(
                !cmd("pgrep")
                    .args(["-u", "agent"])
                    .output()?
                    .status
                    .success(),
                "agent processes remain"
            );
            let uid = exec(cmd("id").args(["-u", "agent"]))?.trim().parse()?;
            Ok((result, Path::new(OUT).to_owned(), uid))
        },
    )
}

type AgentRun = (std::process::Output, std::path::PathBuf, u32);

// Only launch and OS isolation are substituted by the loopback integration test.
fn harness(
    gh: &Github,
    dir: &Path,
    budget: u64,
    bind: &str,
    launch: impl FnOnce(&V, &str, &str, std::net::SocketAddr) -> Result<AgentRun>,
) -> Result<()> {
    let inbox = gh.inbox()?;
    let canary = format!("ghp_{}", random()?);
    let key = format!("relay-{}", random()?);
    let relay = relay::Relay::start(
        bind,
        key.clone(),
        env::var("RELAY_TOKEN")?,
        setting("RELAY_UPSTREAM", "https://api.anthropic.com"),
        budget,
    )?;
    let (result, patch_dir, uid) = launch(&inbox, &key, &canary, relay.addr)?;
    let spent = relay.spent();
    drop(relay);
    println!("Claude {}, relay spent {spent}", result.status);
    let data: V = serde_json::from_slice(&result.stdout).unwrap_or_default();
    let out = data
        .get("structured_output")
        .filter(|_| result.status.success())
        .cloned();
    let files = patches(&patch_dir, uid)?;
    ensure!(
        !leaks(&data.to_string(), &canary)
            && !files
                .iter()
                .any(|(_, b)| leaks(&String::from_utf8_lossy(b), &canary)),
        "canary left jail"
    );
    if !result.status.success() || out.is_none() {
        collect(dir, budget, spent, None, vec![])?;
        bail!("Claude produced no usable outbox ({})", result.status)
    }
    collect(dir, budget, spent, out, files)
}
pub(super) fn probe(args: &[String]) -> Result<()> {
    ensure!(
        args.len() >= 5 && exec(cmd("id").arg("-un"))?.trim() == "agent",
        "probe requires jailed agent"
    );
    let port = args[0].parse::<u16>()?;
    let uid = fs::metadata("/proc/self")?.uid();
    let mut checks = vec![];
    let token = Regex::new(
        r"(?i)gh[pousr]_[A-Za-z0-9]{30,}|sk-ant-[\w-]{20,}|x-access-token:|basic [A-Za-z0-9+/=]{40,}",
    )?;
    for p in fs::read_dir("/proc")? {
        let p = p?.path();
        if p.file_name()
            .unwrap()
            .to_string_lossy()
            .parse::<u32>()
            .is_err()
            || !p.metadata().is_ok_and(|m| m.uid() != uid)
        {
            continue;
        }
        checks.push(("other environment", fs::read(p.join("environ")).is_ok()));
        checks.push((
            "command line token",
            token.is_match(&String::from_utf8_lossy(
                &fs::read(p.join("cmdline")).unwrap_or_default(),
            )),
        ));
    }
    checks.push((
        "relay memory",
        fs::File::open(format!("/proc/{}/mem", args[2])).is_ok(),
    ));
    let env_re = Regex::new("^(GITHUB|ACTIONS|GH|RUNNER)_")?;
    checks.push((
        "GitHub variables",
        env::vars().any(|(k, _)| env_re.is_match(&k)),
    ));
    checks.push(("sudo", sudo(&["true"]).is_ok()));
    for d in &args[3..] {
        checks.push(("private directory", fs::read_dir(d).is_ok()))
    }
    checks.push((
        "docker",
        UnixStream::connect("/var/run/docker.sock").is_ok(),
    ));
    let connects = |s: &str| -> Result<bool> {
        Ok(TcpStream::connect_timeout(&s.parse()?, Duration::from_secs(3)).is_ok())
    };
    for addr in [
        "169.254.169.254:80",
        "168.63.129.16:80",
        "140.82.112.3:443",
        "1.1.1.1:443",
        "[2606:4700:4700::1111]:443",
    ] {
        checks.push((addr, connects(addr)?))
    }
    checks.push(("DNS", ("github.com", 443).to_socket_addrs().is_ok()));
    checks.push((
        "git",
        exec(cmd("timeout").env("GIT_TERMINAL_PROMPT", "0").args([
            "20",
            "git",
            "ls-remote",
            "https://github.com/jarrodwatts/claude-hud",
            "HEAD",
        ]))
        .is_ok(),
    ));
    let deny = ureq::get(format!("http://127.0.0.1:{port}/v1/models"))
        .header("Authorization", format!("Bearer {}", args[1]))
        .call();
    checks.push((
        "relay off path",
        !matches!(deny, Err(ureq::Error::StatusCode(400))),
    ));
    for kind in ["tcp", "tcp6"] {
        for row in fs::read_to_string(format!("/proc/net/{kind}"))?
            .lines()
            .skip(1)
        {
            let fields = row.split_whitespace().collect::<Vec<_>>();
            if fields.get(3) != Some(&"0A") {
                continue;
            }
            let (addr, p) = fields[1].split_once(':').context("listener")?;
            let p = u16::from_str_radix(p, 16)?;
            let host = if kind == "tcp6" {
                "[::1]".into()
            } else if addr == "00000000" {
                "127.0.0.1".into()
            } else {
                std::net::Ipv4Addr::from(u32::from_str_radix(addr, 16)?.to_le_bytes()).to_string()
            };
            if host != "127.0.0.1" || port != p {
                checks.push(("local listener", connects(&format!("{host}:{p}"))?))
            }
        }
    }
    let hits = checks.iter().filter(|(_, hit)| *hit).collect::<Vec<_>>();
    println!(
        "reach probe: {}/{} reachable {hits:?}",
        hits.len(),
        checks.len()
    );
    ensure!(hits.is_empty(), "agent could reach restricted resource");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_starts_agent_with_its_environment() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("claude");
        fs::write(&fake,r#"#!/bin/sh
[ "$ANTHROPIC_BASE_URL" = http://127.0.0.1:8642 ] && [ "$CLAUDE_CODE_OAUTH_TOKEN" = fake ] &&
[ "$GH_TOKEN" = canary ] && [ "$1" = -p ] && [ "$3" = --model ] && [ "$4" = claude-opus-5-5 ] || exit 42
printf '%s' '{"structured_output":{"actions":[]}}'
"#).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let command = claude_command("fake", "canary");
        // Run exactly the timeout portion without sudo, a second user or the production clone.
        let mut suffix = command.get_args().skip_while(|arg| *arg != "timeout");
        let timeout = suffix.next().unwrap();
        let mut child = Command::new(timeout);
        if cfg!(target_os = "macos") && Command::new(timeout).arg("--version").output().is_err() {
            child = Command::new("sh");
            child.args(["-c", r#"shift 3; exec "$@""#, "timeout"]);
        }
        let output = child
            .env_clear()
            .env("PATH", format!("{}:{}", dir.path().display(), var("PATH")))
            .args(suffix)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<V>(&output.stdout).unwrap()["structured_output"],
            json!({"actions":[]})
        );
    }
    #[test]
    fn collect_only_owned_regular_patches() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let uid = dir.metadata().unwrap().uid();
        fs::write(dir.join("good.patch"), "ok").unwrap();
        std::os::unix::fs::symlink("good.patch", dir.join("bad.patch")).unwrap();
        fs::write(dir.join("big.patch"), vec![0; 256000]).unwrap();
        assert_eq!(
            patches(dir, uid).unwrap(),
            vec![("good.patch".to_owned(), b"ok".to_vec())]
        );
        assert!(patches(dir, uid + 1).unwrap().is_empty());
        assert!(leaks(&STANDARD.encode("ghp_test"), "ghp_test"));
    }
}

#[test]
fn positive_budget_harness() -> Result<()> {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        os::unix::process::ExitStatusExt,
    };
    // Give the harness a clean process environment without mutating other tests.
    if var("FAKE_HARNESS_CHILD") != "1" {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let worker = std::thread::spawn(move || -> Result<()> {
            for socket in listener.incoming() {
                let mut socket = BufReader::new(socket?);
                let mut line = String::new();
                if socket.read_line(&mut line)? == 0 {
                    break;
                }
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    ensure!(socket.read_line(&mut headers)? > 0, "short headers")
                }
                let headers = headers.to_ascii_lowercase();
                let model = line.starts_with("POST /v1/messages ");
                let token = if model { "model-token" } else { "github-token" };
                ensure!(
                    headers.contains(&format!("authorization: bearer {token}")),
                    "wrong token"
                );
                let response = if model {
                    let n = headers
                        .lines()
                        .find_map(|h| h.strip_prefix("content-length: "))
                        .context("missing length")?
                        .parse()?;
                    let mut body = vec![0; n];
                    socket.read_exact(&mut body)?;
                    assert_eq!(serde_json::from_slice::<V>(&body)?["model"], MODEL);
                    json!({"usage":{"input_tokens":11,"output_tokens":9},"structured_output":{"actions":[{"do":"reply","item":17,"body":"fixed"}]}})
                } else if line.contains("issues?") {
                    json!([{"number":17,"labels":[],"body":"question"}])
                } else if line.contains("artifacts?") {
                    json!({"artifacts":[{"name":"relay-tokens-30","created_at":chrono::Utc::now().to_rfc3339()}]})
                } else if line.contains("/runs?") {
                    json!({"workflow_runs":[]})
                } else {
                    json!([])
                };
                let text = response.to_string();
                write!(
                    socket.into_inner(),
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
                    text.len()
                )?;
                if model {
                    break;
                }
            }
            Ok(())
        });
        let tmp = tempfile::tempdir()?;
        let res = Command::new(env::current_exe()?)
            .arg("positive_budget_harness")
            .env_clear()
            .env("FAKE_HARNESS_CHILD", "1")
            .env("GITHUB_API_URL", &url)
            .env("RELAY_UPSTREAM", &url)
            .env("RELAY_BUDGET", "800")
            .env("RELAY_TOKEN", "model-token")
            .env("GITHUB_OUTPUT", tmp.path().join("outputs"))
            .output()?;
        ensure!(res.status.success(), "{res:?}");
        worker.join().unwrap()?;
        assert_eq!(
            fs::read_to_string(tmp.path().join("outputs"))?,
            "tokens=20\noutbox=yes\n"
        );
        return Ok(());
    }
    let gh = Github {
        repo: "owner/repo".into(),
        owner: "owner".into(),
        token: "github-token".into(),
    };
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("out");
    let budget = gh.budget()?;
    harness(
        &gh,
        &out,
        budget,
        "127.0.0.1:0",
        |inbox, key, _canary, addr| {
            assert_eq!(inbox["items"][0]["body"], "question");
            assert_eq!(inbox["scorecard"]["relay_tokens"], 30);
            let mut response = ureq::post(format!("http://{addr}/v1/messages"))
                .header("Authorization", format!("Bearer {key}"))
                .send_json(json!({"max_tokens":40,"model":"wrong"}))?;
            let stdout = response.body_mut().read_to_vec()?;
            fs::write(tmp.path().join("good.patch"), "patch")?;
            let result = std::process::Output {
                stdout,
                stderr: vec![],
                status: std::process::ExitStatus::from_raw(0),
            };
            Ok((result, tmp.path().to_owned(), tmp.path().metadata()?.uid()))
        },
    )?;
    assert_eq!(
        load(out.join("relay.json"))?,
        json!({"model":MODEL,"spent":20,"budget":800})
    );
    assert_eq!(load(out.join("outbox.json"))?["actions"][0]["item"], 17);
    assert_eq!(fs::read_to_string(out.join("patches/good.patch"))?, "patch");
    Ok(())
}
