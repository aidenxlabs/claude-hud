use super::*;
use std::collections::{HashMap, HashSet};
fn short_model(v: &V) -> String {
    static CURRENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^claude-(opus|sonnet|haiku)-(\d+)(?:-(\d+))?(?:-\d{8})?$").unwrap()
    });
    static LEGACY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^claude-(\d+)(?:-(\d+))?-(opus|sonnet|haiku)(?:-\d{8})?$").unwrap()
    });
    let name = clean(s(v));
    let name = name.trim();
    let id = if name.ends_with(']') {
        name.rsplit_once('[').map_or(name, |p| p.0)
    } else {
        name
    };
    for (re, family, major, minor) in [(&CURRENT, 1, 2, 3), (&LEGACY, 3, 1, 2)] {
        if let Some(c) = re.captures(id) {
            return format!(
                "{}-{}{}",
                c[family].to_lowercase(),
                &c[major],
                c.get(minor)
                    .map_or_else(String::new, |m| format!(".{}", m.as_str()))
            );
        }
    }
    if id.eq_ignore_ascii_case("claude-") {
        String::new()
    } else {
        name.into()
    }
}
fn target(v: &V) -> String {
    let raw = clean(s(&v["target"]));
    if v["name"] == "Bash" {
        return cut(&raw, 20, "...");
    }
    let raw = raw.replace('\\', "/");
    if raw.encode_utf16().count() <= 20 {
        return raw;
    }
    let file = raw
        .rsplit('/')
        .next()
        .filter(|p| !p.is_empty())
        .unwrap_or(&raw);
    if file.encode_utf16().count() >= 20 {
        cut(file, 20, "...")
    } else {
        format!(".../{file}")
    }
}
fn icon(running: bool) -> String {
    if running {
        paint("33", "◐")
    } else {
        paint("32", "✓")
    }
}
impl Frame<'_> {
    pub(super) fn activity(&self, k: &str) -> String {
        match k {
            "tools" if self.display["showTools"] != false => self.tools(),
            "skills" if self.on("showSkills") => self.names(
                "Skills",
                "skills",
                self.threshold("skillsMaxVisible", 4.) as usize,
            ),
            "mcp" if self.on("showMcp") => self.names("MCPs", "mcpServers", 4),
            "agents" if self.display["showAgents"] != false => self.agents(),
            "todos" if self.display["showTodos"] != false => self.todos(),
            _ => String::new(),
        }
    }
    fn tools(&self) -> String {
        let n = num(&self.display["toolNameMaxLength"]) as usize;
        let short = |name: &str| {
            let name = clean(name);
            if n == 0 {
                return name;
            }
            let name = if let Some((_, tail)) = name
                .strip_prefix("mcp__")
                .and_then(|t| t.rsplit_once("__"))
                .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            {
                tail
            } else {
                &name
            };
            cut(name, n, "…")
        };
        let mut running = vec![];
        let mut counts = Vec::<(&str, usize)>::new();
        let mut index = HashMap::new();
        for v in arr(&self.transcript["tools"]) {
            let name = s(&v["name"]);
            if name == "Skill" && self.on("showSkills") {
                continue;
            }
            if v["status"] == "running" {
                running.push(v)
            } else {
                let i = *index.entry(name).or_insert_with(|| {
                    counts.push((name, 0));
                    counts.len() - 1
                });
                counts[i].1 += 1;
            }
        }
        let mut parts = vec![];
        for v in &running[running.len().saturating_sub(2)..] {
            let t = target(v);
            let suffix = if t.is_empty() {
                t
            } else {
                self.label(format!(": {t}"))
            };
            parts.push(format!(
                "{} {}{suffix}",
                icon(true),
                paint("36", short(s(&v["name"])))
            ))
        }
        counts.sort_by_key(|p| std::cmp::Reverse(p.1));
        let max = self.threshold("toolsMaxVisible", 4.) as usize;
        for (i, (name, count)) in counts.iter().enumerate() {
            if i == max && max != 0 {
                parts.push(self.label(format!("+{} more", counts.len() - max)));
                break;
            }
            parts.push(format!(
                "{} {} {}",
                icon(false),
                short(name),
                self.label(format!("×{count}"))
            ))
        }
        parts.join(" | ")
    }
    fn names(&self, title: &str, k: &str, max: usize) -> String {
        let mut parts = vec![];
        let mut n = 0;
        for v in arr(&self.transcript[k]) {
            let t = cut(clean(s(v)).trim(), 64, "…");
            if !t.is_empty() {
                n += 1;
                if max == 0 || n <= max {
                    parts.push(paint("36", t))
                }
            }
        }
        if n == 0 {
            return String::new();
        }
        if n > parts.len() {
            parts.push(self.label(format!("+{} more", n - parts.len())))
        }
        format!(
            "{} {title} {}: {}",
            icon(false),
            self.label(format!("({n})")),
            parts.join(", ")
        )
    }
    fn agents(&self) -> String {
        let mut seen = HashSet::new();
        let mut parts = vec![];
        for running in [true, false] {
            let mut list = vec![];
            for a in arr(&self.transcript["agents"]) {
                if running {
                    if a["status"] != "running" {
                        continue;
                    }
                } else if a["status"] != "completed"
                    || !a["endTime"]
                        .as_i64()
                        .is_some_and(|end| (0..=60000).contains(&self.now.saturating_sub(end)))
                {
                    continue;
                }
                if seen.insert(s(&a["id"])) {
                    list.push(a)
                }
            }
            let slots = if running { 3 } else { 2.min(3 - parts.len()) };
            for a in &list[list.len().saturating_sub(slots)..] {
                let ms = a["endTime"]
                    .as_i64()
                    .unwrap_or(self.now)
                    .saturating_sub(num(&a["startTime"]) as i64)
                    .max(0);
                let time = match ms {
                    0..1000 => "<1s".into(),
                    1000..60000 => format!("{}s", (ms + 500) / 1000),
                    60000..3600000 => format!("{}m {}s", ms / 60000, ms / 1000 % 60),
                    _ => format!("{}h {}m", ms / 3600000, ms / 60000 % 60),
                };
                let kind = cut(clean(s(&a["type"])).trim(), 24, "...");
                let desc = cut(clean(s(&a["description"])).trim(), 40, "...");
                let mut entry = format!(
                    "{} {}",
                    icon(running),
                    paint("35", if kind.is_empty() { "agent" } else { &kind })
                );
                let mut badge = short_model(&a["model"]);
                if self.on("showAgentEffort") {
                    badge = join(vec![badge, self.effort(&a["effort"], false)], " ")
                }
                if !badge.is_empty() {
                    entry += &format!(" {}", self.label(format!("[{badge}]")))
                }
                if !desc.is_empty() {
                    entry += &self.label(format!(": {desc}"))
                }
                entry += &format!(" {}", self.label(format!("({time})")));
                parts.push(entry)
            }
        }
        parts.join("\n")
    }
    fn todos(&self) -> String {
        let todos = arr(&self.transcript["todos"]);
        let done = todos.iter().filter(|v| v["status"] == "completed").count();
        let progress = self.label(format!("({done}/{})", todos.len()));
        if let Some(v) = todos.iter().find(|v| v["status"] == "in_progress") {
            format!(
                "{} {} {progress}",
                paint("33", "▸"),
                cut(&clean(s(&v["content"])), 50, "...")
            )
        } else if done > 0 && done == todos.len() {
            format!(
                "{} {} {progress}",
                icon(false),
                self.t("status.allTodosComplete")
            )
        } else {
            String::new()
        }
    }
}
