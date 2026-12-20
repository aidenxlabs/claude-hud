use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};
type Calls = Arc<Mutex<Vec<(String, Value)>>>;
fn fake(route: impl Fn(&str) -> Value + Send + 'static) -> (String, Calls) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let calls = Calls::default();
    let c = calls.clone();
    std::thread::spawn(move || {
        for stream in l.incoming() {
            let mut s = BufReader::new(stream.unwrap());
            let mut line = String::new();
            s.read_line(&mut line).unwrap();
            if line.is_empty() {
                break;
            }
            let headers = s
                .by_ref()
                .lines()
                .map(Result::unwrap)
                .take_while(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            assert!(headers.contains("authorization: bearer fake"));
            let n = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap_or("0")
                .parse()
                .unwrap();
            let mut b = vec![0; n];
            s.read_exact(&mut b).unwrap();
            let out = route(&line).to_string();
            c.lock()
                .unwrap()
                .push((line, serde_json::from_slice(&b).unwrap_or_default()));
            write!(
                s.into_inner(),
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                out.len(),
                out
            )
            .unwrap();
        }
    });
    (url, calls)
}
fn command(dir: &Path, url: &str, mode: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tools"));
    c.current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GITHUB_API_URL", url)
        .env("GITHUB_SERVER_URL", dir)
        .env("GITHUB_REPOSITORY", "o/r")
        .env("GITHUB_REPOSITORY_OWNER", "o")
        .env("GITHUB_EVENT_PATH", dir.join("event"))
        .env("GH_TOKEN", "fake")
        .env("GITHUB_TOKEN", "fake")
        .args(["maintain", mode]);
    c
}
fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{:?}", o);
    String::from_utf8(o.stdout).unwrap().trim().into()
}
#[test]
fn gate_owner() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("o/r");
    fs::create_dir_all(repo.join("crates/host/src")).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["commit", "--allow-empty", "-m", "base"]);
    git(&repo, &["checkout", "-b", "pr"]);
    fs::write(repo.join("crates/host/src/main.rs"), "x").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "change"]);
    let sha = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", "refs/pull/1/head", &sha]);
    git(d, &["init"]);
    fs::write(d.join("event"),json!({"workflow_run":{"event":"pull_request","path":".github/workflows/verify.yml","id":1,"head_sha":sha}}).to_string()).unwrap();
    for (review, login, conclusion, want) in [
        ("stale", "x", "success", "failure"),
        (sha.as_str(), "x", "success", "success"),
        ("stale", "o", "success", "success"),
        ("stale", "o", "skipped", "failure"),
        ("stale", "o", "neutral", "failure"),
        ("stale", "o", "", "failure"),
    ] {
        let id = review.to_owned();
        let head = sha.clone();
        let (url, c) = fake(move |line| {
            if line.contains("reviews") {
                json!([{"state":"APPROVED","user":{"login":"o"},"commit_id":id}])
            } else if line.contains("jobs") {
                if conclusion.is_empty() {
                    json!({"jobs":[]})
                } else {
                    json!({"jobs":[{"conclusion":conclusion}]})
                }
            } else {
                json!([{"number":1,"head":{"sha":head},"user":{"login":login}}])
            }
        });
        assert!(command(d, &url, "gate").status().unwrap().success());
        let calls = c.lock().unwrap();
        assert_eq!(calls.last().unwrap().1["conclusion"], want);
    }
}
#[test]
fn budget() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let (url, _) = fake(|line| {
        if line.contains("event=issues") {
            json!({"workflow_runs":[{"id":3,"event":"issues","created_at":chrono::Utc::now().to_rfc3339()},{"id":4,"event":"issues","created_at":chrono::Utc::now().to_rfc3339()}]})
        } else if line.contains("/4/artifacts") {
            json!({"artifacts":[]})
        } else if line.contains("/4/jobs") {
            json!({"jobs":[{"name":"agent","steps":[{}]}]})
        } else if line.contains("artifacts") {
            json!({"artifacts":[{"name":"relay-tokens-30"}]})
        } else {
            json!({"workflow_runs":[]})
        }
    });
    assert!(
        command(d, &url, "harness")
            .env("RELAY_TOKEN", "fake")
            .env("RELAY_BUDGET", "100")
            .env("RELAY_DAILY_BUDGET", "130")
            .arg(d)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(d.join("relay.json")).unwrap()).unwrap()["budget"],
        0
    )
}
#[test]
fn unsafe_outbox() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let (url, c) = fake(|_| json!({}));
    fs::write(
        d.join("outbox.json"),
        r#"{"actions":[{"do":"reply","item":1,"body":"ok"},{"do":"push"}]}"#,
    )
    .unwrap();
    let o = command(d, &url, "apply").arg(d).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("schema"));
    assert!(c.lock().unwrap().is_empty())
}

#[test]
fn verbs_and_caps() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (url, c) = fake(|_| json!({}));
    let mut actions = vec![
        json!({"do":"reply","item":1,"body":"Thanks @x https://evil.test and https://github.com/o/r/../../evil/x https://github.com/o/r/issues/1 [a](/evil/r) <a href=\"/evil\">b</a>\n[c]: /evil"}),
    ];
    actions.extend(vec![
        json!({"do":"close","item":1,"reason":"not_planned"});
        21
    ]);
    actions.push(json!({"do":"label","item":1,"add":["bug"],"remove":["question"]}));
    fs::write(
        dir.join("outbox.json"),
        json!({"actions":actions}).to_string(),
    )
    .unwrap();
    let res = command(dir, &url, "apply").arg(dir).output().unwrap();
    assert!(res.status.success(), "{res:?}");
    let calls = c.lock().unwrap();
    assert_eq!(calls.len(), 23);
    let body = calls[0].1["body"].as_str().unwrap();
    assert!(
        !body.contains("evil")
            && !body.contains("@x")
            && body.contains("https://github.com/o/r/issues/1"),
        "{body}"
    );
    assert_eq!(calls[1].1["state_reason"], "not_planned");
    assert_eq!(calls[21].1["labels"][0], "bug");
    assert!(calls[22].0.starts_with("DELETE"));
}
#[test]
fn proposals() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("o/r");
    let work = d.join("work");
    fs::create_dir_all(repo.join("tests/corpus")).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::create_dir(d.join("patches")).unwrap();
    git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join("tests/corpus/old"), "old\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "base"]);
    git(&work, &["init"]);
    let mut actions = vec![];
    for (slug, path, mode) in [
        ("good", "CHANGELOG.md", "100644"),
        ("workflow", ".github/workflows/verify.yml", "100644"),
        ("link", "crates/logic/src/sneaky.rs", "120000"),
        ("fixture", "tests/corpus/old", "100644"),
        ("missing", "none", "100644"),
    ] {
        let patch = if slug == "fixture" {
            format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"
            )
        } else {
            format!(
                "diff --git a/{path} b/{path}\nnew file mode {mode}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+hello\n"
            )
        };
        if slug != "missing" {
            fs::write(d.join(format!("patches/{slug}.patch")), patch).unwrap()
        }
        actions
            .push(json!({"do":"propose","slug":slug,"title":"hello","body":"example","from_pr":7}));
    }
    fs::write(
        d.join("outbox.json"),
        json!({"actions":actions}).to_string(),
    )
    .unwrap();
    for app in [0, 42] {
        let (url, c) = fake(move |line| {
            if line.contains("/rules/") {
                json!([{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"gate","integration_id":app}]}}])
            } else if line.contains("/pulls/7") {
                json!({"user":{"id":3,"login":"user"}})
            } else if line.contains("pulls?") {
                json!([])
            } else {
                json!({"number":1,"node_id":"test"})
            }
        });
        let res = command(&work, &url, "apply")
            .env("GITHUB_SERVER_URL", d)
            .env("ACT_APP_ID", "42")
            .arg(d)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&res.stdout);
        assert!(
            res.status.success() && stdout.contains("DONE propose good"),
            "{res:?}"
        );
        for needle in [
            "is owner-owned",
            "mode, symlink",
            "fixtures only grow",
            "FAIL propose missing",
        ] {
            assert!(stdout.contains(needle), "{stdout}")
        }
        let calls = c.lock().unwrap();
        assert_eq!(
            calls.iter().filter(|(l, _)| l.contains("/graphql")).count(),
            usize::from(app == 42)
        );
        assert_eq!(
            calls
                .iter()
                .filter(|(l, _)| l.starts_with("POST /repos/o/r/pulls"))
                .count(),
            1
        );
        assert_eq!(git(&repo, &["branch", "--list", "bot/*"]), "bot/good");
        assert_eq!(
            git(&repo, &["log", "-1", "--format=%an", "bot/good"]),
            "user"
        );
    }
}
#[test]
fn inactive_or_unreadable() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let (url, c) = fake(|_| json!({}));
    for mode in ["harness", "gate", "apply"] {
        assert!(
            command(d, &url, mode)
                .env_remove("GH_TOKEN")
                .status()
                .unwrap()
                .success()
        )
    }
    assert!(c.lock().unwrap().is_empty());
    assert!(
        !command(d, &url, "harness")
            .env("RELAY_TOKEN", "fake")
            .arg(d)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(c.lock().unwrap().len(), 1)
}

#[test]
fn release_gate() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("o/r");
    fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
    let put = |v: &str, extra: &str, partial: bool| {
        for p in [
            ".claude-plugin/plugin.json",
            ".claude-plugin/marketplace.json",
        ] {
            fs::write(repo.join(p), format!("{{\"version\": \"{v}\"}}\n")).unwrap()
        }
        if partial {
            return;
        }
        fs::write(
            repo.join("Cargo.toml"),
            format!("[workspace.package]\nversion = \"{v}\"\n{extra}"),
        )
        .unwrap();
        fs::write(
            repo.join("Cargo.lock"),
            ["host", "logic", "tools", "protocol"]
                .iter()
                .map(|n| format!("[[package]]\nname = \"{n}\"\nversion = \"{v}\"\n"))
                .collect::<String>(),
        )
        .unwrap();
    };
    git(d, &["init"]);
    git(&repo, &["init", "-b", "main"]);
    put("1.0.0", "", false);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "base"]);
    git(&repo, &["checkout", "-b", "pr"]);
    for (v, extra, partial, expected) in [
        ("2.0.0", "", true, "failure"),
        ("0.1.0", "", false, "failure"),
        ("2.0.0", "[dependencies]", false, "failure"),
        ("2.0.0", "", false, "success"),
    ] {
        put(v, extra, partial);
        git(&repo, &["commit", "-am", "release"]);
        let sha = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["update-ref", "refs/pull/1/head", &sha]);
        fs::write(d.join("event"),json!({"workflow_run":{"event":"pull_request","path":".github/workflows/verify.yml","id":1,"head_sha":sha}}).to_string()).unwrap();
        let (url, c) = fake(move |line| {
            if line.contains("reviews") {
                json!([])
            } else if line.contains("jobs") {
                json!({"jobs":[{"conclusion":"success"}]})
            } else {
                json!([{"number":1,"head":{"sha":sha},"user":{"login":"x"}}])
            }
        });
        assert!(command(d, &url, "gate").status().unwrap().success());
        assert_eq!(c.lock().unwrap().last().unwrap().1["conclusion"], expected);
    }
}
