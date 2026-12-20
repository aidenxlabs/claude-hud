use crate::{
    launcher,
    storage::{hud, private_dir},
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{env, fs, io::Write, path::Path};
use tempfile::NamedTempFile;

fn shell(args: &[String]) -> Result<&str> {
    let mut chosen = if !cfg!(windows) {
        "posix"
    } else if env::var_os("MSYSTEM").is_some()
        || env::var("SHELL")
            .unwrap_or_default()
            .to_lowercase()
            .contains("bash")
    {
        "gitbash"
    } else {
        "powershell"
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--replace" => (),
            "--shell" => chosen = it.next().map(String::as_str).unwrap_or_default(),
            _ => bail!("unknown install option"),
        }
    }
    ensure!(
        matches!(chosen, "posix" | "gitbash" | "powershell"),
        "--shell must be one of posix, gitbash, powershell"
    );
    Ok(chosen)
}
fn check_powershell(value: &str) -> Result<()> {
    ensure!(
        !value.contains(['‘', '’', '‚', '‛', '“', '”', '„', '‟']),
        "unsafe PowerShell smart quote"
    );
    Ok(())
}

// Compare the complete launcher argument with the known installation path.
// Preserve the old POSIX Node and Windows cmd.exe forms only.
fn legacy_command(prefix: &str, base: &Path) -> Result<bool> {
    let path = base.join("statusline.mjs");
    let Some(path) = path.to_str() else {
        return Ok(false);
    };
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let runtime = regex::Regex::new(
        r#"^(?:node(?:\.exe)?|/[^\s;&|`$'"<>]*/node|'/(?:[^']|'\\'')*/node'|"(?:[a-zA-Z]:[\\/]|/)[^"$`]*[\\/]node(?:\.exe)?")$"#,
    )?;
    let quoted = format!("'{}'", path.replace('\'', r"'\''"));
    let simple = !path.contains(|c: char| c.is_whitespace() || ";&|$`'\"<>".contains(c));
    for arg in [Some(quoted), simple.then(|| path.to_owned())]
        .into_iter()
        .flatten()
    {
        if prefix
            .strip_suffix(&arg)
            .and_then(|p| p.strip_suffix(' '))
            .is_some_and(|r| runtime.is_match(r))
        {
            return Ok(true);
        }
    }
    let system = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let wrapper = format!(r#"{system}\System32\cmd.exe /d /s /c ""#);
    if let Some(runtime_path) = prefix
        .strip_prefix(&wrapper)
        .and_then(|s| s.strip_suffix(&format!(r#" "{path}"""#)))
    {
        return Ok(runtime.is_match(runtime_path));
    }
    Ok(false)
}
fn command(path: &Path, shell: &str) -> Result<String> {
    let s = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non Unicode path"))?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    ensure!(!s.chars().any(char::is_control), "unsafe installation path");
    if shell == "powershell" {
        check_powershell(s)?;
        return Ok(format!("& '{}'", s.replace('\'', "''")));
    }
    let s = if shell == "gitbash" && cfg!(windows) {
        s.replace('\\', "/")
    } else {
        s.to_string()
    };
    Ok(format!("'{}'", s.replace('\'', r"'\''")))
}
fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut tmp = NamedTempFile::new_in(path)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}
pub fn install(root: &Path, args: &[String]) -> Result<Value> {
    let shell = shell(args)?;
    private_dir(root)?;
    let root = root.canonicalize()?;
    let settings = root.join("settings.json");
    let exists = settings.try_exists()?;
    ensure!(
        exists || !settings.is_symlink(),
        "dangling settings symlink"
    );
    let target = if exists {
        settings.canonicalize()?
    } else {
        settings.clone()
    };
    ensure!(
        !exists || target.is_file(),
        "settings must be a regular file"
    );
    let original = if exists { fs::read(&target)? } else { vec![] };
    let text = std::str::from_utf8(&original)?.trim_start_matches('\u{feff}');
    let mut value: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text)?
    };
    ensure!(value.is_object(), "settings.json must contain an object");
    let base = hud(&root);
    let dir = base.join("bin");
    let exe = dir.join(launcher::name());
    let mut cmd = command(&exe, shell)?;
    let old = value["statusLine"]["command"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // Carry only a literal single argument. Never splice shell syntax into a new command.
    let extra = regex::Regex::new(r" --extra-cmd[ =](?:'([^'\r\n]+)'|([a-zA-Z0-9_./:-]+))$")?;
    let captures = extra.captures(&old);
    let prefix = captures
        .as_ref()
        .map_or(old.as_str(), |m| &old[..m.get(0).unwrap().start()]);
    let replaced = if old.is_empty() && value["statusLine"].is_null() {
        "none"
    } else if ["posix", "powershell", "gitbash"]
        .iter()
        .any(|s| command(&exe, s).is_ok_and(|c| c == prefix))
        || legacy_command(prefix, &base)?
        || prefix
            == r#"exec "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/plugins/claude-hud/statusline.cmd""#
    {
        if let Some(m) = captures {
            let arg = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
            if shell == "powershell" {
                check_powershell(arg)?;
            }
            cmd.push_str(&format!(" --extra-cmd '{arg}'"));
        }
        "claude-hud"
    } else {
        "other"
    };
    ensure!(
        replaced != "other" || args.iter().any(|s| s == "--replace"),
        "statusLine already runs another command. Ask the user, then run install --replace"
    );
    if replaced != "claude-hud" {
        value["statusLine"] = json!({})
    }
    value["statusLine"]["command"] = json!(cmd);
    value["statusLine"]["type"] = json!("command");
    let mut report =
        json!({"settingsPath":settings,"shell":shell,"command":cmd,"replaced":replaced});
    for d in [&root.join("plugins"), &base, &dir] {
        private_dir(d)?
    }
    let source = dir.join("source.json");
    let previous = base.join("previous-statusline.txt");
    for file in [&exe, &source, &previous] {
        ensure!(
            !file.is_symlink() && (!file.try_exists()? || file.is_file()) && target != *file,
            "unsafe installation file"
        )
    }
    let current = env::current_exe()?.canonicalize()?;
    let cache = env::var("CLAUDE_CODE_PLUGIN_CACHE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| crate::storage::expand(s.trim()))
        .unwrap_or_else(|| root.join("plugins"));
    let cache = cache.canonicalize().unwrap_or(cache).join("cache");
    let market = launcher::origin(&cache, &current);
    let info = json!({"market":market,"plugin":"claude-hud","cache":cache});
    let mut files = vec![];
    if current != exe {
        let mut bin = NamedTempFile::new_in(&dir)?;
        std::io::copy(&mut fs::File::open(current)?, &mut bin)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            bin.as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        bin.as_file().sync_all()?;
        files.push((exe, bin));
        files.push((source, stage(&dir, info.to_string().as_bytes())?));
    }
    if replaced == "other" {
        report["previousCommandPath"] = json!(previous);
        files.push((previous, stage(&base, old.as_bytes())?));
    }
    let updated = stage(target.parent().unwrap(), format!("{value:#}\n").as_bytes())?;
    if exists {
        updated
            .as_file()
            .set_permissions(fs::metadata(&target)?.permissions())?;
        let mut backup = tempfile::Builder::new()
            .prefix("settings.json.bak.")
            .tempfile_in(&root)?;
        backup.write_all(&original)?;
        backup.as_file().sync_all()?;
        report["backupPath"] = json!(backup.keep()?.1);
    }
    // Keep prior files for rollback until the settings rename commits the installation.
    let rollback = tempfile::tempdir_in(&base)?;
    let mut undo = vec![];
    files.push((target.clone(), updated));
    for (dest, tmp) in files {
        let result = (|| -> Result<_> {
            let prior = if dest != target && dest.try_exists()? {
                let p = rollback.path().join(undo.len().to_string());
                fs::hard_link(&dest, &p)?;
                Some(p)
            } else {
                None
            };
            tmp.persist(&dest)?;
            Ok(prior)
        })();
        match result {
            Ok(prior) => undo.push((dest, prior)),
            Err(e) => {
                for (path, prior) in undo.into_iter().rev() {
                    if let Some(p) = prior {
                        fs::rename(p, path)?
                    } else {
                        fs::remove_file(path)?
                    }
                }
                return Err(e);
            }
        }
    }
    Ok(report)
}
