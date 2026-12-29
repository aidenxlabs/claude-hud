use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};
type ProbeResult<T> = Result<T, &'static str>;
#[derive(Clone)]
struct Inputs {
    project: Option<PathBuf>,
    extra: Option<String>,
    prefix: Arc<OnceLock<ProbeResult<Vec<String>>>>,
}
pub struct Probes {
    inputs: Inputs,
    pending: HashMap<String, thread::JoinHandle<Value>>,
    done: HashMap<String, Value>,
}
impl Probes {
    pub fn new(project: Option<PathBuf>, args: &[String]) -> Self {
        let extra = extra(
            args,
            &std::env::var("CLAUDE_HUD_ALLOW_EXTRA_CMD").unwrap_or_default(),
        );
        Self {
            inputs: Inputs {
                project: project.filter(|p| p.is_absolute()),
                extra,
                prefix: Default::default(),
            },
            pending: HashMap::new(),
            done: HashMap::new(),
        }
    }
    pub fn start(&mut self, name: &str) {
        if self.done.contains_key(name)
            || self.pending.contains_key(name)
            || !matches!(
                name,
                "git.status"
                    | "git.numstat"
                    | "git.branch"
                    | "git.describe"
                    | "git.worktrees"
                    | "git.toplevel"
                    | "jj"
                    | "memory"
                    | "extra"
            )
        {
            return;
        }
        let inputs = self.inputs.clone();
        let key = name.to_owned();
        if let Ok(worker) = thread::Builder::new().spawn(move || inputs.collect(&key)) {
            self.pending.insert(name.into(), worker);
        }
    }
    pub fn get(&mut self, name: &str) -> Value {
        self.start(name);
        if let Some(worker) = self.pending.remove(name) {
            self.done
                .insert(name.into(), worker.join().unwrap_or_default());
        }
        self.done.get(name).cloned().unwrap_or_default()
    }
}
impl Drop for Probes {
    fn drop(&mut self) {
        for (_, worker) in self.pending.drain() {
            let _ = worker.join();
        }
    }
}
impl Inputs {
    fn collect(&self, name: &str) -> Value {
        if name == "memory" {
            return memory();
        }
        if name == "extra" {
            return json!(
                self.extra
                    .as_deref()
                    .and_then(shell)
                    .and_then(|mut cmd| run(&mut cmd, 3000, 10240).ok())
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            );
        }
        let Some(dir) = self.project.as_deref() else {
            return Value::Null;
        };
        if name == "jj" {
            return json!(jj_dir(dir).and_then(|cwd| {
                run(
                    executable("jj").ok()?.current_dir(cwd).args(JJ_ARGS),
                    2000,
                    16384,
                )
                .ok()
            }));
        }
        match self.git(dir, name) {
            Ok(stdout) => json!({"stdout":stdout}),
            Err(error) => json!({"error":error}),
        }
    }
    fn git(&self, dir: &Path, name: &str) -> ProbeResult<String> {
        let mut cmd = git(dir)?;
        if matches!(name, "git.status" | "git.numstat") {
            let prefix = self.prefix.get_or_init(|| {
                let mut listing = git(dir)?;
                listing.args(["config", "--show-scope", "-z", "--get-regexp", r"^filter\."]);
                // Only exit 1 with empty output means no matching settings.
                overrides(&capture(&mut listing, 1000, 1 << 20, true)?)
            });
            cmd.args(prefix.as_ref().map_err(|e| *e)?);
        }
        match name {
            "git.status" => run(
                cmd.args([
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "-z",
                    "--ignore-submodules=dirty",
                ]),
                1000,
                1 << 20,
            ),
            "git.numstat" => run(
                cmd.args([
                    "diff-index",
                    "-M",
                    "--numstat",
                    "-z",
                    "--ignore-submodules=dirty",
                    "HEAD",
                ]),
                2000,
                1 << 20,
            ),
            "git.branch" => run(
                cmd.args(["rev-parse", "--abbrev-ref", "HEAD"]),
                1000,
                1 << 20,
            ),
            "git.describe" => run(
                cmd.args(["describe", "--tags", "--exact-match", "HEAD"]),
                1000,
                1 << 20,
            ),
            "git.worktrees" => run(
                cmd.args(["worktree", "list", "--porcelain", "-z"]),
                1000,
                1 << 20,
            ),
            "git.toplevel" => run(
                cmd.args([
                    "rev-parse",
                    "--path-format=absolute",
                    "--show-toplevel",
                    "--absolute-git-dir",
                    "--git-common-dir",
                ]),
                1000,
                1 << 20,
            ),
            _ => Err("failed"),
        }
    }
}
fn git(dir: &Path) -> ProbeResult<Command> {
    let mut cmd = executable("git")?;
    cmd.current_dir(dir).envs([
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCM_INTERACTIVE", "Never"),
        ("GIT_NO_LAZY_FETCH", "1"),
    ]);
    Ok(cmd)
}
fn overrides(listing: &str) -> ProbeResult<Vec<String>> {
    let mut options="-c core.quotePath=false --no-optional-locks -c core.fsmonitor=false -c protocol.allow=never".split_whitespace().map(String::from).collect::<Vec<_>>();
    let mut fields = listing.split_terminator('\0');
    let mut names = BTreeSet::new();
    while let Some(scope) = fields.next() {
        let field = fields.next().ok_or("failed")?;
        if matches!(scope, "system" | "global") {
            continue;
        }
        let key = field.split('\n').next().unwrap_or_default();
        let (name, _) = key
            .strip_prefix("filter.")
            .and_then(|s| s.rsplit_once('.'))
            .ok_or("failed")?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("failed");
        }
        names.insert(name);
    }
    for name in names {
        for suffix in ["clean=", "process=", "required=false"] {
            options.extend(["-c".into(), format!("filter.{name}.{suffix}")]);
        }
    }
    Ok(options)
}
fn jj_dir(dir: &Path) -> Option<PathBuf> {
    let cwd = dir.canonicalize().ok()?;
    if !cwd.is_dir() {
        return None;
    }
    for parent in cwd.ancestors().take(64) {
        if parent
            .join(".jj")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        {
            return Some(cwd);
        }
        if parent.join(".git").symlink_metadata().is_ok() {
            break;
        }
    }
    None
}
const JJ_ARGS: &[&str] = &[
    "--ignore-working-copy",
    "--at-operation=@",
    "--no-pager",
    "log",
    "-r",
    "@",
    "--no-graph",
    "--color",
    "never",
    "-T",
    r#"change_id.shortest(8) ++ "\x1f" ++ self.local_bookmarks().map(|bookmark| bookmark.name()).join("\x1e") ++ "\x1f" ++ if(self.empty(), "0", "1") ++ "\x1f" ++ if(self.conflict(), "1", "0")"#,
];
fn extra(args: &[String], allowed: &str) -> Option<String> {
    if !matches!(
        allowed.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    ) {
        return None;
    }
    let i = args
        .iter()
        .position(|s| s == "--extra-cmd" || s.starts_with("--extra-cmd="))?;
    let s = args[i]
        .strip_prefix("--extra-cmd=")
        .or_else(|| args.get(i + 1).map(String::as_str))?;
    (!s.is_empty()).then(|| s.into())
}
#[cfg(unix)]
fn shell(s: &str) -> Option<Command> {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", s]);
    Some(cmd)
}
fn executable(name: &str) -> ProbeResult<Command> {
    let path = std::env::var_os("PATH").ok_or("failed")?;
    #[cfg(windows)]
    let name = &*format!("{name}.exe");
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(Command::new)
        .ok_or("failed")
}
fn run(cmd: &mut Command, ms: u64, limit: u64) -> ProbeResult<String> {
    capture(cmd, ms, limit, false)
}
fn capture(
    cmd: &mut Command,
    ms: u64,
    limit: u64,
    allow_empty_config: bool,
) -> ProbeResult<String> {
    let deadline = Instant::now() + Duration::from_millis(ms);
    cmd.stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(cmd, 0x08000004);
    let mut child = cmd.spawn().map_err(|_| "failed")?;
    #[cfg(windows)]
    let _job = match windows::attach(&child) {
        Ok(job) => job,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let pipes: [Box<dyn Read + Send>; 2] = [
        Box::new(child.stdout.take().unwrap()),
        Box::new(child.stderr.take().unwrap()),
    ];
    let (tx, rx) = mpsc::channel();
    let mut reaped = false;
    let result = (|| {
        for (index, pipe) in pipes.into_iter().enumerate() {
            let tx = tx.clone();
            thread::Builder::new()
                .spawn(move || {
                    let mut buf = Vec::new();
                    let result = pipe.take(limit + 1).read_to_end(&mut buf);
                    let _ = tx.send((index, result.map(|_| buf)));
                })
                .map_err(|_| "failed")?;
        }
        drop(tx);
        let mut bytes = Vec::new();
        for _ in 0..2 {
            let (index, output) = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "timeout")?;
            let output = output.map_err(|_| "failed")?;
            if output.len() as u64 > limit {
                return Err("failed");
            }
            if index == 0 {
                bytes = output
            }
        }
        loop {
            #[cfg(unix)]
            {
                // Keep the group leader waitable until descendants are stopped. Its PID
                // cannot be recycled while the wait status is still pending.
                let exited = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    if libc::waitid(
                        libc::P_PID,
                        child.id(),
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    ) != 0
                    {
                        return Err("failed");
                    }
                    info.si_pid() != 0
                };
                if !exited {
                    if Instant::now() >= deadline {
                        return Err("timeout");
                    }
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                // SAFETY: process_group(0) created this group for this unreaped child.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
            }
            if let Some(status) = child.try_wait().map_err(|_| "failed")? {
                reaped = true;
                if status.success()
                    || (allow_empty_config && status.code() == Some(1) && bytes.is_empty())
                {
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
                return Err("failed");
            }
            if Instant::now() >= deadline {
                return Err("timeout");
            }
            thread::sleep(Duration::from_millis(1));
        }
    })();
    if !reaped {
        #[cfg(unix)]
        // The process group includes shell children that may still own the pipe.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
#[cfg(target_os = "linux")]
fn memory() -> Value {
    json!({"meminfo":std::fs::read_to_string("/proc/meminfo").ok()})
}
#[cfg(target_os = "macos")]
fn memory() -> Value {
    let vm = run(&mut Command::new("/usr/bin/vm_stat"), 1000, 1 << 20).ok();
    let mut total = 0u64;
    let mut size = 8usize;
    unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut total as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        );
    }
    let pages = vm
        .as_deref()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("Pages free:")))
        .and_then(|s| s.trim().trim_end_matches('.').parse::<u64>().ok());
    json!({"vmStat":vm,"totalBytes":total,"freeBytes":pages.map(|n|n*unsafe{libc::sysconf(libc::_SC_PAGESIZE)} as u64)})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_extra_needs_opt_in() {
        let args = ["--extra-cmd=a".into(), "--extra-cmd".into(), "b".into()];
        assert_eq!(extra(&args, " YES "), Some("a".into()));
        assert_eq!(extra(&args, "false"), None);
        assert_eq!(extra(&args[1..], "1"), Some("b".into()));
    }
    #[test]
    fn repo_markers() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::create_dir(d.path().join(".jj")).unwrap();
        assert!(jj_dir(&sub).is_some());
        std::fs::write(sub.join(".git"), "").unwrap();
        assert!(jj_dir(&sub).is_none());
    }
    #[test]
    fn local_filters_are_blocked() {
        assert!(overrides("local\0filter.a=b.clean\nx\0").is_err());
        let opts = overrides("global\0filter.lfs.clean\na\0local\0filter.mine.clean\nb\0").unwrap();
        assert!(opts.contains(&"filter.mine.process=".to_string()));
        assert!(!opts.join(" ").contains("lfs"));
    }
    #[cfg(unix)]
    #[test]
    fn extra_output_and_failure() {
        let mut p = Probes::new(None, &[]);
        p.inputs.extra = Some("echo '  label '".into());
        assert_eq!(p.get("extra"), "label");
        p.inputs.extra = Some("echo ignored".into());
        assert_eq!(p.get("extra"), "label");
        for cmd in ["exit 1", "head -c 10241 /dev/zero >&2"] {
            let mut p = Probes::new(None, &[]);
            p.inputs.extra = Some(format!("echo expected; {cmd}"));
            assert_eq!(p.get("extra"), Value::Null);
        }
    }
    #[cfg(unix)]
    #[test]
    fn jj_symlink_and_same_level() {
        let d = tempfile::tempdir().unwrap();
        let nested = d.path().join("child");
        std::fs::create_dir(&nested).unwrap();
        std::os::unix::fs::symlink(d.path(), nested.join(".jj")).unwrap();
        assert!(jj_dir(&nested).is_none());
        std::fs::create_dir(d.path().join(".jj")).unwrap();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        assert!(jj_dir(d.path()).is_some());
    }
    #[test]
    fn status_once() {
        let d = tempfile::tempdir().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(d.path())
                .status()
                .unwrap()
                .success()
        );
        let mut p = Probes::new(Some(d.path().into()), &[]);
        p.start("git.status");
        let first = p.get("git.status");
        assert!(first["stdout"].as_str().unwrap().contains("# branch.head"));
        std::fs::write(d.path().join("new"), "x").unwrap();
        assert_eq!(first, p.get("git.status"));
        assert_eq!(p.get("git.foo"), Value::Null);
    }
    fn git_in(dir: &Path, args: &[&str]) {
        let result = Command::new("git")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    #[test]
    fn worktree_list_and_toplevel_agree() {
        let d = tempfile::tempdir().unwrap();
        for dir in ["repo/sub", "a", "b", "sep"] {
            std::fs::create_dir_all(d.path().join(dir)).unwrap();
        }
        let repo = d.path().join("repo");
        git_in(&repo, &["init", "-q", "-b", "main"]);
        git_in(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        for (path, branch) in [
            ("../a/feat", "one"),
            ("../b/feat", "two"),
            (".claude/worktrees/demo", "demo"),
        ] {
            git_in(&repo, &["worktree", "add", "-q", path, "-b", branch]);
        }
        git_in(
            &d.path().join("sep"),
            &["init", "-q", "--separate-git-dir", "../gd"],
        );
        // (会话目录, 根目录结尾, 是否 linked, 在列表中出现的次数)
        for (dir, end, linked, listed) in [
            ("repo", "/repo", false, 1),
            ("repo/sub", "/repo", false, 1),
            ("a/feat", "/a/feat", true, 1),
            ("b/feat", "/b/feat", true, 1),
            (
                "repo/.claude/worktrees/demo",
                "/repo/.claude/worktrees/demo",
                true,
                1,
            ),
            ("sep", "/sep", false, 0),
        ] {
            let mut p = Probes::new(Some(d.path().join(dir)), &[]);
            let list = p.get("git.worktrees")["stdout"]
                .as_str()
                .unwrap()
                .to_owned();
            let here = p.get("git.toplevel")["stdout"].as_str().unwrap().to_owned();
            let here: Vec<_> = here.lines().collect();
            assert_eq!(here.len(), 3, "{dir}");
            assert!(here[0].ends_with(end), "{dir}: {here:?}");
            assert_eq!(here[1] != here[2], linked, "{dir}: {here:?}");
            let entry = format!("worktree {}", here[0]);
            assert_eq!(
                list.split('\0').filter(|s| *s == entry).count(),
                listed,
                "{dir}: {list}"
            );
        }
    }
    #[test]
    fn removed_directory_reports_errors() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Probes::new(Some(d.path().join("gone")), &[]);
        for name in ["git.worktrees", "git.toplevel"] {
            assert_eq!(p.get(name), json!({"error":"failed"}));
        }
    }
    #[cfg(unix)]
    #[test]
    fn toplevel_resolves_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git_in(&repo, &["init", "-q", "-b", "main"]);
        git_in(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git_in(&repo, &["worktree", "add", "-q", "../feat", "-b", "feat"]);
        let link = d.path().join("link");
        std::os::unix::fs::symlink(d.path().join("feat"), &link).unwrap();
        let root = |dir: PathBuf| {
            let here = Probes::new(Some(dir), &[]).get("git.toplevel");
            here["stdout"]
                .as_str()
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .to_owned()
        };
        let real = root(d.path().join("feat"));
        assert!(real.ends_with("/feat"), "{real}");
        assert_eq!(root(link), real);
    }
    #[cfg(unix)]
    #[test]
    fn output_and_time_limits() {
        assert_eq!(
            run(Command::new("sh").args(["-c", "printf abc"]), 500, 2),
            Err("failed")
        );
        assert_eq!(
            run(Command::new("sh").args(["-c", "sleep 5 & wait"]), 50, 2),
            Err("timeout")
        );
    }
}

#[cfg(windows)]
fn shell(s: &str) -> Option<Command> {
    use std::os::windows::process::CommandExt;
    let root = PathBuf::from(std::env::var_os("SystemRoot")?);
    if !root.is_absolute() {
        return None;
    }
    let mut cmd = Command::new(root.join(r"System32\cmd.exe"));
    cmd.raw_arg(format!(r#"/d /s /c "{s}""#));
    Some(cmd)
}
#[cfg(windows)]
fn memory() -> Value {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut data = MEMORYSTATUSEX::default();
    data.dwLength = std::mem::size_of_val(&data) as u32;
    if unsafe { GlobalMemoryStatusEx(&mut data) } == 0 {
        return json!({});
    }
    json!({"totalBytes":data.ullTotalPhys,"freeBytes":data.ullAvailPhys})
}
#[cfg(windows)]
pub(crate) mod windows {
    use super::*;
    use std::{os::windows::io::AsRawHandle, process::Child, ptr::null};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::*,
            JobObjects::*,
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };
    pub(crate) struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    impl Owned {
        fn new(handle: HANDLE) -> ProbeResult<Self> {
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err("failed");
            }
            Ok(Self(handle))
        }
    }
    // Spawn suspended so even a fast fork cannot escape the kill-on-close job.
    pub(crate) fn attach(child: &Child) -> ProbeResult<Owned> {
        unsafe {
            let job = Owned::new(CreateJobObjectW(null(), null()))?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0
            {
                return Err("failed");
            }
            let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
            let mut entry = THREADENTRY32::default();
            entry.dwSize = std::mem::size_of_val(&entry) as u32;
            let mut found = Thread32First(snapshot.0, &mut entry);
            while found != 0 {
                if entry.th32OwnerProcessID == child.id() {
                    let thread =
                        Owned::new(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))?;
                    if ResumeThread(thread.0) != u32::MAX {
                        return Ok(job);
                    }
                    break;
                }
                found = Thread32Next(snapshot.0, &mut entry);
            }
            Err("failed")
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn orphan_with_closed_output() {
    let d = tempfile::tempdir().unwrap();
    let marker = d.path().join("late");
    run(
        Command::new("sh").current_dir(d.path()).args([
            "-c",
            "(sleep .2; echo late > late) </dev/null >/dev/null 2>&1 &",
        ]),
        1000,
        1024,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(450));
    assert!(!marker.exists());
}
