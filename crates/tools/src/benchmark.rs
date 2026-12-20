//! Process-level benchmarks. Each timed sample includes startup and shutdown.
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    time::Instant,
};
fn summary(values: &mut [f64]) -> Result<(f64, f64)> {
    ensure!(
        !values.is_empty() && values.iter().all(|v| v.is_finite() && *v >= 0.),
        "invalid samples"
    );
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Ok((
        (values[(n - 1) / 2] + values[n / 2]) / 2.,
        values[(n * 95).div_ceil(100) - 1],
    ))
}
fn isolate(cmd: &mut Command, home: &std::path::Path, proj: &std::path::Path) {
    cmd.env_clear()
        .current_dir(proj)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("COLUMNS", "100")
        .env("TZ", "UTC")
        .env("LANG", "en_US.UTF-8")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for var in ["PATH", "SystemRoot", "TEMP", "TMP"] {
        if let Some(s) = std::env::var_os(var) {
            cmd.env(var, s);
        }
    }
}
pub fn run(args: &[String]) -> Result<()> {
    if let [flag, s] = args
        && flag == "--summarize"
    {
        let mut v = s
            .split(',')
            .map(str::parse)
            .collect::<Result<Vec<f64>, _>>()?;
        let (m, p) = summary(&mut v)?;
        println!("{m:.1} {p:.1}");
        return Ok(());
    }
    let bin =
        std::path::PathBuf::from(args.first().cloned().unwrap_or_else(|| {
            format!("target/release/claude-hud{}", std::env::consts::EXE_SUFFIX)
        }))
        .canonicalize()
        .context("build the release HUD before benchmarking")?;
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().canonicalize()?;
    let root = home.join(".claude");
    let proj = home.join("project");
    fs::create_dir(&proj)?;
    let mut stdin = json!({"model":{"display_name":"Opus"},"cwd":proj,"context_window":{"used_percentage":45,"context_window_size":200000}});
    println!("scenario\tmedian_ms\tp95_ms\tpeak_rss_bytes");
    for mode in ["default", "git", "long"] {
        if mode == "git" {
            let mut git = Command::new("git");
            isolate(&mut git, &home, &proj);
            ensure!(
                git.args(["init", "-q", "-b", "main"]).status()?.success(),
                "git init failed"
            );
        }
        if mode == "long" {
            let tr = home.join("session.jsonl");
            let mut f = fs::File::create(&tr)?;
            for _ in 0..500 {
                f.write_all(include_bytes!("../../../tests/golden/transcript.jsonl"))?;
                f.write_all(b"\n")?;
            }
            stdin["transcript_path"] = json!(tr);
            fs::write(
                root.join("plugins/claude-hud/config.json"),
                r#"{"display":{"showTools":true,"showAgents":true}}"#,
            )?;
        }
        let bytes = serde_json::to_vec(&stdin)?;
        let mut samples = vec![];
        let mut peak = 0u64;
        for i in 0..=20 {
            let mut cmd = if cfg!(target_os = "macos") {
                let mut c = Command::new("/usr/bin/time");
                c.arg("-l").arg(&bin);
                c
            } else if cfg!(target_os = "linux") && std::path::Path::new("/usr/bin/time").exists() {
                let mut c = Command::new("/usr/bin/time");
                c.args(["-f", "%M maximum resident set size"]).arg(&bin);
                c
            } else {
                Command::new(&bin)
            };
            isolate(&mut cmd, &home, &proj);
            let start = Instant::now();
            let mut proc = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            proc.stdin.take().unwrap().write_all(&bytes)?;
            let out = proc.wait_with_output()?;
            let ms = start.elapsed().as_secs_f64() * 1000.;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let err = String::from_utf8_lossy(&out.stderr);
            ensure!(
                out.status.success() && stdout.contains("Opus") && stdout.contains("45%"),
                "{mode} failed: {stdout} {err}"
            );
            if i == 0 {
                eprintln!("{mode} first run {ms:.1} ms");
                continue;
            }
            let rss = err
                .lines()
                .find(|l| l.contains("maximum resident set size"))
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            samples.push(ms);
            peak = peak.max(rss * if cfg!(target_os = "linux") { 1024 } else { 1 });
        }
        let (m, p) = summary(&mut samples)?;
        println!(
            "{mode}\t{m:.1}\t{p:.1}\t{}",
            if peak > 0 {
                peak.to_string()
            } else {
                "unavailable".into()
            }
        );
    }
    Ok(())
}

#[test]
fn isolated_git_init() {
    let d = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("git");
    cmd.env("GIT_DIR", "outside")
        .env("GIT_WORK_TREE", "outside");
    isolate(&mut cmd, d.path(), d.path());
    assert!(
        !cmd.get_envs()
            .any(|(k, v)| (k == "GIT_DIR" || k == "GIT_WORK_TREE") && v.is_some())
    );
    assert!(
        cmd.get_envs()
            .any(|(k, v)| k == "HOME" && v == Some(d.path().as_os_str()))
    );
}
