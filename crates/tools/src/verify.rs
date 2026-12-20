use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use wasmparser::{Parser, Payload};
pub(crate) fn manifests(root: &Path) -> Result<()> {
    check_bundle(root, false)
}
fn check_bundle(root: &Path, full: bool) -> Result<()> {
    let get = |file: &str| -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(
            root.join(".claude-plugin").join(file),
        )?)?)
    };
    let plugin = get("plugin.json")?;
    let market = get("marketplace.json")?;
    ensure!(
        plugin["version"] == market["metadata"]["version"]
            && plugin["version"] == env!("CARGO_PKG_VERSION"),
        "version mismatch across manifests"
    );
    ensure!(
        plugin["name"] == "claude-hud"
            && market["plugins"][0]["source"] == "./"
            && market["plugins"][0]["name"] == plugin["name"],
        "invalid plugin source"
    );
    crate::package::verify_distribution(root, full)
}
fn imports(file: &Path) -> Result<()> {
    let bytes = fs::read(file)?;
    let mut allowed = std::collections::BTreeSet::from(["ask", "receive"]);
    for part in Parser::new(0).parse_all(&bytes) {
        if let Payload::ImportSection(section) = part? {
            for item in section {
                let i = item?;
                ensure!(
                    i.module == "hud"
                        && allowed.remove(i.name)
                        && matches!(i.ty, wasmparser::TypeRef::Func(_)),
                    "unauthorized import {}.{}",
                    i.module,
                    i.name
                );
            }
        }
    }
    ensure!(allowed.is_empty(), "missing guest ABI");
    Ok(())
}
fn check(cmd: &mut Command) -> Result<()> {
    ensure!(cmd.status()?.success(), "verification failed for {cmd:?}");
    Ok(())
}
fn check_graph(graph: &str, v: &Value) -> Result<()> {
    use std::collections::BTreeSet;
    let block = graph
        .split_once("```mermaid")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(block, _)| block)
        .ok_or_else(|| anyhow::anyhow!("missing architecture diagram"))?;
    let mut declared = BTreeSet::new();
    for line in block.lines().map(str::trim) {
        if line.is_empty() || line == "graph TD" || line == "tools" {
            continue;
        }
        let (from, to) = line
            .split_once("-->")
            .ok_or_else(|| anyhow::anyhow!("invalid architecture line {line}"))?;
        ensure!(
            declared.insert((from.trim(), to.trim())),
            "duplicate architecture edge"
        );
    }
    let mut actual = BTreeSet::new();
    let mut names = vec![];
    for pkg in v["packages"].as_array().unwrap() {
        let name = pkg["name"].as_str().unwrap();
        names.push(name);
        let dir = Path::new(pkg["manifest_path"].as_str().unwrap())
            .parent()
            .unwrap();
        for t in pkg["targets"].as_array().unwrap() {
            let path = Path::new(t["src_path"].as_str().unwrap()).strip_prefix(dir)?;
            for k in t["kind"].as_array().unwrap() {
                let allowed = match k.as_str().unwrap() {
                    "test" => path.starts_with("tests"),
                    "custom-build" => name == "host" && path == Path::new("build.rs"),
                    "bin" => {
                        matches!(name, "host" | "tools")
                            && path == Path::new("src/main.rs")
                            && t["name"]
                                == if name == "host" {
                                    "claude-hud"
                                } else {
                                    "tools"
                                }
                    }
                    "cdylib" | "rlib" => name == "logic" && path == Path::new("src/lib.rs"),
                    "lib" => matches!(name, "protocol" | "host") && path == Path::new("src/lib.rs"),
                    _ => false,
                };
                ensure!(allowed, "unexpected Cargo target {name} {path:?}");
            }
        }
        for dep in pkg["dependencies"].as_array().unwrap() {
            if dep["path"].is_null() {
                continue;
            }
            let to = dep["name"].as_str().unwrap();
            ensure!(
                matches!((name, to), ("host" | "logic", "protocol")),
                "unexpected edge"
            );
            actual.insert((name, to));
        }
    }
    names.sort_unstable();
    ensure!(
        names == ["host", "logic", "protocol", "tools"],
        "unexpected workspace members"
    );
    ensure!(
        declared == actual && actual.len() == 2,
        "diagram disagrees with Cargo"
    );
    Ok(())
}
fn architecture() -> Result<()> {
    let graph = fs::read_to_string("ARCHITECTURE.md")?;
    let metadata = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--format-version",
            "1",
            "--no-deps",
        ])
        .output()?;
    ensure!(metadata.status.success(), "cargo metadata failed");
    let v: Value = serde_json::from_slice(&metadata.stdout)?;
    check_graph(&graph, &v)?;
    check(Command::new("cargo").args([
        "build",
        "--offline",
        "--release",
        "--locked",
        "-p",
        "logic",
        "--target",
        "wasm32-unknown-unknown",
    ]))?;
    let target = std::path::PathBuf::from(v["target_directory"].as_str().unwrap());
    imports(&target.join("wasm32-unknown-unknown/release/logic.wasm"))
}
pub fn run(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("screenshot") if args.len() == 2 => crate::e2e::screenshot(Path::new(&args[1])),
        Some("screen") if args.len() == 4 => crate::e2e::screen(
            &fs::read_to_string(&args[1])?,
            Path::new(&args[2]),
            args[3].parse()?,
        ),
        Some("e2e") if args.len() == 4 => crate::e2e::integration(
            Path::new(&args[1]),
            Path::new(&args[2]),
            Path::new(&args[3]),
        ),
        Some("mock") => crate::e2e::mock(),
        Some("prepare") => crate::e2e::prepare(Path::new(
            args.get(1)
                .ok_or_else(|| anyhow::anyhow!("pass temporary directory"))?,
        ))
        .map(|_| ()),
        Some("release") if args.len() == 2 => {
            for name in ["marketplace", "patch"] {
                let bundle = Path::new(&args[1]).join(name);
                ensure!(
                    fs::symlink_metadata(&bundle)?.is_dir(),
                    "invalid {name} bundle"
                );
                check_bundle(&bundle, true)?;
            }
            Ok(())
        }
        Some("release") => bail!("verify release <distribution-directory>"),
        Some("manifests") => manifests(Path::new(args.get(1).map(String::as_str).unwrap_or("."))),
        Some("imports") => imports(Path::new(
            args.get(1)
                .ok_or_else(|| anyhow::anyhow!("provide a wasm file"))?,
        )),
        Some("arch") => architecture(),
        Some("corpus" | "golden" | "security" | "install") => check(Command::new("cargo").args([
            "test",
            "--offline",
            "--locked",
            "-p",
            "host",
            "--test",
            &args[0],
        ])),
        None => {
            manifests(Path::new("."))?;
            architecture()?;
            check(Command::new("cargo").args(["test", "--offline", "--locked", "--workspace"]))
        }
        Some(name) => bail!("unknown verification check {name}"),
    }
}

#[test]
fn architecture_rejects_unused_edges_and_guest_native_code() {
    let meta = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--frozen"])
        .output()
        .unwrap();
    let mut v: Value = serde_json::from_slice(&meta.stdout).unwrap();
    let graph = include_str!("../../../ARCHITECTURE.md");
    check_graph(graph, &v).unwrap();
    assert!(
        check_graph(
            &graph.replace("graph TD", "graph TD\n    logic --> host"),
            &v
        )
        .is_err()
    );
    assert!(
        check_graph(
            &graph.replace("graph TD", "graph TD\n    host --> protocol"),
            &v
        )
        .is_err()
    );
    assert!(check_graph(&graph.replace("```mermaid", ""), &v).is_err());
    let pkg = v["packages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["name"] == "logic")
        .unwrap();
    let script = Path::new(pkg["manifest_path"].as_str().unwrap()).with_file_name("build.rs");
    pkg["targets"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name":"build","kind":["custom-build"],"src_path":script}));
    assert!(
        check_graph(graph, &v)
            .unwrap_err()
            .to_string()
            .contains("unexpected Cargo target")
    );
}
