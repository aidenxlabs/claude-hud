#![cfg(unix)]
use host::{Resources, execute, storage, terminal};
use protocol::Input;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn repo(project: &Path, mode: &str) {
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(project)
            .args([
                "-c",
                "user.name=Golden",
                "-c",
                "user.email=golden@example.com",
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
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    match mode {
        "ahead" => {
            git(&["init", "-q", "--bare", "../remote.git"]);
            git(&["remote", "add", "origin", "../remote.git"]);
            git(&["push", "-q", "-u", "origin", "main"]);
            for msg in ["two", "three"] {
                git(&["commit", "-q", "--allow-empty", "-m", msg]);
            }
        }
        "dirty" => {
            fs::write(project.join("tracked.txt"), "one\n").unwrap();
            git(&["add", "tracked.txt"]);
            git(&["commit", "-q", "-m", "add file"]);
            fs::write(project.join("tracked.txt"), "one\ntwo\nthree\n").unwrap();
            fs::write(project.join("untracked.txt"), "new\n").unwrap();
        }
        _ => {}
    }
}
fn single_component(s: &str) -> bool {
    Path::new(s).file_name().is_some_and(|n| n == s)
}
fn render(spec: &Value) -> String {
    for key in ["projectName", "transcript"] {
        if let Some(name) = spec[key].as_str() {
            assert!(single_component(name), "invalid fixture {key}");
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let home = base.join("home");
    let dir = home.join(".claude");
    let project = home
        .join("dev")
        .join(spec["projectName"].as_str().unwrap_or("my-project"));
    let tr = dir.join("projects/golden/transcript.jsonl");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(tr.parent().unwrap()).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden")
            .join(spec["transcript"].as_str().unwrap_or("transcript.jsonl")),
        &tr,
    )
    .unwrap();
    if let Some(config) = spec.get("config") {
        let root = storage::hud(&dir);
        fs::create_dir_all(&root).unwrap();
        storage::save(&root.join("config.json"), config).unwrap();
    }
    if let Some(mode) = spec["git"].as_str() {
        repo(&project, mode);
    }
    fn substitute(v: &mut Value, project: &Path, tr: &Path) {
        match v {
            Value::String(s) => {
                *s = s
                    .replace("<PROJECT>", project.to_str().unwrap())
                    .replace("<TRANSCRIPT>", tr.to_str().unwrap())
            }
            Value::Array(a) => a.iter_mut().for_each(|item| substitute(item, project, tr)),
            Value::Object(m) => m
                .values_mut()
                .for_each(|item| substitute(item, project, tr)),
            _ => {}
        }
    }
    let mut stdin = spec["stdin"].clone();
    substitute(&mut stdin, &project, &tr);
    let input = Input {
        stdin,
        now: spec["now"].as_i64().unwrap(),
        columns: spec["columns"].as_u64().map(|n| n as usize),
        command: vec![],
        facts: json!({"platform":host::platform(),"env":{"HOME":home,"TZ":"UTC","LANG":"en_US.UTF-8"},"timezoneOffset":0}),
    };
    let mut res = Resources::new(&dir, &input, &[]);
    let out = execute(&input, &mut res).unwrap();
    assert!(!out.failed);
    out.lines
        .iter()
        .map(|s| terminal::filter(s, &input.stdin))
        .collect::<Vec<_>>()
        .join("\n")
        .replace(
            url::Url::from_file_path(&base).unwrap().as_str(),
            "file://<BASE>",
        )
        .replace(base.to_str().unwrap(), "<BASE>")
        .replace('\x1b', "\\e")
        .replace('\u{a0}', "<NBSP>")
        .trim_end()
        .to_string()
}
#[test]
fn golden() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../tests/golden/cases.json")).unwrap();
    let expected = include_str!("../../../tests/golden/expected.txt")
        .split("### ")
        .skip(1)
        .collect::<Vec<_>>();
    assert_eq!(cases.len(), expected.len());
    let mut missed = vec![];
    for (spec, block) in cases.iter().zip(expected) {
        let (name, body) = block.split_once('\n').unwrap();
        assert_eq!(spec["name"], name);
        let actual = render(spec);
        if actual != body.trim_end_matches('\n') {
            eprintln!("FAIL {name}\nactual: {actual}\nexpected: {body}");
            missed.push(name);
        }
    }
    assert!(missed.is_empty(), "{} failed: {:?}", missed.len(), missed);
}

#[test]
fn escaped_project_path() {
    let mut spec: Value =
        serde_json::from_str::<Vec<Value>>(include_str!("../../../tests/golden/cases.json"))
            .unwrap()
            .remove(0);
    spec["projectName"] = json!("work\\dir\"quoted");
    assert!(render(&spec).contains("quoted"));
}

#[test]
fn fixture_paths_stay_local() {
    for bad in ["/absolute", "../outside", "..", ".", "a/b", ""] {
        assert!(!single_component(bad), "{bad}");
    }
    assert!(single_component("safe project"));
}
