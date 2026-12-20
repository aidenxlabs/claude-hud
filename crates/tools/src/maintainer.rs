//! Trusted maintainer entry points. Only ACT receives the App credential.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::{Value as V, json};
use std::{env, fs, io::Write, path::Path, process::Command};
mod act;
mod inbox;
#[cfg(unix)]
mod jail;
#[cfg(any(unix, test))]
mod relay;
const SCHEMA: &str = include_str!("../../../maintainer/outbox.schema.json");
const MODEL: &str = "claude-opus-5-5";
fn var(k: &str) -> String {
    env::var(k).unwrap_or_default()
}
fn setting(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.into())
}
fn list(v: &V) -> Result<&[V]> {
    Ok(v.as_array().context("expected list")?)
}
fn string(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn load(path: impl AsRef<Path>) -> Result<V> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn cmd(bin: &str) -> Command {
    let mut c = Command::new(bin);
    c.env_remove("RELAY_TOKEN")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    c
}
fn exec(c: &mut Command) -> Result<String> {
    let out = c.output()?;
    ensure!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}
struct Github {
    repo: String,
    token: String,
    owner: String,
}
impl Github {
    fn remote(&self) -> String {
        format!(
            "{}/{}",
            setting("GITHUB_SERVER_URL", "https://github.com"),
            self.repo
        )
    }
    fn get(&self, p: &str) -> Result<V> {
        self.api("GET", p, V::Null)
    }
    fn api(&self, m: &str, p: &str, b: V) -> Result<V> {
        let root = setting("GITHUB_API_URL", "https://api.github.com");
        let url = if p.starts_with('/') {
            format!("{root}{p}")
        } else {
            format!("{root}/repos/{}/{p}", self.repo)
        };
        let auth = format!("Bearer {}", self.token);
        macro_rules! req {
            ($r:expr) => {
                $r.header("Authorization", &auth)
                    .header("User-Agent", "claude-hud-act")
                    .header("Accept", "application/vnd.github+json")
            };
        }
        let mut res = match m {
            "GET" => req!(ureq::get(&url)).call(),
            "POST" => req!(ureq::post(&url)).send_json(b),
            "PATCH" => req!(ureq::patch(&url)).send_json(b),
            "DELETE" => req!(ureq::delete(&url)).call(),
            _ => bail!("unknown verb"),
        }?;
        if res.status() == 204 {
            return Ok(V::Null);
        }
        if p.ends_with("/logs") {
            let log = res
                .body_mut()
                .with_config()
                .limit(32 << 20)
                .read_to_string()?;
            return Ok(json!(
                log.chars()
                    .rev()
                    .take(3000)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>()
            ));
        }
        let v: V = res.body_mut().with_config().limit(32 << 20).read_json()?;
        ensure!(v.get("errors").is_none(), "API rejected {p}");
        Ok(v)
    }
}
pub fn run(args: &[String]) -> Result<()> {
    let mode = args
        .first()
        .context("maintain harness|apply|gate|probe")?
        .as_str();
    #[cfg(unix)]
    if mode == "probe" {
        return jail::probe(&args[1..]);
    }
    let harness = mode == "harness";
    ensure!(
        harness || matches!(mode, "apply" | "gate"),
        "unknown maintain mode"
    );
    if var(if harness { "RELAY_TOKEN" } else { "GH_TOKEN" }).is_empty() {
        println!("maintainer inactive: missing token");
        return Ok(());
    }
    let gh = Github {
        repo: env::var("GITHUB_REPOSITORY")?,
        owner: env::var("GITHUB_REPOSITORY_OWNER")?,
        token: env::var(if harness { "GITHUB_TOKEN" } else { "GH_TOKEN" })?,
    };
    ensure!(!gh.owner.is_empty(), "missing owner");
    if mode == "gate" {
        return gh.gate();
    }
    let dir = Path::new(args.get(1).context("output directory required")?);
    if !harness {
        return gh.apply(dir);
    }
    let budget = gh.budget()?;
    if budget == 0 {
        return collect(dir, 0, 0, None, vec![]);
    }
    #[cfg(unix)]
    return jail::run(&gh, dir, budget);
    #[cfg(not(unix))]
    bail!("the jail requires a fresh Linux runner")
}
fn collect(
    dir: &Path,
    budget: u64,
    spent: u64,
    out: Option<V>,
    patches: Vec<(String, Vec<u8>)>,
) -> Result<()> {
    fs::create_dir_all(dir.join("patches"))?;
    fs::write(
        dir.join("relay.json"),
        json!({"model":MODEL,"budget":budget,"spent":spent}).to_string(),
    )?;
    let flag = if let Some(data) = out {
        fs::write(dir.join("outbox.json"), serde_json::to_vec(&data)?)?;
        "yes"
    } else {
        "no"
    };
    for (name, data) in patches {
        fs::write(dir.join("patches").join(name), data)?
    }
    if let Ok(p) = env::var("GITHUB_OUTPUT") {
        writeln!(
            fs::OpenOptions::new().append(true).create(true).open(p)?,
            "tokens={spent}\noutbox={flag}"
        )?
    }
    Ok(())
}
