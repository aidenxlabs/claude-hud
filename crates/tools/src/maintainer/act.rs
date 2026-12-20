use super::*;
fn valid(s: &V, v: &V) -> bool {
    if let Some(c) = s.get("const") {
        return c == v;
    }
    if let Some(a) = s["enum"].as_array() {
        return a.contains(v);
    }
    if let Some(a) = s["oneOf"].as_array() {
        return a.iter().filter(|x| valid(x, v)).count() == 1;
    }
    match string(&s["type"]) {
        "integer" => v
            .as_u64()
            .is_some_and(|n| n >= s["minimum"].as_u64().unwrap_or_default()),
        "string" => v.as_str().is_some_and(|t| {
            s["maxLength"]
                .as_u64()
                .is_none_or(|n| t.encode_utf16().count() <= n as usize)
                && s["pattern"]
                    .as_str()
                    .is_none_or(|p| Regex::new(p).unwrap().is_match(t))
        }),
        "array" => v.as_array().is_some_and(|a| {
            a.len() <= s["maxItems"].as_u64().unwrap() as usize
                && a.iter().all(|x| valid(&s["items"], x))
        }),
        "object" => v.as_object().is_some_and(|o| {
            s["required"]
                .as_array()
                .unwrap()
                .iter()
                .all(|k| o.contains_key(string(k)))
                && o.iter().all(|(k, x)| valid(&s["properties"][k], x))
        }),
        _ => false,
    }
}
fn clean(repo: &str, s: &str) -> String {
    let re=Regex::new(r#"(?im)(\]\(\s*<?|^ {0,3}\[[^\]\n]+\]:[ \t]*<?|\b(?:href|src)\s*=\s*["']?)([^\s<>()"'\x60]+)|((?:\b[a-z][a-z0-9+.-]*:)?//[^\s<>()\[\]"'\x60]+|\bwww\.[^\s<>()\[\]"'\x60]+)"#).unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        let link = c.get(2).or(c.get(3)).unwrap().as_str();
        if link.starts_with(&format!("https://github.com/{repo}/"))
            && url::Url::parse(link).is_ok_and(|u| u.as_str() == link)
        {
            c[0].to_owned()
        } else {
            format!("{}[link removed]", c.get(1).map_or("", |m| m.as_str()))
        }
    })
    .replace('@', "@\u{200b}")
}
fn agent(path: &str) -> bool {
    if !path.is_ascii() {
        return false;
    }
    let p = path.to_ascii_lowercase();
    if matches!(
        p.as_str(),
        "crates/logic/src/wasm.rs" | "crates/logic/src/lib.rs"
    ) {
        return false;
    }
    static ALLOWED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(?:crates/logic/src/[\w./-]+\.rs|(?:crates/logic/)?tests/[\w./-]+|(?:readme|readme\.zh|changelog|claude|architecture|contributing|maintainer/playbook)\.md)$").unwrap()
    });
    !p.starts_with("tests/golden/") && ALLOWED.is_match(&p)
}
const RELEASE: [&str; 4] = [
    ".claude-plugin/plugin.json",
    ".claude-plugin/marketplace.json",
    "Cargo.toml",
    "Cargo.lock",
];
impl Github {
    fn git(&self, args: &[&str]) -> Result<String> {
        let auth = STANDARD.encode(format!("x-access-token:{}", self.token));
        exec(
            cmd("git")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_CONFIG_COUNT", "1")
                .env(
                    "GIT_CONFIG_KEY_0",
                    format!(
                        "http.{}/.extraheader",
                        setting("GITHUB_SERVER_URL", "https://github.com")
                    ),
                )
                .env("GIT_CONFIG_VALUE_0", format!("AUTHORIZATION: basic {auth}"))
                .args(["-c", "core.hooksPath=/dev/null"])
                .args(args),
        )
    }
    fn release(&self, base: &str, head: &str) -> Result<()> {
        let show = |r: &str, p: &str| self.git(&["show", &format!("{r}:{p}")]);
        let version = |r: &str| -> Result<semver::Version> {
            Ok(string(&serde_json::from_str::<V>(&show(r, RELEASE[0])?)?["version"]).parse()?)
        };
        let old = version(base)?;
        let next = version(head)?;
        ensure!(
            next > old && next.pre.is_empty() && next.build.is_empty(),
            "invalid bump"
        );
        for p in RELEASE {
            let before = show(base, p)?;
            let mut expected = before.clone();
            if p == "Cargo.lock" {
                for name in ["host", "logic", "protocol", "tools"] {
                    let prefix = format!("name = \"{name}\"\nversion = ");
                    let pattern = format!("{prefix}\"{old}\"");
                    ensure!(expected.matches(&pattern).count() == 1, "ambiguous package");
                    expected = expected.replace(&pattern, &format!("{prefix}\"{next}\""));
                }
            } else {
                let key = if p == "Cargo.toml" {
                    "[workspace.package]\nversion = "
                } else {
                    "\"version\": "
                };
                expected = before.replace(&format!("{key}\"{old}\""), &format!("{key}\"{next}\""));
            }
            ensure!(
                expected != before && expected == show(head, p)?,
                "not a pure release"
            );
        }
        Ok(())
    }
    fn inspect(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let from = self.git(&["merge-base", base, head])?;
        let from = from.trim();
        let raw = self.git(&["diff", "--raw", "--no-renames", "-z", from, head])?;
        let mut owner = vec![];
        let mut release = None;
        let mut records = raw.split_terminator('\0');
        while let Some(meta) = records.next() {
            let p = records.next().context("missing path")?;
            let f = meta[1..].split_whitespace().collect::<Vec<_>>();
            ensure!(f.len() == 5, "invalid raw diff");
            let (old, new, status) = (f[0], f[1], f[4]);
            if p.to_ascii_lowercase().starts_with("tests/corpus/") && status != "A" {
                owner.push(format!("{p}: fixtures only grow"))
            }
            if !(agent(p)
                || RELEASE.contains(&p)
                    && *release.get_or_insert_with(|| self.release(from, head).is_ok()))
            {
                owner.push(format!("{p} is owner-owned"))
            }
            if !matches!(
                (old, new, status),
                ("000000", "100644", "A")
                    | ("100644", "000000", "D")
                    | ("100644", "100644", "M")
                    | ("100755", "100755", "M")
            ) {
                owner.push(format!("{p}: a mode, symlink, submodule or type change"))
            }
        }
        for e in self
            .git(&["diff", "--numstat", "--no-renames", "-z", from, head])?
            .split('\0')
        {
            if let Some(p) = e.strip_prefix("-\t-\t") {
                owner.push(format!("{p}: a binary change"))
            }
        }
        Ok(owner)
    }
    pub(super) fn gate(&self) -> Result<()> {
        let run = &load(env::var("GITHUB_EVENT_PATH")?)?["workflow_run"];
        if run["path"] != ".github/workflows/verify.yml" || run["event"] != "pull_request" {
            return Ok(());
        }
        let sha = run["head_sha"].as_str().context("missing sha")?;
        let mut page = 1;
        let pr = loop {
            let open = self.get(&format!("pulls?state=open&per_page=100&page={page}"))?;
            let a = list(&open)?;
            if let Some(pr) = a.iter().find(|p| p["head"]["sha"] == sha) {
                break pr.clone();
            }
            if a.len() < 100 {
                return Ok(());
            }
            page += 1;
        };
        let n = pr["number"].as_u64().context("missing number")?;
        let mut fails = vec![];
        let jobs = self.get(&format!("actions/runs/{}/jobs?per_page=100", run["id"]))?;
        let a = list(&jobs["jobs"])?;
        if a.is_empty()
            || jobs["total_count"]
                .as_u64()
                .is_some_and(|x| x != a.len() as u64)
        {
            fails.push("incomplete verify jobs".into())
        }
        for j in a {
            if j["conclusion"] != "success" {
                fails.push(format!("{} concluded {}", j["name"], j["conclusion"]))
            }
        }
        self.git(&[
            "fetch",
            "--quiet",
            "--no-tags",
            &self.remote(),
            "+refs/heads/main:refs/gate/base",
            &format!("+refs/pull/{n}/head:refs/gate/head"),
        ])?;
        if self.git(&["rev-parse", "refs/gate/head"])?.trim() != sha {
            fails.push("PR has moved".into())
        }
        let owner = self.inspect("refs/gate/base", "refs/gate/head")?;
        if !owner.is_empty()
            && pr["user"]["login"] != self.owner
            && !list(&self.get(&format!("pulls/{n}/reviews?per_page=100"))?)?
                .iter()
                .any(|r| {
                    r["state"] == "APPROVED"
                        && r["user"]["login"] == self.owner
                        && r["commit_id"] == sha
                })
        {
            fails.push(format!(
                "Owner must approve {sha} and rerun verify: {}",
                owner.join(", ")
            ))
        }
        let conclusion = if fails.is_empty() {
            "success"
        } else {
            "failure"
        };
        let summary = if fails.is_empty() {
            "All verify jobs passed and ownership requirements are met.".into()
        } else {
            fails.join("\n")
        };
        println!("gate {conclusion} for #{n}: {summary}");
        self.api(
            "POST",
            "check-runs",
            json!({
                "name":"gate",
                "head_sha":sha,
                "status":"completed",
                "conclusion":conclusion,
                "output":{"title":format!("gate: {conclusion}"),
                "summary":summary}
            }),
        )?;
        Ok(())
    }
    fn required(&self) -> Result<bool> {
        let id = env::var("ACT_APP_ID")?.parse::<u64>()?;
        Ok(list(&self.get("rules/branches/main")?)?.iter().any(|r| {
            r["type"] == "required_status_checks"
                && r["parameters"]["required_status_checks"]
                    .as_array()
                    .is_some_and(|a| {
                        a.iter()
                            .any(|c| c["context"] == "gate" && c["integration_id"] == id)
                    })
        }))
    }
    fn propose(&self, dir: &Path, a: &V) -> Result<()> {
        let bot = setting("ACT_BOT", "claude-hud-act[bot]");
        let slug = string(&a["slug"]);
        let branch = format!("bot/{slug}");
        let remote = self.remote();
        let patch = dir.join("patches").join(format!("{slug}.patch"));
        ensure!(
            patch.symlink_metadata()?.is_file()
                && patch.canonicalize()?.starts_with(dir.canonicalize()?),
            "invalid patch"
        );
        self.git(&[
            "fetch",
            "--quiet",
            "--no-tags",
            &remote,
            "+refs/heads/main:refs/act/main",
        ])?;
        self.git(&[
            "checkout",
            "--quiet",
            "--force",
            "-B",
            &branch,
            "refs/act/main",
        ])?;
        self.git(&[
            "apply",
            "--index",
            "--",
            patch.to_str().context("invalid path")?,
        ])?;
        let name = format!("user.name={bot}");
        let email = format!("user.email={bot}@users.noreply.github.com");
        let title = clean(&self.repo, string(&a["title"]));
        let mut args = vec![
            "-c",
            &name,
            "-c",
            &email,
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            &title,
        ];
        let author;
        if let Some(n) = a.get("from_pr") {
            let user = &self.get(&format!("pulls/{n}"))?["user"];
            let login = string(&user["login"]);
            author = format!("{login} <{}+{login}@users.noreply.github.com>", user["id"]);
            args.extend(["--author", &author])
        }
        self.git(&args)?;
        if let Some(f) = self.inspect("refs/act/main", "HEAD")?.first() {
            bail!("refused: {f}")
        }
        self.git(&[
            "push",
            "--quiet",
            "--force",
            &remote,
            &format!("HEAD:refs/heads/{branch}"),
        ])?;
        let open = self.get(&format!("pulls?state=open&head={}:{branch}", self.owner))?;
        let pr = match list(&open)?.first() {
            Some(pr) => pr.clone(),
            None => self.api(
                "POST",
                "pulls",
                json!({
                    "head":branch,
                    "base":"main",
                    "title":title,
                    "body":clean(&self.repo,string(&a["body"]))
                }),
            )?,
        };
        if self.required().unwrap_or(false) {
            self.api("POST","/graphql",json!({
                "variables":{"id":pr["node_id"]},
                "query":"mutation($id: ID!) { enablePullRequestAutoMerge(input: {pullRequestId: $id, mergeMethod: REBASE}) { clientMutationId } }"
            }))?;
        } else {
            println!("auto-merge stays off for #{}", pr["number"])
        }
        Ok(())
    }
    fn action(&self, dir: &Path, a: &V) -> Result<()> {
        let p = format!("issues/{}", a["item"]);
        match string(&a["do"]) {
            "reply" => {
                self.api(
                    "POST",
                    &format!("{p}/comments"),
                    json!({"body":clean(&self.repo,string(&a["body"]))}),
                )?;
            }
            "label" => {
                if a["add"].as_array().is_some_and(|x| !x.is_empty()) {
                    self.api("POST", &format!("{p}/labels"), json!({"labels":a["add"]}))?;
                }
                for l in a["remove"].as_array().into_iter().flatten() {
                    self.api("DELETE", &format!("{p}/labels/{}", string(l)), V::Null)?;
                }
            }
            "close" => {
                self.api(
                    "PATCH",
                    &p,
                    json!({"state":"closed","state_reason":a["reason"]}),
                )?;
            }
            "propose" => self.propose(dir, a)?,
            _ => bail!("unknown action"),
        };
        Ok(())
    }
    pub(super) fn apply(&self, dir: &Path) -> Result<()> {
        let out = load(dir.join("outbox.json"))?;
        ensure!(
            valid(&serde_json::from_str(SCHEMA)?, &out),
            "outbox schema mismatch"
        );
        let mut used = std::collections::HashMap::new();
        for a in list(&out["actions"])? {
            let verb = string(&a["do"]);
            let n = used.entry(verb).or_insert(0);
            *n += 1;
            let cap = if verb == "propose" { 5 } else { 20 };
            let what = format!(
                "{verb} {}",
                a["item"]
                    .as_u64()
                    .map_or_else(|| string(&a["slug"]).to_string(), |x| x.to_string())
            );
            if *n > cap {
                println!("SKIP {what}: cap {cap}");
                continue;
            }
            match self.action(dir, a) {
                Ok(()) => println!("DONE {what}"),
                Err(e) => println!("FAIL {what}: {e}"),
            }
        }
        Ok(())
    }
}

#[test]
fn ownership() {
    for path in [
        "crates/logic/src/render/new.rs",
        "crates/logic/tests/new.rs",
        "tests/corpus/new.json",
        "maintainer/PLAYBOOK.md",
        "README.zh.md",
    ] {
        assert!(agent(path), "{path}")
    }
    for path in [
        "monitors/monitors.json",
        "tests/golden/cases.json",
        "Tests/Golden/expected.txt",
        ".lsp.json",
        "Hooks/hooks.json",
        "crates/logic/src/Wasm.rs",
        "crates/logic/src/lib.rs",
        "crates/logic/src/package.json",
        "crates/logic/src/schema.json",
        "crates/logic/build.rs",
        "crates/host/tests/golden.rs",
        "crates/tools/src/verify.rs",
        "crates/protocol/src/lib.rs",
        "skills/hud/SKILL.md",
        "Cargo.toml",
        ".gitattributes",
        "crates/logic/src/K.rs",
    ] {
        assert!(!agent(path), "{path}")
    }
}
