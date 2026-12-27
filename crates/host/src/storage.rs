//! Host-owned file capabilities. No guest-supplied file names are opened.
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn home() -> PathBuf {
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .unwrap_or_default()
}
pub fn expand(p: &str) -> PathBuf {
    if p == "~" {
        home()
    } else if p.starts_with("~/") || p.starts_with("~\\") {
        home().join(&p[2..])
    } else {
        p.into()
    }
}
pub fn root() -> PathBuf {
    env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| expand(s.trim()))
        .and_then(|p| std::path::absolute(p).ok())
        .unwrap_or_else(|| home().join(".claude"))
}
pub fn hud(root: &Path) -> PathBuf {
    root.join("plugins/claude-hud")
}
pub fn private_dir(path: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(path)?;
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::Error::other("expected a real directory"));
    }
    Ok(())
}
fn regular(p: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(p)?.is_file()
        || p.file_name().is_some_and(|n| {
            n.to_string_lossy()
                .eq_ignore_ascii_case(".credentials.json")
        })
    {
        return Err(io::Error::other("not a permitted regular file"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = options.open(p)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(f)
}
pub fn read(p: &Path, cap: u64) -> io::Result<String> {
    let mut s = String::new();
    regular(p)?.take(cap + 1).read_to_string(&mut s)?;
    if s.len() as u64 > cap {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "size limit exceeded",
        ));
    }
    Ok(s)
}
pub fn object(p: &Path) -> Value {
    read(p, 1 << 20)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or_default()
}
pub fn config(p: &Path) -> Value {
    match read(p, 65536) {
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(v) if v.is_object() => v,
            Ok(_) => json!("is not a JSON object (or nests too deep, or uses __proto__)"),
            Err(_) => json!("is not valid JSON"),
        },
        Err(e) => match e.kind() {
            io::ErrorKind::NotFound => Value::Null,
            io::ErrorKind::FileTooLarge => json!("is larger than 64 KB"),
            _ => json!("can't be read"),
        },
    }
}
pub fn atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(p.parent().unwrap())?;
    file.write_all(bytes)?;
    file.persist(p)?;
    Ok(())
}
pub fn save(p: &Path, v: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(v)?;
    bytes.push(b'\n');
    atomic(p, &bytes)
}
pub fn edit(root: &Path, requested: Option<Value>, initial: &Value) -> Result<()> {
    edit_with(root, requested, initial, atomic)
}
fn edit_with(
    root: &Path,
    requested: Option<Value>,
    initial: &Value,
    mut commit: impl FnMut(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
    let dir = hud(root);
    private_dir(&dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("config.lock"))?;
    lock.try_lock()?;
    let file = dir.join("config.json");
    let undo = dir.join("config.undo.json");
    let old = config(&file);
    ensure!(
        !old.is_string() && &old == initial,
        "configuration unreadable or changed concurrently"
    );
    let current = match read(&file, 65536) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => "{}\n".into(),
        Err(e) => return Err(e.into()),
    };
    let next = if let Some(mut next) = requested {
        ensure!(next.is_object(), "invalid configuration");
        for k in ["externalUsagePath", "externalUsageWritePath"] {
            if let Some(x) = old["display"].get(k) {
                ensure!(next["display"].is_object(), "missing display settings");
                next["display"][k] = x.clone();
            } else if let Some(m) = next["display"].as_object_mut() {
                m.shift_remove(k);
            }
        }
        format!("{}\n", serde_json::to_string_pretty(&next)?)
    } else {
        let previous = read(&undo, 65536)?;
        ensure!(
            serde_json::from_str::<Value>(&previous)?.is_object(),
            "invalid undo file"
        );
        previous
    };
    ensure!(next.len() <= 65536, "configuration exceeds 64 KB");
    let previous = match read(&undo, 65536) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    commit(&undo, current.as_bytes())?;
    if let Err(e) = commit(&file, next.as_bytes()) {
        if let Some(previous) = previous {
            atomic(&undo, previous.as_bytes())?;
        } else {
            fs::remove_file(&undo)?;
        }
        bail!("could not update configuration: {e}");
    }
    Ok(())
}
fn safe_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
pub fn subagent(path: &Path, id: &str) -> Value {
    if !safe_key(id) {
        return Value::Null;
    }
    let dir = path.with_extension("");
    let sub = dir.join("subagents");
    if [&dir, &sub]
        .into_iter()
        .any(|p| !p.symlink_metadata().is_ok_and(|m| m.is_dir()))
    {
        return Value::Null;
    }
    json!(read(&sub.join(format!("agent-{id}.jsonl")), 1 << 20).ok())
}
pub fn transcript(path: &Path, offset: u64, limit: u32) -> Option<Value> {
    if limit == 0 || limit > 256 * 1024 || !path.is_absolute() {
        return None;
    }
    let mut f = regular(path).ok()?;
    let m = f.metadata().ok()?;
    let size = m.len();
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", m.dev(), m.ino())
    };
    #[cfg(not(unix))]
    let id = format!("{:?}", m.created().ok());
    let offset = if offset > size { 0 } else { offset };
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = vec![];
    f.take((size - offset).min(limit as u64))
        .read_to_end(&mut bytes)
        .ok()?;
    if let Err(e) = std::str::from_utf8(&bytes) {
        if e.error_len().is_some() {
            return None;
        }
        bytes.truncate(e.valid_up_to());
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(json!({"text":text,"offset":offset,"next":offset+text.len()as u64,"size":size,"id":id}))
}
pub struct Cache {
    dir: PathBuf,
    hash: Option<String>,
    lock: Option<File>,
}
impl Cache {
    pub fn new(root: &Path, path: Option<&Path>) -> Self {
        let dir = hud(root).join("data");
        let hash = path.map(|p| format!("{:x}", Sha256::digest(p.to_string_lossy().as_bytes())));
        Self {
            dir,
            hash,
            lock: None,
        }
    }
    fn read_ledger(&mut self) -> Option<Value> {
        let held = self.lock.take();
        private_dir(self.dir.parent()?).ok()?;
        private_dir(&self.dir).ok()?;
        // Only a successful read grants the lock to the subsequent write.
        let file = match held {
            Some(lock) => lock,
            None => {
                let file = File::options()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(self.dir.join("daily-cost.lock"))
                    .ok()?;
                let deadline = Instant::now() + Duration::from_millis(500);
                loop {
                    match file.try_lock() {
                        Ok(()) => break,
                        Err(fs::TryLockError::WouldBlock) => {
                            let left = deadline.checked_duration_since(Instant::now())?;
                            std::thread::sleep(left.min(Duration::from_millis(10)));
                        }
                        Err(_) => return None,
                    }
                }
                file
            }
        };
        let path = self.dir.join("daily-cost.json");
        let legacy = self.dir.parent()?.join("daily-cost.json");
        let load = |p: &Path| -> io::Result<Value> {
            let value = serde_json::from_str(&read(p, 6 << 20)?)?;
            if !protocol::valid_ledger(&value) {
                return Err(io::Error::other("invalid ledger"));
            }
            Ok(value)
        };
        let value = match load(&path) {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::NotFound => match load(&legacy) {
                Ok(value) => {
                    fs::rename(legacy, path).ok()?;
                    value
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
                Err(_) => return None,
            },
            Err(_) => return None,
        };
        self.lock = Some(file);
        Some(value)
    }
    fn path(&self, key: &str) -> Option<PathBuf> {
        let name = match key {
            "daily-cost" if self.lock.is_some() => "daily-cost.json",
            "transcript" => "transcript-cursors",
            "speed" => "speed-cache",
            _ => return None,
        };
        private_dir(self.dir.parent()?).ok()?;
        private_dir(&self.dir).ok()?;
        let to = self.dir.join(name);
        if key == "daily-cost" {
            return Some(to);
        }
        let from = self.dir.parent()?.join(name);
        if !to.try_exists().ok()? && from.symlink_metadata().is_ok_and(|m| !m.is_symlink()) {
            fs::rename(from, &to).ok()?;
        }
        private_dir(&to).ok()?;
        Some(to.join(format!("{}.json", self.hash.as_ref()?)))
    }
    pub fn read(&mut self, key: &str) -> Value {
        if key == "daily-cost" {
            return self.read_ledger().unwrap_or(Value::Bool(false));
        }
        self.path(key)
            .and_then(|p| read(&p, 6 << 20).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn write(&mut self, key: &str, value: &Value) -> bool {
        if !value.is_object() || key == "daily-cost" && !protocol::valid_ledger(value) {
            return false;
        }
        self.path(key).is_some_and(|p| {
            serde_json::to_vec(value)
                .ok()
                .is_some_and(|b| b.len() <= 6 << 20 && atomic(&p, &b).is_ok())
        })
    }
}

fn rules(dir: &Path) -> usize {
    let Ok(root) = dir.canonicalize() else {
        return 0;
    };
    let mut queue = vec![root.clone()];
    let mut seen = HashSet::new();
    let mut count = 0;
    let mut visited = 0;
    for _ in 0..1000 {
        let Some(path) = queue.pop() else { break };
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(entries) = fs::read_dir(path) {
            for e in entries.flatten() {
                visited += 1;
                if visited > 10000 {
                    return count;
                }
                let Ok(p) = e.path().canonicalize() else {
                    continue;
                };
                if !p.starts_with(&root) {
                    continue;
                }
                if p.is_dir() {
                    queue.push(p)
                } else if p.is_file()
                    && e.path().extension().is_some_and(|s| s == "md")
                    && seen.insert(p)
                {
                    count += 1;
                }
            }
        }
    }
    count
}
fn project_dir(root: &Path, cwd: &Path) -> bool {
    let d = cwd.join(".claude");
    d.symlink_metadata().is_ok_and(|m| m.is_dir())
        && d.canonicalize().ok() != root.canonicalize().ok()
}
pub fn counts(root: &Path, cwd: Option<&Path>) -> Value {
    let mut n = usize::from(root.join("CLAUDE.md").exists());
    let mut r = rules(&root.join("rules"));
    let mut data = json!({"userSettings":object(&root.join("settings.json"))});
    if let Some(cwd) = cwd {
        let dir = cwd.join(".claude");
        n += ["CLAUDE.md", "CLAUDE.local.md"]
            .iter()
            .filter(|s| cwd.join(s).exists())
            .count();
        data["mcpJson"] = object(&cwd.join(".mcp.json"));
        if project_dir(root, cwd) {
            n += ["CLAUDE.md", "CLAUDE.local.md"]
                .iter()
                .filter(|s| dir.join(s).exists())
                .count();
            data["projectSettings"] = object(&dir.join("settings.json"));
            data["localSettings"] = object(&dir.join("settings.local.json"));
            r += rules(&dir.join("rules"));
        }
    }
    data["rulesCount"] = json!(r);
    data["claudeMdCount"] = json!(n);
    // Logic needs the names only, never the environment or commands they configure.
    for key in [
        "userSettings",
        "projectSettings",
        "localSettings",
        "mcpJson",
    ] {
        if let Some(m) = data.get_mut(key).and_then(Value::as_object_mut) {
            m.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "mcpServers" | "hooks" | "disabledMcpjsonServers"
                )
            });
            for k in ["mcpServers", "hooks"] {
                if let Some(a) = m.get_mut(k).and_then(Value::as_object_mut) {
                    a.values_mut().for_each(|v| *v = Value::Null);
                }
            }
        }
    }
    data
}
pub fn settings(root: &Path, cwd: Option<&Path>) -> Value {
    let mut paths = vec![];
    if let Some(cwd) = cwd.filter(|c| project_dir(root, c)) {
        paths.push(("local", cwd.join(".claude/settings.local.json")));
        paths.push(("project", cwd.join(".claude/settings.json")));
    }
    paths.push(("user", root.join("settings.json")));
    Value::Array(paths.into_iter().map(|(scope,p)|{
 let v=object(&p);
 json!({"scope":scope,"file":p,"statusLine":v["statusLine"],"disableAllHooks":v["disableAllHooks"]})
 }).collect())
}
#[test]
fn failed_undo_retains_previous() {
    let d = tempfile::tempdir().unwrap();
    let dir = hud(d.path());
    private_dir(&dir).unwrap();
    let current = json!({"language":"en"});
    let prev = json!({"language":"zh"});
    let path = dir.join("config.json");
    let undo = dir.join("config.undo.json");
    save(&path, &current).unwrap();
    save(&undo, &prev).unwrap();
    let mut n = 0;
    let result = edit_with(d.path(), None, &current, |p, b| {
        n += 1;
        if n == 2 {
            bail!("injected write error")
        }
        atomic(p, b)
    });
    assert!(result.is_err());
    assert_eq!(object(&path), current);
    assert_eq!(object(&undo), prev);
}

// Open each directory relative to the previous handle. A renamed directory or
// a replaced symlink must not redirect the final rename to another directory.
#[cfg(unix)]
pub fn save_snapshot(path: &Path, value: &Value) -> Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, open, openat, renameat, unlinkat};
    use std::path::Component;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = open("/", flags, Mode::empty())?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no directory"))?;
    ensure!(parent.is_absolute(), "absolute path required");
    for part in parent.components() {
        match part {
            Component::Normal(p) => {
                #[cfg(target_os = "macos")]
                if (p == "tmp" || p == "var")
                    && parent.starts_with(Path::new("/").join(p))
                    && Path::new("/").join(p).is_symlink()
                    && std::fs::canonicalize(Path::new("/").join(p))?
                        == Path::new("/private").join(p)
                {
                    // macOS provides /tmp and /var as system aliases.
                    let root = open("/", flags, Mode::empty())?;
                    if rustix::fs::fstat(&dir)?.st_ino == rustix::fs::fstat(&root)?.st_ino
                        && rustix::fs::fstat(&dir)?.st_dev == rustix::fs::fstat(&root)?.st_dev
                    {
                        dir = openat(&dir, "private", flags, Mode::empty())?;
                    }
                }
                dir = openat(&dir, p, flags, Mode::empty())?;
            }
            Component::RootDir => {}
            _ => bail!("invalid directory"),
        }
    }
    let filename = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("no filename"))?;
    let temp = format!(".hud-{}-{}.tmp", std::process::id(), crate::now());
    let fd = openat(
        &dir,
        &temp,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?;
    let mut file = File::from(fd);
    let result = (|| -> Result<()> {
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        renameat(&dir, &temp, &dir, filename)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = unlinkat(&dir, &temp, AtFlags::empty());
    }
    result
}
#[cfg(windows)]
pub fn snapshot_guards(path: &Path) -> Result<Vec<File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const BACKUP_SEMANTICS: u32 = 0x02000000;
    const OPEN_REPARSE_POINT: u32 = 0x00200000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    // Attribute access alone does not participate in Windows sharing checks.
    const FILE_LIST_DIRECTORY: u32 = 0x01;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    // Hold each ancestor from the root down and deny delete/write sharing
    // until the temporary file is renamed. Fail closed on junctions.
    // The rename itself opens the file's own directory for writing, so that
    // one denies only delete sharing, which still blocks moving it.
    let mut guards = Vec::new();
    let dirs = path.ancestors().skip(1).collect::<Vec<_>>();
    for dir in dirs.into_iter().rev() {
        let share = if path.parent() == Some(dir) {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        };
        let f = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
            .share_mode(share)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(dir)?;
        let meta = f.metadata()?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & 0x400 == 0,
            "redirected snapshot directory"
        );
        guards.push(f);
    }
    Ok(guards)
}

#[cfg(windows)]
pub fn save_snapshot(path: &Path, value: &Value) -> Result<()> {
    let _guards = snapshot_guards(path)?;
    save(path, value)
}

#[cfg(test)]
mod ledger_tests {
    use super::*;

    fn ledger() -> Value {
        json!({"date":"20260308","sessions":{"a":{"baseline":1,"total":2,"ts":1772955000000_i64}}})
    }

    #[test]
    fn ledger_preserves_invalid_data() {
        let root = tempfile::tempdir().unwrap();
        let dir = hud(root.path()).join("data");
        private_dir(&dir).unwrap();
        let path = dir.join("daily-cost.json");
        let mut oversized = serde_json::to_vec(&ledger()).unwrap();
        oversized.resize((6 << 20) + 1, b' ');
        for bytes in [
            b"{".to_vec(),
            b"null".to_vec(),
            vec![0xff],
            b"{}".to_vec(),
            br#"{"date":"20260308","sessions":{"a":{}}}"#.to_vec(),
            br#"{"date":"20260308","sessions":{},"week":{"start":1,"carry":-1}}"#.to_vec(),
            oversized,
        ] {
            fs::write(&path, &bytes).unwrap();
            let mut cache = Cache::new(root.path(), None);
            assert_eq!(cache.read("daily-cost"), Value::Bool(false));
            assert!(!cache.write("daily-cost", &ledger()));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn ledger_waits_for_competing_writer() {
        let root = tempfile::tempdir().unwrap();
        let mut first = Cache::new(root.path(), None);
        let mut second = Cache::new(root.path(), None);
        assert!(first.read("daily-cost").is_null());
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(first.write("daily-cost", &ledger()));
        });
        assert_eq!(second.read("daily-cost"), ledger());
        writer.join().unwrap();
    }

    #[test]
    fn ledger_timeout_denies_write() {
        let root = tempfile::tempdir().unwrap();
        let mut first = Cache::new(root.path(), None);
        let mut second = Cache::new(root.path(), None);
        assert!(first.read("daily-cost").is_null());
        let start = std::time::Instant::now();
        assert_eq!(second.read("daily-cost"), Value::Bool(false));
        assert!(start.elapsed().as_millis() >= 500);
        drop(first);
        assert!(!second.write("daily-cost", &ledger()));
    }
}
