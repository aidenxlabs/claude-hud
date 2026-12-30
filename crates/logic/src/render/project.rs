use super::*;
use url::Url;
fn segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|p| !p.is_empty()).collect()
}
fn diff(v: &V) -> String {
    let mut p = vec![];
    for (k, code, sign) in [("added", "32", "+"), ("deleted", "31", "-")] {
        let n = num(&v[k]);
        if n > 0. {
            p.push(paint(code, format!("{sign}{n}")))
        }
    }
    p.join(" ")
}
impl Frame<'_> {
    pub(super) fn effort(&self, v: &V, ultra: bool) -> String {
        let mut level = text(v, 32).to_lowercase();
        let symbol = match level.as_str() {
            "low" => "○",
            "medium" => "◔",
            "high" => "◑",
            "xhigh" => "◕",
            "max" => "●",
            _ => "",
        };
        if ultra && !level.is_empty() {
            level = format!("ultracode({level})")
        }
        match s(&self.display["effortFormat"]) {
            "symbol" if !ultra && !symbol.is_empty() => symbol.into(),
            "text" => level,
            _ => join(vec![symbol.into(), level], " "),
        }
    }
    fn provider(&self) -> &str {
        let env = &self.ctx["env"];
        if env["CLAUDE_CODE_USE_BEDROCK"] == "1" {
            return "Bedrock";
        }
        if env["CLAUDE_CODE_USE_VERTEX"] == "1" {
            return "Vertex";
        }
        if let Some(base) = ["ANTHROPIC_BASE_URL", "ANTHROPIC_API_BASE_URL"]
            .iter()
            .map(|k| s(&env[*k]).trim())
            .find(|v| !v.is_empty())
            && let Ok(url) = Url::parse(base)
            && matches!(
                url.origin().ascii_serialization().as_str(),
                "https://api.minimax.io" | "https://api.minimaxi.com"
            )
            && url.path().trim_end_matches('/') == "/anthropic"
        {
            return "MiniMax";
        }
        if matches!(
            s(&self.stdin["model"]["id"]).to_lowercase().as_str(),
            "opusplan" | "sonnetplan" | "haikuplan"
        ) {
            "Enterprise"
        } else {
            ""
        }
    }
    pub(super) fn model(&self) -> String {
        static SUFFIX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)\s*\([^)]*\bcontext\b[^)]*\)").unwrap());
        static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Claude\s+").unwrap());
        let m = &self.stdin["model"];
        let served = text(&self.transcript["lastAssistantModel"], 80);
        let lower = served.to_lowercase();
        let mut name = if !served.is_empty()
            && (self.display["modelSource"] == "transcript"
                || self.display["modelSource"] == "auto"
                    && !lower.starts_with("claude-")
                    && !lower.starts_with("anthropic."))
        {
            served
        } else {
            [s(&m["display_name"]), s(&m["id"]), "Unknown"]
                .into_iter()
                .map(str::trim)
                .find(|v| !v.is_empty())
                .unwrap()
                .into()
        };
        if !s(&self.display["modelOverride"]).is_empty() {
            name = s(&self.display["modelOverride"]).into()
        } else if !matches!(s(&self.display["modelFormat"]), "" | "full") {
            name = SUFFIX.replace(&name, "").trim().into();
            if self.display["modelFormat"] == "short" {
                name = PREFIX.replace(&name, "").into_owned()
            }
        }
        let mut core = clean(&name);
        if self.on("showEffortLevel") {
            let effort = self.effort(
                &self.stdin["effort"]["level"],
                self.transcript["ultracodeActive"] == true,
            );
            if !effort.is_empty() {
                core += &format!(" {effort}")
            }
        }
        let provider = self.provider();
        let badge = if self.on("showProvider") {
            let custom = s(&self.display["providerName"]).trim();
            join(
                vec![
                    clean(if custom.is_empty() { provider } else { custom }),
                    core,
                ],
                " | ",
            )
        } else {
            join(vec![core, provider.into()], " | ")
        };
        self.tint("model", format!("[{badge}]"))
    }
    pub(super) fn advisor(&self) -> String {
        static ID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)^(?:claude-)?(opus|sonnet|haiku)-(\d+)-(\d+)").unwrap()
        });
        let mut name = text(&self.display["advisorOverride"], 64);
        if name.is_empty() {
            name = text(&self.transcript["advisorModel"], 64);
            let lower = name.to_lowercase();
            if let Some(m) = ID.captures(&lower) {
                name = format!("{} {}.{}", &m[1], &m[2], &m[3]);
                name[..1].make_ascii_uppercase()
            } else if matches!(lower.as_str(), "opus" | "sonnet" | "haiku") {
                name = lower;
                name[..1].make_ascii_uppercase()
            } else if lower.starts_with("claude-") {
                name = name[7..].to_string()
            }
        }
        if name.is_empty() {
            return name;
        }
        format!(
            "{} {name}",
            self.label(format!("{}:", self.t("label.advisor")))
        )
    }
    fn link(&self, url: Option<Url>, label: String) -> String {
        let Some(url) = url.filter(|u| matches!(u.scheme(), "file" | "https")) else {
            return label;
        };
        let mut href = url.to_string();
        if self.ctx["platform"] == "win32" && url.scheme() == "file" {
            static RAW: LazyLock<Regex> =
                LazyLock::new(|| Regex::new("(?i)(%[89a-f][a-f0-9])+").unwrap());
            href = RAW
                .replace_all(&href, |c: &regex::Captures| {
                    let bytes = c[0]
                        .as_bytes()
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|b| {
                            u8::from_str_radix(std::str::from_utf8(&b[1..]).unwrap(), 16).unwrap()
                        })
                        .collect();
                    String::from_utf8(bytes)
                        .map(|v| clean(&v))
                        .unwrap_or_else(|_| c[0].into())
                })
                .into_owned();
        }
        format!("\x1b]8;;{href}\x1b\\{label}{}", ansi::CLOSE)
    }
    fn file(&self, path: &str, label: String) -> String {
        // Resolve absolute paths lexically, independent of the wasm target.
        // A relative path has no trustworthy base in the render context.
        let windows = self.ctx["platform"] == "win32";
        let normalized = if windows {
            path.replace('\\', "/")
        } else {
            path.into()
        };
        let drive = windows && normalized.as_bytes().get(1..3) == Some(b":/");
        let unc = windows && normalized.starts_with("//");
        if !drive && !normalized.starts_with('/') {
            return label;
        }
        let mut url = Url::parse("file:///").unwrap();
        let mut parts = vec![];
        for part in normalized.split('/') {
            match part {
                "" | "." => (),
                ".." => {
                    if parts.len() > usize::from(unc || drive) {
                        parts.pop();
                    }
                }
                _ => parts.push(part),
            }
        }
        if unc && !parts.is_empty() && url.set_host(Some(parts.remove(0))).is_err() {
            return label;
        }
        let mut encoded = String::from("/");
        for ch in parts.join("/").chars() {
            match ch {
                '%' | '[' | ']' | '\\' | '|' | '^' | '\t' | '\r' | '\n' => {
                    encoded.push_str(&format!("%{:02X}", ch as u32))
                }
                _ => encoded.push(ch),
            }
        }
        if drive && parts.len() == 1 {
            encoded.push('/')
        }
        url.set_path(&encoded);
        self.link(Some(url), label)
    }
    pub(super) fn dirs(&self, inline: bool) -> String {
        if self.display["showAddedDirs"] == false
            || inline == (self.display["addedDirsLayout"] == "line")
        {
            return String::new();
        }
        let mut list = vec![];
        let mut n = 0;
        for v in arr(&self.stdin["workspace"]["added_dirs"]) {
            let dir = s(v);
            let name = cut(
                &clean(segments(dir).last().copied().unwrap_or(dir)),
                24,
                "…",
            );
            if name.is_empty() {
                continue;
            }
            n += 1;
            if n <= 5 {
                list.push(self.file(dir, dim(if inline { format!("+{name}") } else { name })))
            }
        }
        if n > 5 {
            list.push(dim(format!("+{} more", n - 5)))
        }
        if inline || list.is_empty() {
            list.join(" ")
        } else {
            format!("{} {}", self.label("Added dirs:"), list.join(&dim(", ")))
        }
    }
    pub(super) fn project(&self) -> Vec<String> {
        let cwd = clean(s(&self.stdin["cwd"]));
        let mut project = String::new();
        if self.display["showProject"] != false && !cwd.is_empty() {
            let seg = segments(&cwd);
            let levels = &self.config["pathLevels"];
            let n = levels.as_u64().unwrap_or(1) as usize;
            let mut path = if levels == "full" {
                let normalized = cwd.replace('\\', "/");
                let p = seg.join("/");
                if normalized.starts_with("//") {
                    format!("//{p}")
                } else if normalized.starts_with('/') {
                    format!("/{p}")
                } else if normalized.as_bytes().get(1..3) == Some(b":/") && seg.len() == 1 {
                    format!("{p}/")
                } else {
                    p
                }
            } else if seg.is_empty() {
                "/".into()
            } else {
                seg[seg.len().saturating_sub(n)..].join("/")
            };
            if levels != "full" && self.on("showLaunchDir") {
                let raw = clean(s(&self.stdin["workspace"]["project_dir"]));
                let launch = segments(&raw);
                if let Some(last) = launch.last()
                    && (!seg.starts_with(&launch) || seg.len() - launch.len() >= n)
                {
                    path = format!("{last} › {path}")
                }
            }
            project = self.tint("project", path);
            if !self.compact {
                project = self.file(s(&self.stdin["cwd"]), project)
            }
        }
        if !self.compact {
            project = join(vec![project, self.dirs(true)], " ")
        }
        let vcs = self.vcs();
        if self.config["gitStatus"]["branchOverflow"] == "wrap" {
            vec![project, vcs]
        } else {
            vec![join(vec![project, vcs], " ")]
        }
    }
    fn vcs(&self) -> String {
        let v = &self.ctx["gitStatus"];
        let jj = v["vcs"] == "jj";
        let c = &self.config[if jj { "jjStatus" } else { "gitStatus" }];
        if v.is_null() || !c["enabled"].as_bool().unwrap_or(!jj) {
            return String::new();
        }
        let mut name = clean(s(&v["branch"]));
        if c["showDirty"] != false && v["isDirty"] == true {
            name.push('*')
        }
        let branch = if !jj && arr(&c["protectedBranches"]).contains(&v["branch"]) {
            self.tint("critical", format!("🚨{name}🚨"))
        } else {
            self.tint("gitBranch", name)
        };
        let mut parts = vec![if jj {
            branch
        } else {
            self.link(Url::parse(&clean(s(&v["branchUrl"]))).ok(), branch)
        }];
        if !jj && c["showAheadBehind"] == true {
            let n = num(&v["ahead"]);
            let threshold = |k: &str| num(&c[k]) > 0. && n >= num(&c[k]);
            if n > 0. {
                parts.push(self.tint(
                    if threshold("pushCriticalThreshold") {
                        "critical"
                    } else if threshold("pushWarningThreshold") {
                        "warning"
                    } else {
                        "gitBranch"
                    },
                    format!("↑{n}"),
                ))
            }
            let behind = num(&v["behind"]);
            if behind > 0. {
                parts.push(self.tint("gitBranch", format!("↓{behind}")))
            }
        }
        if !jj && c["showFileStats"] == true {
            if self.compact {
                let mut counts = vec![];
                for (k, sign) in [
                    ("modified", "!"),
                    ("added", "+"),
                    ("deleted", "✘"),
                    ("untracked", "?"),
                ] {
                    let n = num(&v["fileStats"][k]);
                    if n > 0. {
                        counts.push(format!("{sign}{n}"))
                    }
                }
                if !counts.is_empty() {
                    parts.push(self.tint("gitBranch", counts.join(" ")))
                }
            } else {
                let d = diff(&v["lineDiff"]);
                if !d.is_empty() {
                    parts.push(format!("[{d}]"))
                }
            }
        }
        if jj && c["showConflicts"] != false && v["conflict"] == true {
            parts.push(self.tint("critical", "!conflict"))
        }
        let mut out = format!(
            "{}{}{}",
            self.tint("git", if jj { "jj:(" } else { "git:(" }),
            parts.join(" "),
            self.tint("git", ")")
        );
        let tree = clean(s(&self.stdin["workspace"]["git_worktree"]));
        if !jj && c["showWorktree"] == true && !tree.trim().is_empty() {
            out += &format!(" {}", self.tint("git", format!("⎇ {}", tree.trim())))
        }
        out
    }
    pub(super) fn worktrees(&self) -> String {
        let entries = arr(&self.ctx["worktrees"]);
        if entries.is_empty() || self.ctx["gitStatus"]["vcs"] == "jj" {
            return String::new();
        }
        let mut shown: Vec<_> = entries.iter().take(5).collect();
        if let Some(current) = entries.iter().skip(5).find(|e| e["current"] == true) {
            shown[4] = current
        }
        let mut parts: Vec<_> = shown
            .into_iter()
            .map(|e| {
                let (name, mut branch) = (s(&e["name"]), s(&e["branch"]).to_owned());
                if !branch.is_empty() {
                    branch = format!("({branch})")
                }
                if e["current"] != true {
                    return dim(join(vec![name.into(), branch], " "));
                }
                if !branch.is_empty() {
                    branch = self.tint("gitBranch", branch)
                }
                join(vec![self.tint("git", format!("⎇ {name}")), branch], " ")
            })
            .collect();
        if entries.len() > 5 {
            parts.push(dim(format!("+{} more", entries.len() - 5)))
        }
        format!(
            "{} {}",
            self.label(format!("{}:", self.t("label.worktrees"))),
            parts.join(" │ ")
        )
    }
    pub(super) fn files(&self) -> String {
        if self.config["gitStatus"]["showFileStats"] != true
            || self.width_limit.is_some_and(|n| n < 60)
        {
            return String::new();
        }
        let stats = &self.ctx["gitStatus"]["fileStats"];
        let files = arr(&stats["trackedFiles"]);
        let mut entries = vec![];
        let cwd = s(&self.stdin["cwd"]).trim_end_matches('/');
        for file in files.iter().take(6) {
            let (code, sign) = match s(&file["type"]) {
                "added" => ("32", "+"),
                "deleted" => ("31", "-"),
                _ => ("33", "~"),
            };
            let mut label = paint(code, clean(s(&file["basename"])));
            let path = s(&file["fullPath"]).to_owned();
            if !cwd.is_empty() && !segments(&path).contains(&"..") {
                let resolved = if path.starts_with('/') {
                    path
                } else {
                    format!("{cwd}/{path}")
                };
                if resolved.starts_with(&format!("{cwd}/")) {
                    label = self.file(&resolved, label)
                }
            }
            let mut entry = paint(code, sign) + &label;
            let d = diff(&file["lineDiff"]);
            if !d.is_empty() {
                entry += &dim(format!("({d})"))
            }
            entries.push(entry);
        }
        if files.len() > 6 {
            entries.push(dim(format!("+{} more", files.len() - 6)))
        }
        let n = num(&stats["untracked"]);
        if n > 0. {
            entries.push(dim(format!("?{n}")))
        }
        entries.join("  ")
    }
}
