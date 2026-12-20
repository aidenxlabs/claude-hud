use super::*;
use usage::{duration, tokens};
impl Frame<'_> {
    pub(super) fn header(&self) -> String {
        let mut parts = vec![];
        let custom = clean(s(&self.display["customLine"]));
        let first = self.display["customLinePosition"] == "first";
        if first && !custom.is_empty() {
            parts.push(("", self.tint("custom", &custom)))
        }
        let mut model = if self.display["showModel"] != false {
            self.model()
        } else {
            String::new()
        };
        let mut tail = String::new();
        if self.compact {
            let (v, t) = self.context();
            tail = t;
            model = join(vec![model, v], " ")
        }
        parts.push(("model", model));
        for p in self.project() {
            parts.push(("project", p))
        }
        if self.compact {
            for key in ["sessionName", "version"] {
                parts.push((key, self.detail(key)))
            }
            parts.push(("", self.environment()));
            parts.push(("", self.usage(0)));
            for key in [
                "sessionTokens",
                "compactions",
                "advisor",
                "duration",
                "sessionTime",
                "promptCache",
                "cacheHitRate",
                "cost",
                "speed",
                "extra",
                "agentCount",
                "workflowCount",
                "auth",
            ] {
                parts.push((
                    if matches!(
                        key,
                        "sessionTokens" | "sessionTime" | "promptCache" | "cacheHitRate"
                    ) {
                        ""
                    } else {
                        key
                    },
                    self.detail(key),
                ))
            }
        } else {
            for key in [
                "advisor",
                "sessionName",
                "version",
                "extra",
                "agentCount",
                "workflowCount",
                "duration",
                "cost",
                "speed",
                "auth",
            ] {
                if key != "cost" || !self.order.contains(&key) {
                    parts.push((key, self.detail(key)))
                }
            }
        }
        if !first && !custom.is_empty() {
            parts.push(("", self.tint("custom", custom)))
        }
        parts.retain(|(_, v)| !v.is_empty());
        let order = arr(&self.config["projectLineOrder"]);
        if let Some(i) = parts.iter().position(|(k, _)| !k.is_empty()) {
            parts[i..]
                .sort_by_key(|(k, _)| order.iter().position(|v| v == *k).unwrap_or(usize::MAX))
        }
        parts
            .into_iter()
            .map(|(_, p)| p)
            .collect::<Vec<_>>()
            .join(if self.compact { " | " } else { " │ " })
            + &tail
    }
    pub(super) fn environment(&self) -> String {
        let mut parts = vec![];
        let fields = [
            ("claudeMdCount", "CLAUDE.md"),
            ("rulesCount", self.t("label.rules")),
            ("mcpCount", "MCPs"),
            ("hooksCount", self.t("label.hooks")),
        ];
        let names: Vec<_> = arr(&self.transcript["mcpErrors"])
            .iter()
            .map(|v| text(v, 64))
            .filter(|t| !t.is_empty())
            .collect();
        let mut error = String::new();
        if !self.compact && !names.is_empty() && (self.on("showMcp") || self.on("showConfigCounts"))
        {
            let mut msg = names[..names.len().min(3)].join(", ");
            if names.len() > 3 {
                msg += &format!(" +{}", names.len() - 3)
            }
            error = self.tint("critical", format!("⚠ {msg}"))
        }
        if self.on("showConfigCounts")
            && fields.iter().map(|(k, _)| num(&self.ctx[*k])).sum::<f64>()
                >= num(&self.display["environmentThreshold"])
        {
            for (k, name) in fields {
                let n = num(&self.ctx[k]);
                if n > 0. {
                    let mut msg = self.label(format!("{n} {name}"));
                    if k == "mcpCount" && !error.is_empty() {
                        msg += &format!(" {error}");
                        error.clear()
                    }
                    parts.push(msg)
                }
            }
        }
        if !self.compact && self.on("showOutputStyle") {
            let style = text(&self.stdin["output_style"]["name"], 40);
            if !style.is_empty() {
                parts.push(self.label(format!("style: {style}")))
            }
        }
        parts.push(error);
        join(parts, " | ")
    }
    fn cost(&self) -> String {
        let id = s(&self.stdin["model"]["id"]).to_lowercase();
        let routed = id.contains('@') || id.contains("anthropic.claude-");
        let totals = &self.ctx["costTotals"];
        let mut parts = vec![];
        for (flag, key, v) in [
            (
                "showCost",
                "label.cost",
                &self.stdin["cost"]["total_cost_usd"],
            ),
            ("showDailyCost", "label.today", &totals["todayUsd"]),
            ("showWeeklyCost", "label.week", &totals["weekUsd"]),
        ] {
            if self.on(flag)
                && let Some(n) = v.as_f64().filter(|&n| n >= 0.)
            {
                if key == "label.cost" && routed && (!self.on("showRoutedCost") || n == 0.) {
                    continue;
                }
                parts.push(format!(
                    "{} ${}",
                    self.t(key),
                    fixed(
                        n,
                        if n >= 1. {
                            2
                        } else if n >= 0.1 {
                            3
                        } else {
                            4
                        }
                    )
                ))
            }
        }
        parts.join(" | ")
    }
    fn session_tokens(&self) -> String {
        let mut parts = vec![];
        for (flag, k) in [
            ("showSessionTokens", "sessionTokens"),
            ("showLastTurnTokens", "lastTurnTokens"),
        ] {
            let v = &self.transcript[k];
            let input = num(&v["inputTokens"]);
            let output = num(&v["outputTokens"]);
            let cache = num(&v["cacheCreationTokens"]) + num(&v["cacheReadTokens"]);
            let total = input + output + cache;
            if !self.on(flag) || total <= 0. {
                continue;
            }
            if k == "lastTurnTokens" {
                parts.push(self.label(format!("{} {}", self.t("label.lastTurn"), tokens(total))));
                continue;
            }
            let name = if self.compact {
                format!("{}:", self.t("format.tok"))
            } else {
                self.t("label.tokens").into()
            };
            let mut info = format!(
                "{}: {}, {}: {}",
                self.t("format.in"),
                tokens(input),
                self.t("format.out"),
                tokens(output)
            );
            if cache > 0. {
                info += &format!(", {}: {}", self.t("format.cache"), tokens(cache))
            }
            parts.push(self.label(format!("{name} {} ({info})", tokens(total))))
        }
        parts.join(&format!(" {} ", self.label("│")))
    }
    fn session_time(&self) -> String {
        let mut parts = vec![];
        if self.on("showSessionStartDate")
            && let Some(start) = self.transcript["sessionStart"].as_i64()
        {
            parts.push(format!(
                "{} {}",
                self.label(format!("{}:", self.t("label.sessionStarted"))),
                self.local(start).format("%Y-%m-%d %H:%M")
            ))
        }
        if self.on("showLastResponseAt")
            && let Some(last) = self.transcript["lastAssistantResponseAt"].as_i64()
        {
            let ms = self.now.saturating_sub(last);
            let when = if ms < 0 {
                self.t("format.justNow").into()
            } else {
                self.t("format.relativeTime").replace(
                    "{value}",
                    &if ms < 60000 {
                        format!("{}s", ms / 1000)
                    } else {
                        duration(ms / 60000)
                    },
                )
            };
            parts.push(format!(
                "{} {when}",
                self.label(format!("{}:", self.t("label.lastReply")))
            ))
        }
        parts.join(&format!(" {} ", self.label("│")))
    }
    fn cache(&self) -> String {
        let c = &self.stdin["prompt_cache"];
        if !self.on("showPromptCache") || c["caching_observed"] != true {
            return String::new();
        }
        let at = (num(&c["expires_at"]) * 1000.) as i64;
        let ms = at.saturating_sub(self.now);
        let value = if c["warm"] != true || ms <= 0 {
            self.label(format!("⏱ {}", self.t("status.expired")))
        } else {
            let time = if self.display["promptCacheFormat"] != "relative" {
                self.clock(at, "format.untilTime")
            } else if ms <= 59000 {
                format!("{}s", (ms + 999) / 1000)
            } else {
                duration(ms.saturating_add(59999) / 60000)
            };
            let warn = if c["ttl"] == "1h" { 720000 } else { 60000 };
            self.tint(
                if ms <= warn { "warning" } else { "context" },
                format!("⏱ {time}"),
            )
        };
        format!("{} {value}", self.label(self.t("label.promptCache")))
    }
    fn auth(&self) -> String {
        let a = &self.ctx["authInfo"];
        let mut parts = vec![];
        if self.on("showAuth") {
            parts.push(clean(s(&a["method"])))
        }
        if self.on("showAuthUser") {
            let user = clean(s(
                if self.on("authUserFullEmail") && !s(&a["email"]).is_empty() {
                    &a["email"]
                } else {
                    &a["user"]
                },
            ));
            let n = self.threshold("authUserLength", 8.) as usize;
            parts.push(if n > 0 && user.encode_utf16().count() > n {
                cut(&user, n, "") + "…"
            } else {
                user
            })
        }
        join(parts, " · ")
    }
    pub(super) fn detail(&self, k: &str) -> String {
        let val = match k {
            "sessionName" if self.on("showSessionName") => text(&self.stdin["session_name"], 80),
            "version" if self.on("showClaudeCodeVersion") => {
                let v = text(&self.stdin["version"], 32);
                if v.is_empty() { v } else { format!("CC v{v}") }
            }
            "duration" if self.on("showDuration") => {
                let Some(ms) = self.stdin["cost"]["total_duration_ms"]
                    .as_f64()
                    .filter(|&v| v >= 0.)
                else {
                    return String::new();
                };
                let m = ms as u64 / 60000;
                match m {
                    0 => "⏱ <1m".into(),
                    1..60 => format!("⏱ {m}m"),
                    _ => format!("⏱ {}h {}m", m / 60, m % 60),
                }
            }
            "extra" => clean(s(&self.ctx["extraLabel"])),
            "speed" if self.on("showSpeed") && self.ctx["outputSpeed"].is_number() => format!(
                "{}: {} {}",
                self.t("format.out"),
                fixed(num(&self.ctx["outputSpeed"]), 1),
                self.t("format.tokPerSec")
            ),
            "agentCount" | "workflowCount" => {
                let (flag, kind, key) = if k == "agentCount" {
                    ("showAgentCount", "agent", "label.agents")
                } else {
                    ("showWorkflowCount", "workflow", "label.workflows")
                };
                if !self.on(flag) {
                    return String::new();
                }
                let n = arr(&self.transcript["openTasks"])
                    .iter()
                    .filter(|v| {
                        v["kind"] == kind
                            && self.now.saturating_sub(num(&v["startTime"]) as i64) <= 43200000
                    })
                    .count();
                format!("{}: {n}", self.t(key))
            }
            "compactions"
                if self.on("showCompactions") && num(&self.transcript["compactionCount"]) > 0. =>
            {
                format!(
                    "{}: {}",
                    self.t("label.compactions"),
                    num(&self.transcript["compactionCount"])
                )
            }
            "auth" => self.auth(),
            "cost" => self.cost(),
            "sessionTokens" => return self.session_tokens(),
            "sessionTime" => return self.session_time(),
            "promptCache" => return self.cache(),
            "cacheHitRate"
                if self.on("showCacheHitRate")
                    && self.stdin["prompt_cache"]["hit_ratio"].is_number() =>
            {
                return format!(
                    "{} {}%",
                    self.label(self.t("label.cacheHitRate")),
                    fixed(
                        (num(&self.stdin["prompt_cache"]["hit_ratio"]) * 100.).clamp(0., 100.),
                        1
                    )
                );
            }
            "advisor" if self.on("showAdvisor") => return self.advisor(),
            _ => String::new(),
        };
        self.label(val)
    }
}
