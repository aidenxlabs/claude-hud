use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
const TARGETS: [&str; 5] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
];
fn filename(target: &str) -> &'static str {
    if target.contains("windows") {
        "claude-hud.exe"
    } else {
        "claude-hud"
    }
}
pub(crate) fn verify_distribution(root: &Path, full: bool) -> Result<()> {
    let base = root.join("bin");
    if !full && !base.try_exists()? && !base.is_symlink() {
        return Ok(());
    }
    ensure!(
        fs::symlink_metadata(&base)?.is_dir(),
        "invalid binary directory"
    );
    let mut count = 0;
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        let dir = entry.path();
        let name = entry.file_name();
        let target = name.to_str().unwrap_or_default();
        ensure!(
            entry.file_type()?.is_dir() && TARGETS.contains(&target),
            "unexpected target {target}"
        );
        let file = filename(target);
        let read = |name: &str| -> Result<Vec<u8>> {
            let path = dir.join(name);
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                meta.is_file() && meta.len() > 0 && meta.len() <= 256 << 20,
                "invalid package file {name}"
            );
            #[cfg(unix)]
            if name == file && !target.contains("windows") {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                ensure!(
                    meta.permissions().mode() & 0o111 != 0 && meta.nlink() == 1,
                    "invalid executable permissions or links"
                );
            }
            Ok(fs::read(path)?)
        };
        let manifest: Value = serde_json::from_slice(&read("manifest.json")?)?;
        let sha = format!("{:x}", Sha256::digest(read(file)?));
        ensure!(
            manifest["name"] == "claude-hud"
                && manifest["version"] == env!("CARGO_PKG_VERSION")
                && manifest["target"] == target
                && manifest["sha256"] == sha
                && read("SHA256SUMS")? == format!("{sha}  {file}\n").as_bytes(),
            "release metadata mismatch for {target}"
        );
        count += 1;
    }
    ensure!(
        (!full && count == 1) || count == TARGETS.len(),
        "incomplete release"
    );
    Ok(())
}
fn assemble(root: &Path, build: &Path, single: Option<&str>) -> Result<()> {
    let stage = tempfile::tempdir_in(build)?;
    let version = env!("CARGO_PKG_VERSION");
    let targets = single.map_or_else(|| TARGETS.to_vec(), |t| vec![t]);
    for target in targets {
        ensure!(TARGETS.contains(&target), "unsupported target");
        let file = filename(target);
        let input = build.join(target).join("release").join(file);
        ensure!(
            fs::symlink_metadata(&input).is_ok_and(|m| m.is_file() && m.len() > 0),
            "missing release binary {}",
            input.display()
        );
        let bytes = fs::read(input)?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let manifest = json!({"version":version,"target":target,"sha256":hash,"name":"claude-hud"});
        let mut outputs = vec![target];
        if single.is_none() {
            outputs.extend(["marketplace", "patch"]);
        }
        for output in outputs {
            let base = stage.path().join(output);
            for entry in [
                ".claude-plugin/plugin.json",
                ".claude-plugin/marketplace.json",
                "skills/hud/SKILL.md",
                "LICENSE",
            ] {
                let src = root.join(entry);
                ensure!(
                    fs::symlink_metadata(&src)?.is_file(),
                    "unsafe package input"
                );
                let dest = base.join(entry);
                fs::create_dir_all(dest.parent().unwrap())?;
                if entry.ends_with(".json") {
                    let v: Value = serde_json::from_slice(&fs::read(&src)?)?;
                    let meta = if entry.ends_with("marketplace.json") {
                        ensure!(
                            v["plugins"][0]["source"] == "./"
                                && v["plugins"][0]["name"] == "claude-hud",
                            "invalid marketplace"
                        );
                        &v["metadata"]
                    } else {
                        &v
                    };
                    ensure!(
                        v["name"] == "claude-hud" && meta["version"] == version,
                        "release metadata mismatch"
                    );
                }
                fs::copy(src, dest)?;
            }
            let bin = base.join("bin").join(target);
            fs::create_dir_all(&bin)?;
            fs::write(bin.join(file), &bytes)?;
            #[cfg(unix)]
            if !target.contains("windows") {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(bin.join(file), fs::Permissions::from_mode(0o755))?;
            }
            fs::write(bin.join("manifest.json"), format!("{manifest:#}\n"))?;
            fs::write(bin.join("SHA256SUMS"), format!("{hash}  {file}\n"))?;
        }
    }
    let out = build.join("distribution");
    let (from, to) = if let Some(t) = single {
        fs::create_dir_all(&out)?;
        ensure!(
            fs::symlink_metadata(&out)?.is_dir(),
            "invalid distribution folder"
        );
        (stage.path().join(t), out.join(t))
    } else {
        (stage.path().to_owned(), out)
    };
    ensure!(
        !to.try_exists()?,
        "move existing {} before packaging",
        to.display()
    );
    fs::rename(from, to)?;
    Ok(())
}
pub fn run(args: &[String]) -> Result<()> {
    let target = match args {
        [] => None,
        [flag, t] if flag == "--target" => Some(t.as_str()),
        _ => bail!("package [--target <triple>]"),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assemble(root.as_path(), &root.join("target"), target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_release_requires_every_target() -> anyhow::Result<()> {
        let work = tempfile::tempdir()?;
        let dir = work.path();
        let out = dir.join("distribution");
        for target in TARGETS {
            assert!(
                assemble(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../..")
                        .as_path(),
                    dir,
                    None
                )
                .is_err()
            );
            assert!(!out.exists());
            let path = dir.join(target).join("release");
            fs::create_dir_all(&path)?;
            fs::write(path.join(filename(target)), target)?;
        }
        assemble(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .as_path(),
            dir,
            None,
        )?;
        for target in TARGETS {
            for kind in ["marketplace", "patch", target] {
                let bin = out.join(kind).join("bin").join(target);
                let manifest: serde_json::Value =
                    serde_json::from_slice(&fs::read(bin.join("manifest.json"))?)?;
                assert_eq!(manifest["target"], target);
                assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
                assert_eq!(
                    manifest["sha256"],
                    format!(
                        "{:x}",
                        Sha256::digest(fs::read(bin.join(filename(target)))?)
                    )
                );
            }
        }
        let verify = || crate::verify::run(&["release".into(), out.display().to_string()]);
        verify()?;
        for kind in ["marketplace", "patch"] {
            let bundle = out.join(kind);
            let bin = bundle.join("bin");
            for target in &TARGETS[1..] {
                fs::rename(bin.join(target), dir.join(format!("held-{target}")))?;
                assert!(verify().is_err());
            }
            crate::verify::manifests(&bundle)?;
            fs::rename(&bin, dir.join("held-bin"))?;
            crate::verify::manifests(&bundle)?;
            assert!(verify().is_err());
            fs::rename(dir.join("held-bin"), &bin)?;
            for target in &TARGETS[1..] {
                fs::rename(dir.join(format!("held-{target}")), bin.join(target))?;
            }
            verify()?;
        }
        let market = out.join("marketplace");
        crate::verify::manifests(&market)?;
        let bin = market.join("bin").join(TARGETS[0]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let exe = bin.join(filename(TARGETS[0]));
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o644))?;
            assert!(crate::verify::manifests(&market).is_err());
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
            fs::hard_link(&exe, dir.join("extra-link"))?;
            assert!(crate::verify::manifests(&market).is_err());
            fs::remove_file(dir.join("extra-link"))?;
            crate::verify::manifests(&market)?;
        }
        fs::write(bin.join(filename(TARGETS[0])), b"changed")?;
        assert!(crate::verify::manifests(&market).is_err());
        fs::write(bin.join(filename(TARGETS[0])), TARGETS[0])?;
        let file = bin.join("manifest.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&file)?)?;
        manifest["version"] = json!("0.0.1");
        fs::write(file, manifest.to_string())?;
        assert!(crate::verify::manifests(&market).is_err());
        Ok(())
    }
}
