use crate::storage::{hud, object};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};
pub fn target() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        _ => "unsupported",
    }
}
pub fn name() -> String {
    format!("claude-hud{}", env::consts::EXE_SUFFIX)
}
fn valid(m: &str) -> bool {
    !m.is_empty()
        && !m.starts_with('.')
        && !m.ends_with('.')
        && m.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
fn verified(base: &Path, v: &str, t: &str) -> Option<PathBuf> {
    let mut dir = base.to_owned();
    for part in [v, "bin", t] {
        dir.push(part);
        if !real_dir(&dir) {
            return None;
        }
    }
    let manifest = object(&dir.join("manifest.json"));
    let bin = dir.join(name());
    let meta = fs::symlink_metadata(&bin).ok()?;
    if !meta.is_file()
        || meta.len() > 256 << 20
        || manifest["version"] != v
        || manifest["target"] != t
        || manifest["name"] != "claude-hud"
    {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.permissions().mode() & 0o111 == 0 || meta.nlink() != 1 {
            return None;
        }
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(&bin).ok()?, &mut hash).ok()?;
    (manifest["sha256"] == format!("{:x}", hash.finalize())).then_some(bin)
}
fn candidates(root: &Path, market: &str, t: &str) -> Vec<Version> {
    if !valid(market) || !valid(t) || !real_dir(root) || !real_dir(&root.join(market)) {
        return vec![];
    }
    let base = root.join(market).join("claude-hud");
    if !real_dir(&base) {
        return vec![];
    }
    let mut versions = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Version::parse(e.file_name().to_str()?).ok())
        .collect::<Vec<_>>();
    versions.sort_unstable_by(|a, b| b.cmp(a));
    versions
}
pub fn select(root: &Path, market: &str, t: &str) -> Option<PathBuf> {
    candidates(root, market, t)
        .into_iter()
        .find_map(|v| verified(&root.join(market).join("claude-hud"), &v.to_string(), t))
}
pub(crate) fn origin(cache: &Path, exe: &Path) -> Option<String> {
    let relative = exe.strip_prefix(cache).ok()?;
    let market = relative.iter().next()?.to_str()?;
    let v = relative.iter().nth(2)?.to_str()?;
    if !valid(market)
        || !real_dir(cache)
        || !real_dir(&cache.join(market))
        || !real_dir(&cache.join(market).join("claude-hud"))
    {
        return None;
    }
    Version::parse(v).ok()?;
    (verified(&cache.join(market).join("claude-hud"), v, target())? == exe).then(|| market.into())
}
const CHILD: &str = "CLAUDE_HUD_DELEGATED";
fn installed(root: &Path) -> bool {
    let path = hud(root).join("bin").join(name());
    env::current_exe()
        .and_then(fs::canonicalize)
        .is_ok_and(|exe| path.canonicalize().is_ok_and(|p| p == exe))
}
pub fn stable(root: &Path) -> bool {
    env::var_os(CHILD).is_some() || installed(root)
}
pub fn launch(root: &Path, deadline: Instant) -> Option<i32> {
    if env::var_os(CHILD).is_some() || !installed(root) {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let dir = hud(&root).join("bin");
    if !real_dir(&root.join("plugins")) || !real_dir(&hud(&root)) || !real_dir(&dir) {
        return None;
    }
    let source = object(&dir.join("source.json"));
    let market = source["market"].as_str()?;
    let cache = Path::new(source["cache"].as_str()?);
    if source["plugin"] != "claude-hud"
        || !cache.is_absolute()
        || cache.file_name()? != "cache"
        || cache.canonicalize().ok()? != cache
    {
        return None;
    }
    for version in candidates(cache, market, target()) {
        if let Some(path) = verified(
            &cache.join(market).join("claude-hud"),
            &version.to_string(),
            target(),
        ) {
            let mut cmd = Command::new(path);
            cmd.args(env::args_os().skip(1)).env(CHILD, "1");
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                // ITIMER_REAL survives exec, including delegation to an older host.
                // Arm only in the exec path, using the remainder of the original budget.
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Some(1);
                }
                let timer = libc::itimerval {
                    it_interval: libc::timeval {
                        tv_sec: 0,
                        tv_usec: 0,
                    },
                    it_value: libc::timeval {
                        tv_sec: remaining.as_secs() as _,
                        tv_usec: remaining.subsec_micros().max(1) as _,
                    },
                };
                // SAFETY: timer lives through the syscall. No previous timer is requested.
                // Failed exec attempts retain the same deadline as the fallback.
                if unsafe { libc::setitimer(libc::ITIMER_REAL, &timer, std::ptr::null_mut()) } != 0
                {
                    return Some(1);
                }
                let _ = cmd.exec();
            }
            #[cfg(windows)]
            {
                use std::os::windows::io::AsRawHandle;
                use std::os::windows::process::CommandExt;
                use windows_sys::Win32::{
                    Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject,
                };
                cmd.creation_flags(0x08000004);
                let Ok(mut child) = cmd.spawn() else { continue };
                // The job owns suspended children before they can create descendants.
                let Ok(_job) = crate::collector::windows::attach(&child) else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Some(1);
                };
                let budget = deadline.saturating_duration_since(Instant::now());
                // SAFETY: child owns the live process handle throughout this bounded wait.
                if unsafe { WaitForSingleObject(child.as_raw_handle(), budget.as_millis() as u32) }
                    == WAIT_OBJECT_0
                {
                    return Some(child.wait().ok().and_then(|s| s.code()).unwrap_or(1));
                }
                let _ = child.kill();
                let _ = child.wait();
                return Some(1);
            }
        }
    }
    None
}
