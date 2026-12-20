pub mod collector;
pub mod install;
pub mod launcher;
pub mod sandbox;
pub mod storage;
pub mod terminal;
use anyhow::Result;
use protocol::{Input, Output, Request};
use serde_json::{Value, json};
use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use storage::{Cache, hud, root};
use url::Url;

pub fn input_stream(mut reader: impl Read + Send + 'static) -> Value {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut chunk = [0; 8192];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 || tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut bytes = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(Duration::from_millis(250)) {
        if bytes.len() + chunk.len() > 256 * 1024 {
            break;
        }
        bytes.extend(chunk);
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) if v.is_object() => return v,
            Err(e) if e.is_eof() => continue,
            _ => break,
        }
    }
    Value::Null
}
pub fn columns(launcher: bool) -> Option<usize> {
    env::var("COLUMNS")
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .map(|n| {
            n.saturating_sub(if launcher { 4 } else { 0 })
                .clamp(1, 1000)
        })
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn platform() -> &'static str {
    match env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}
fn environment() -> Value {
    let mut allowed = json!({});
    for k in [
        "HOME",
        "USERPROFILE",
        "TZ",
        "LANG",
        "LANGUAGE",
        "LC_ALL",
        "LC_TIME",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
    ] {
        if let Ok(v) = env::var(k) {
            allowed[k] = json!(v);
        }
    }
    if env::var("ANTHROPIC_API_KEY").is_ok_and(|v| !v.trim().is_empty()) {
        allowed["ANTHROPIC_API_KEY"] = json!(true);
    }
    for k in ["ANTHROPIC_BASE_URL", "ANTHROPIC_API_BASE_URL"] {
        if let Ok(s) = env::var(k)
            && let Ok(url) = Url::parse(s.trim())
            && matches!(url.scheme(), "http" | "https")
        {
            allowed[k] = json!(format!(
                "{}{}",
                url.origin().ascii_serialization(),
                url.path()
            ));
        }
    }
    allowed
}
fn usage_path(config: &Value, overlay: &Value, k: &str) -> Option<PathBuf> {
    let s = overlay["display"]
        .get(k)
        .unwrap_or(&config["display"][k])
        .as_str()?
        .trim();
    let path = storage::expand(s);
    let text = path.to_str()?;
    let vars = regex::Regex::new(r"\$\{([a-zA-Z_][a-zA-Z0-9_]*)\}").unwrap();
    let p = PathBuf::from(
        vars.replace_all(text, |cap: &regex::Captures<'_>| {
            env::var(&cap[1]).unwrap_or_else(|_| cap[0].into())
        })
        .as_ref(),
    );
    let name = p.file_name()?.to_str()?.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "settings.json"
            | "settings.local.json"
            | ".credentials.json"
            | "config.json"
            | "config.undo.json"
            | "claude-hud.json"
            | "heartbeat.json"
            | ".claude.json"
            | "daily-cost.json"
            | "plugin.json"
            | "marketplace.json"
    ) {
        return None;
    }
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    if p.is_symlink() {
        return None;
    }
    (p.is_absolute()
        && (!k.contains("Write")
            || p.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("json"))))
    .then_some(p)
}
fn path(v: &Value) -> Option<PathBuf> {
    v.as_str().map(PathBuf::from).filter(|p| p.is_absolute())
}

pub struct Resources {
    dir: PathBuf,
    project: Option<PathBuf>,
    transcript: Option<PathBuf>,
    cache: Cache,
    config: Value,
    overlay: Value,
    real: bool,
    files: bool,
    doctor: bool,
    write: Option<PathBuf>,
    read: Option<PathBuf>,
    probes: collector::Probes,
    pub replay: Option<Value>,
}
impl Resources {
    pub fn new(dir: &Path, input: &Input, args: &[String]) -> Self {
        let cfg = hud(dir);
        let config = storage::config(&cfg.join("config.json"));
        let overlay = storage::config(&dir.join("claude-hud.json"));
        let project = path(&input.stdin["cwd"]);
        let transcript = path(&input.stdin["transcript_path"]);
        let cache = Cache::new(dir, transcript.as_deref());
        let real = input.command.is_empty() && input.stdin.is_object();
        let preview = input.command.first().is_some_and(|c| c == "preview")
            && input.command.iter().any(|s| s == "--last");
        let doctor = input.command.first().is_some_and(|c| c == "doctor");
        let read = usage_path(&config, &overlay, "externalUsagePath");
        let write = usage_path(&config, &overlay, "externalUsageWritePath");
        let probes = collector::Probes::new(project.clone(), if real { args } else { &[] });
        Self {
            dir: dir.to_owned(),
            project,
            transcript,
            cache,
            config,
            overlay,
            real,
            files: real || preview,
            doctor,
            read,
            write,
            probes,
            replay: None,
        }
    }
    fn probe(&mut self, name: &str) -> Value {
        if let Some(replay) = &self.replay {
            return replay[name].clone();
        }
        match name {
            "usage.read" => json!(
                self.read
                    .as_deref()
                    .and_then(|p| storage::read(p, 1 << 20).ok())
            ),
            "usage.target" if self.real => {
                let Some(p) = self
                    .write
                    .as_ref()
                    .filter(|p| p.parent().is_some_and(Path::is_dir))
                else {
                    return Value::Null;
                };
                let modified = p
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
                json!({"text":storage::read(p,1<<20).ok(),"mtimeMs":modified})
            }
            _ => self.probes.get(name),
        }
    }
    fn profile(&self) -> Value {
        let path = if self.dir != storage::home().join(".claude")
            || env::var("CLAUDE_CONFIG_DIR").is_ok_and(|v| !v.trim().is_empty())
        {
            self.dir.clone()
        } else {
            storage::home()
        }
        .join(".claude.json");
        let v = storage::object(&path);
        let mut account = json!({});
        for k in [
            "organizationType",
            "organizationRateLimitTier",
            "emailAddress",
            "displayName",
        ] {
            if let Some(s) = v["oauthAccount"][k].as_str() {
                account[k] = json!(s);
            }
        }
        let names: serde_json::Map<_, _> = v["mcpServers"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .map(|k| (k.to_owned(), Value::Null))
            .collect();
        json!({"oauthAccount":account,"mcpServers":names,"disabledMcpServers":v["disabledMcpServers"]})
    }
    fn answer(&mut self, request: Request) -> Value {
        match request {
            Request::Read(k) => match k.as_str() {
                "config" => self.config.clone(),
                "override" => self.overlay.clone(),
                "claudeJson" if self.files => self.profile(),
                "settings" if self.doctor => {
                    storage::settings(&self.dir, env::current_dir().ok().as_deref())
                }
                "counts" if self.files => storage::counts(&self.dir, self.project.as_deref()),
                _ => Value::Null,
            },
            Request::Probe(names) if self.files && names.len() <= 12 => {
                let mut m = json!({});
                if self.replay.is_none() {
                    for k in &names {
                        self.probes.start(k);
                    }
                }
                for k in names {
                    if k.len() < 32 {
                        m[&k] = self.probe(&k);
                    }
                }
                m
            }
            Request::Transcript { offset, limit } if self.files => self
                .transcript
                .as_deref()
                .and_then(|p| storage::transcript(p, offset, limit))
                .unwrap_or_default(),
            Request::Subagent(id) if self.files => self
                .transcript
                .as_deref()
                .map(|p| storage::subagent(p, &id))
                .unwrap_or_default(),
            Request::CacheRead(key) if self.real => self.cache.read(&key),
            Request::CacheWrite { key, value } if self.real => {
                json!(self.cache.write(&key, &value))
            }
            _ => Value::Null,
        }
    }
}
pub fn execute(input: &Input, resources: &mut Resources) -> Result<Output> {
    if resources.files && resources.replay.is_none() {
        let setting = |section: &str| {
            resources.overlay[section]
                .get("enabled")
                .unwrap_or(&resources.config[section]["enabled"])
        };
        if setting("gitStatus") != false
            && setting("jjStatus") != true
            && resources.project.is_some()
        {
            resources.probes.start("git.status");
        }
        if resources.real {
            resources.probes.start("extra");
        }
    }
    sandbox::execute(input, &mut |req| resources.answer(req))
}

pub fn run(
    command: Vec<String>,
    args: &[String],
    stdin: Value,
    columns: Option<usize>,
) -> Result<bool> {
    let dir = root();
    let cfg = hud(&dir);
    let now = now();
    let render = command.is_empty();
    let beat = if render {
        Value::Null
    } else {
        storage::object(&cfg.join("heartbeat.json"))
    };
    let stdin = if render { stdin } else { beat["stdin"].clone() };
    let columns = if render {
        columns
    } else {
        beat["columns"].as_u64().map(|n| n.clamp(1, 1000) as usize)
    };
    let exe = env::current_exe()?;
    let version = env!("CARGO_PKG_VERSION");
    let at = if command.first().is_some_and(|s| s == "report") {
        beat["at"].as_i64().unwrap_or(now)
    } else {
        now
    };
    let offset = chrono::DateTime::from_timestamp_millis(at)
        .map(|d| d.with_timezone(&chrono::Local).offset().local_minus_utc())
        .unwrap_or(0);
    let tz = env::var("TZ")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| iana_time_zone::get_timezone().ok())
        .unwrap_or_else(|| "UTC".into());
    // POSIX accepts a leading colon before a zoneinfo identifier.
    let tz = tz.strip_prefix(':').unwrap_or(&tz);
    let runtime = json!({"name":"claude-hud","version":version,"path":exe,"supported":true,"platform":platform(),"arch":env::consts::ARCH});
    let facts = json!({"env":environment(),"runtime":runtime,"configPath":cfg.join("config.json"),"plugin":{"root":exe.parent(),"version":version},"platform":platform(),"launcherPath":cfg.join("bin").join(if cfg!(windows){"claude-hud.exe"}else{"claude-hud"}),"timezoneOffset":offset,"tz":tz,"heartbeat":beat});
    let input = Input {
        stdin,
        columns,
        now,
        command,
        facts,
    };
    let mut res = Resources::new(&dir, &input, args);
    let name = input.command.first().map(String::as_str).unwrap_or("");
    if name == "set" && input.command.get(1).is_some_and(|s| s == "--undo") {
        storage::edit(&dir, None, &res.config)?;
        println!("Restored config.json from before the last `hud set`.");
        return Ok(true);
    }
    let result = execute(&input, &mut res);
    if res.real && storage::private_dir(&cfg).is_ok() {
        let outcome = match &result {
            Ok(o) if !o.failed => "ok".into(),
            Ok(_) => "failed".into(),
            Err(e) => e.to_string(),
        };
        let _ = storage::save(
            &cfg.join("heartbeat.json"),
            &json!({"at":now,"runtime":version,"path":exe,"outcome":outcome,"columns":columns,"stdin":input.stdin}),
        );
    }
    let out = result?;
    if !out.failed && name == "set" {
        storage::edit(
            &dir,
            Some(
                out.config
                    .ok_or_else(|| anyhow::anyhow!("missing config"))?,
            ),
            &res.config,
        )?;
    }
    if res.real
        && !out.failed
        && let (Some(p), Some(v)) = (res.write, out.snapshot)
        && v.is_object()
    {
        let _ = storage::save_snapshot(&p, &v);
    }
    if matches!(name, "doctor" | "report") {
        let v = serde_json::from_str::<Value>(&out.lines.join("\n"))
            .unwrap_or_else(|_| json!(out.lines));
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        for line in out.lines {
            println!("{}", terminal::filter(&line, &input.stdin));
        }
    }
    Ok(!out.failed)
}
