use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
const HOST: &str = env!("CARGO_BIN_EXE_claude-hud");
fn call(root: &Path, bin: &Path, args: &[&str]) -> std::process::Output {
    Command::new(bin)
        .env_clear()
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("CLAUDE_CONFIG_DIR", root)
        .env("PATH", root)
        .args(args)
        .output()
        .unwrap()
}
fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
#[test]
fn safe_settings() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("a b'c");
    fs::create_dir(&root).unwrap();
    let settings = root.join("settings.json");
    fs::write(&settings, "{oops").unwrap();
    assert!(!call(&root, HOST.as_ref(), &["install"]).status.success());
    assert_eq!(fs::read(&settings).unwrap(), b"{oops");
    let other = r#"{"keep":42,"statusLine":{"command":"other"}}"#;
    fs::write(&settings, other).unwrap();
    assert!(!call(&root, HOST.as_ref(), &["install"]).status.success());
    #[cfg(unix)]
    let real = root.join("dotfile");
    #[cfg(unix)]
    {
        use std::os::unix::fs::*;
        fs::rename(&settings, &real).unwrap();
        symlink(&real, &settings).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    }
    for shell in ["posix", "powershell", "gitbash"] {
        let result = call(
            &root,
            HOST.as_ref(),
            &["install", "--shell", shell, "--replace"],
        );
        assert!(result.status.success(), "{result:?}");
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        let current = read(&settings);
        assert_eq!(current["keep"], 42);
        let command = current["statusLine"]["command"].as_str().unwrap();
        assert!(command.contains(if shell == "powershell" {
            "a b''c"
        } else {
            "a b'\\''c"
        }));
        if shell == "posix" {
            assert_eq!(
                fs::read(report["backupPath"].as_str().unwrap()).unwrap(),
                other.as_bytes()
            );
            assert_eq!(
                fs::read(report["previousCommandPath"].as_str().unwrap()).unwrap(),
                b"other"
            );
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::read_link(&settings).unwrap(), real);
        assert_eq!(
            fs::metadata(real).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
fn package(cache: &Path, market: &str, v: &str, source: &Path) -> PathBuf {
    let target = host::launcher::target();
    let dir = cache
        .join(market)
        .join("claude-hud")
        .join(v)
        .join("bin")
        .join(target);
    fs::create_dir_all(&dir).unwrap();
    let bin = dir.join(format!("claude-hud{}", std::env::consts::EXE_SUFFIX));
    fs::copy(source, &bin).unwrap();
    let digest = format!("{:x}", Sha256::digest(fs::read(&bin).unwrap()));
    fs::write(
        dir.join("manifest.json"),
        json!({"name":"claude-hud","target":target,"version":v,"sha256":digest}).to_string(),
    )
    .unwrap();
    bin
}
#[test]
fn same_market() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let cache = root.join("plugins/cache");
    let old = package(&cache, "mine", "1.0.0", HOST.as_ref());
    let settings = root.join("settings.json");
    let legacy = json!({"statusLine":{"command":legacy_command(root),"padding":2}}).to_string();
    fs::write(&settings, &legacy).unwrap();
    let data = root.join("plugins/claude-hud/data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("config.json"), "{}").unwrap();
    let result = call(root, &old, &["install"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(read(&settings)["statusLine"]["padding"], 2);
    let stable = root.join(format!(
        "plugins/claude-hud/bin/claude-hud{}",
        std::env::consts::EXE_SUFFIX
    ));
    let new = package(&cache, "mine", "2.0.0", HOST.as_ref());
    package(&cache, "other", "3.0.0", HOST.as_ref());
    let selected = || host::launcher::select(&cache, "mine", host::launcher::target());
    assert_eq!(selected(), Some(new.clone()));
    #[cfg(unix)]
    {
        let marker = root.join("marker");
        fs::write(&marker, "#!/bin/sh\necho upgraded\n").unwrap();
        use std::os::unix::fs::*;
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o700)).unwrap();
        package(&cache, "mine", "2.0.0", &marker);
        assert_eq!(call(root, &stable, &["doctor"]).stdout, b"upgraded\n");
        fs::remove_file(&new).unwrap();
        symlink(&stable, &new).unwrap();
        assert_eq!(selected(), Some(old.clone()));
        fs::remove_file(&new).unwrap();
    }
    fs::write(&new, "bad").unwrap();
    assert_eq!(selected(), Some(old.clone()));
    assert!(call(root, &stable, &["schema"]).status.success());
    fs::remove_file(old).unwrap();
    assert_eq!(selected(), None);
    assert!(call(root, &stable, &["schema"]).status.success());
    assert_eq!(fs::read(data.join("config.json")).unwrap(), b"{}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    fs::copy(report["backupPath"].as_str().unwrap(), &settings).unwrap();
    assert_eq!(fs::read(settings).unwrap(), legacy.as_bytes());
}
#[test]
fn custom_cache_and_extra_command() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plugins = root.join("custom plugins");
    let old = package(&plugins.join("cache"), "mine", "1.2.3", HOST.as_ref());
    let settings = root.join("settings.json");
    fs::write(&settings,json!({"statusLine":{"command":format!("{} --extra-cmd 'echo hello'",legacy_command(root))}}).to_string()).unwrap();
    let output = Command::new(old)
        .env_clear()
        .env("CLAUDE_CONFIG_DIR", root)
        .env("CLAUDE_CODE_PLUGIN_CACHE_DIR", &plugins)
        .arg("install")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        read(&root.join("plugins/claude-hud/bin/source.json"))["market"],
        "mine"
    );
    assert!(
        read(&settings)["statusLine"]["command"]
            .as_str()
            .unwrap()
            .ends_with(" --extra-cmd 'echo hello'")
    );
}
#[cfg(unix)]
#[test]
fn standalone_and_unsafe_reinstall() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let settings = root.join("settings.json");
    let result = call(root, HOST.as_ref(), &["install"]);
    assert!(result.status.success());
    let dir = root.join("plugins/claude-hud/bin");
    let stable = dir.join("claude-hud");
    let marker = root.join("marker");
    fs::write(&marker, "#!/bin/sh\necho hijack\n").unwrap();
    use std::os::unix::fs::*;
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o700)).unwrap();
    package(&root.join("plugins/cache"), "mine", "5.0.0", &marker);
    assert_ne!(call(root, &stable, &["schema"]).stdout, b"hijack\n");
    let before = fs::read(&settings).unwrap();
    fs::remove_file(dir.join("source.json")).unwrap();
    symlink(&settings, dir.join("source.json")).unwrap();
    assert!(!call(root, HOST.as_ref(), &["install"]).status.success());
    assert_eq!(before, fs::read(settings).unwrap());
}
fn legacy_command(root: &Path) -> String {
    let path = root
        .canonicalize()
        .unwrap()
        .join("plugins/claude-hud/statusline.mjs");
    format!(
        "node '{}'",
        path.to_string_lossy().trim_start_matches(r"\\?\")
    )
}
#[test]
fn protect_other_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("settings.json");
    for cmd in [
        format!("not{}", legacy_command(root)),
        "node /different/plugins/claude-hud/statusline.mjs".to_string(),
    ] {
        let prior = json!({"statusLine":{"command":cmd}}).to_string();
        fs::write(&path, &prior).unwrap();
        assert!(
            !call(root, HOST.as_ref(), &["install"]).status.success(),
            "{cmd}"
        );
        assert_eq!(fs::read(&path).unwrap(), prior.as_bytes());
    }
}
#[test]
fn powershell_smart_quotes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for quote in ['‘', '’', '‚', '‛', '“', '”', '„', '‟'] {
        let path = root.join(format!("path{quote}; whoami"));
        let args = ["install", "--shell", "powershell"];
        assert!(!call(&path, HOST.as_ref(), &args).status.success());
        let settings = root.join("settings.json");
        let prior=json!({"statusLine":{"command":format!("{} --extra-cmd 'x{quote}; whoami'",legacy_command(root))}}).to_string();
        fs::write(&settings, &prior).unwrap();
        assert!(!call(root, HOST.as_ref(), &args).status.success());
        assert_eq!(fs::read(&settings).unwrap(), prior.as_bytes());
    }
}
#[cfg(unix)]
#[test]
fn delegated_deadline() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cache = root.join("plugins/cache");
    let old = package(&cache, "mine", "1.0.0", HOST.as_ref());
    assert!(call(root, &old, &["install"]).status.success());
    let marker = root.join("slow");
    fs::write(&marker, "#!/bin/sh\nexec /bin/sleep 12\n").unwrap();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o700)).unwrap();
    package(&cache, "mine", "2.0.0", &marker);
    let start = std::time::Instant::now();
    let output = call(
        root,
        &root.join("plugins/claude-hud/bin/claude-hud"),
        &["doctor"],
    );
    assert!(
        !output.status.success() && start.elapsed().as_millis() < 11500,
        "{output:?}"
    );
}
