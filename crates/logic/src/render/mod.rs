mod activity;
mod ansi;
mod detail;
mod locale;
mod project;
mod usage;
use ansi::{RESET, cut, measure, wrap};
pub use ansi::{clean, strip_ansi, truncate, width};
use regex::Regex;
use serde_json::Value as V;
use std::sync::LazyLock;

fn s(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
fn num(v: &V) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn arr(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &V, n: usize) -> String {
    cut(clean(s(v)).trim(), n, "")
}
fn lang(l: &str) -> usize {
    match l {
        "zh" | "zh-Hans" => 1,
        "zh-TW" | "zh-Hant" => 2,
        "pt-BR" => 3,
        _ => 0,
    }
}
pub fn init(l: &str, mac: bool) -> Vec<String> {
    ["init.initializing", "init.macosNote"]
        .iter()
        .take(if mac { 2 } else { 1 })
        .map(|k| locale::message(k, lang(l)).into())
        .collect()
}
fn paint(code: &str, t: impl std::fmt::Display) -> String {
    format!("\x1b[{code}m{t}{RESET}")
}
fn dim(t: impl std::fmt::Display) -> String {
    paint("2", t)
}
fn join(parts: Vec<String>, sep: &str) -> String {
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}
fn fixed(v: f64, n: usize) -> String {
    // Decimal ties in JS toFixed round away from zero.
    let x = v * 2f64.powi(n as i32);
    if x.fract() == 0.5 && v >= 0. {
        format!("{:.*}", n, v.next_up())
    } else {
        format!("{v:.n$}")
    }
}
struct Frame<'a> {
    ctx: &'a V,
    config: &'a V,
    display: &'a V,
    stdin: &'a V,
    transcript: &'a V,
    now: i64,
    lang: usize,
    cjk: bool,
    compact: bool,
    bar_width: usize,
    width_limit: Option<usize>,
    order: Vec<&'a str>,
}
const ACTIVITY: [&str; 5] = ["tools", "skills", "mcp", "agents", "todos"];
pub fn render(ctx: &V, columns: Option<usize>, now: i64) -> Vec<String> {
    let c = &ctx["config"];
    let lang = lang(s(&c["language"]));
    let max = c["maxWidth"].as_u64().map(|n| n.min(1000) as usize);
    let w = if c["forceMaxWidth"] == true && max.is_some() {
        max
    } else {
        columns.or(max)
    }
    .map(|n| n.clamp(1, 1000));
    let order = if c["elementOrder"].is_array() {
        arr(&c["elementOrder"]).iter().map(s).collect()
    } else {
        vec![
            "project",
            "addedDirs",
            "context",
            "usage",
            "promptCache",
            "cacheHitRate",
            "memory",
            "environment",
            "tools",
            "skills",
            "mcp",
            "agents",
            "todos",
            "sessionTime",
        ]
    };
    let f = Frame {
        ctx,
        config: c,
        display: &c["display"],
        stdin: &ctx["stdin"],
        transcript: &ctx["transcript"],
        now,
        lang,
        cjk: matches!(lang, 1 | 2),
        compact: c["lineLayout"] == "compact",
        bar_width: match columns {
            Some(0..60) => 4,
            Some(60..100) => 6,
            _ => 10,
        },
        width_limit: w,
        order,
    };
    let mut rows = f.rows();
    if c["showSeparators"] == true
        && let Some(idx) = rows.iter().position(|r| r.1).filter(|&i| i > 0)
    {
        let size = rows[..idx]
            .iter()
            .map(|r| f.width(&r.0))
            .max()
            .unwrap_or(0)
            .max(20)
            .min(w.unwrap_or(1000));
        rows.insert(
            idx,
            (
                dim("─".repeat((size / if f.cjk { 2 } else { 1 }).max(1))),
                false,
            ),
        );
    }
    let mut out = vec![];
    for (row, _) in rows {
        for line in row.split('\n') {
            if let Some(n) = w {
                for part in wrap(line, n, f.cjk) {
                    out.push(format!("{RESET}{part}"))
                }
            } else {
                out.push(format!("{RESET}{line}"))
            }
        }
    }
    out
}
impl Frame<'_> {
    fn width(&self, v: &str) -> usize {
        measure(v, self.cjk)
    }
    fn t(&self, k: &'static str) -> &'static str {
        locale::message(k, self.lang)
    }
    fn on(&self, k: &str) -> bool {
        self.display[k] == true
    }
    fn threshold(&self, k: &str, n: f64) -> f64 {
        self.display[k].as_f64().unwrap_or(n)
    }
    fn color(&self, k: &str) -> String {
        let v = &self.config["colors"][k];
        if let Some(n) = v.as_u64().filter(|&n| n < 256) {
            return format!("38;5;{n}");
        }
        if let Some(hex) = s(v).strip_prefix('#').filter(|h| h.len() == 6)
            && let Ok(n) = u32::from_str_radix(hex, 16)
        {
            return format!("38;2;{};{};{}", n >> 16, (n >> 8) & 255, n & 255);
        }
        match s(v) {
            "dim" => "2",
            "red" => "31",
            "green" => "32",
            "yellow" => "33",
            "magenta" => "35",
            "cyan" => "36",
            "brightBlue" => "94",
            "brightMagenta" => "95",
            _ => match k {
                "model" | "gitBranch" => "36",
                "project" | "warning" | "usageCaution" => "33",
                "critical" => "31",
                "context" => "32",
                "usage" => "94",
                "usageWarning" => "95",
                "custom" => "38;5;208",
                "git" => "35",
                _ => "2",
            },
        }
        .into()
    }
    fn tint(&self, k: &str, t: impl std::fmt::Display) -> String {
        paint(&self.color(k), t)
    }
    fn label(&self, t: impl AsRef<str>) -> String {
        if t.as_ref().is_empty() {
            String::new()
        } else {
            self.tint("label", t.as_ref())
        }
    }
    fn bar_label(&self, k: &'static str, align: usize) -> String {
        let t = self.t(k);
        let n = [
            "label.context",
            "label.usage",
            "label.weekly",
            "label.approxRam",
        ]
        .iter()
        .take(align)
        .map(|key| self.width(self.t(key)))
        .max()
        .unwrap_or(0);
        self.label(format!(
            "{t}{}",
            " ".repeat(n.saturating_sub(self.width(t)))
        ))
    }
    fn bar(&self, p: f64, key: &str) -> String {
        let filled = ((p.clamp(0., 100.) / 100.) * self.bar_width as f64).round() as usize;
        let c = &self.config["colors"];
        self.tint(
            key,
            format!(
                "{}\x1b[2m{}",
                clean(c["barFilled"].as_str().unwrap_or("█")).repeat(filled),
                clean(c["barEmpty"].as_str().unwrap_or("░")).repeat(self.bar_width - filled)
            ),
        )
    }
    fn element(&self, k: &str, align: usize) -> String {
        match k {
            "project" => self.header(),
            "usage" => self.usage(align),
            "context" => {
                let (val, tail) = self.context();
                format!("{} {val}{tail}", self.bar_label("label.context", align))
            }
            "memory" => self.memory(align),
            "addedDirs" => self.dirs(false),
            "environment" => self.environment(),
            _ if ACTIVITY.contains(&k) => self.activity(k),
            _ => self.detail(k),
        }
    }
    fn rows(&self) -> Vec<(String, bool)> {
        let mut rows = vec![];
        if self.compact {
            rows.push((self.header(), false));
            for k in ACTIVITY {
                let v = self.activity(k);
                if !v.is_empty() {
                    rows.push((v, true))
                }
            }
            return rows;
        }
        let mem = self.order.contains(&"memory")
            && self.on("showMemoryUsage")
            && !self.ctx["memoryUsage"].is_null();
        let separate = if mem
            && (self.order.contains(&"context")
                || self.order.contains(&"usage") && !self.usage(0).is_empty())
        {
            4
        } else {
            0
        };
        let defaults = serde_json::json!([["context", "usage"]]);
        let groups = self.display["mergeGroups"]
            .as_array()
            .map_or(arr(&defaults), Vec::as_slice);
        let mut seen = std::collections::HashSet::new();
        for (idx, &k) in self.order.iter().enumerate() {
            if seen.contains(k) {
                continue;
            }
            let group = groups.iter().find(|g| arr(g).iter().any(|v| v == k));
            let mut seq = vec![k];
            seen.insert(k);
            if let Some(g) = group {
                for &next in &self.order[idx + 1..] {
                    if !arr(g).iter().any(|v| v == next) || !seen.insert(next) {
                        break;
                    }
                    seq.push(next)
                }
            }
            let align = if seq.len() > 1 && seq.contains(&"memory") {
                0
            } else {
                separate
            };
            let entries: Vec<_> = seq
                .iter()
                .map(|&key| (key, self.element(key, align)))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            let combine = |range: std::ops::Range<usize>| {
                entries[range]
                    .iter()
                    .map(|(_, v)| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" │ ")
            };
            let mut line = combine(0..entries.len());
            if entries.len() < 2 || self.width_limit.is_some_and(|w| self.width(&line) > w) {
                let pad = if entries.len() < 2 {
                    separate
                } else if mem {
                    4
                } else {
                    3
                };
                for (key, v) in entries {
                    rows.push((
                        if pad == align {
                            v
                        } else {
                            self.element(key, pad)
                        },
                        ACTIVITY.contains(&key),
                    ))
                }
            } else {
                if let Some(w) = self.width_limit
                    && let Some(i) = entries
                        .iter()
                        .position(|(key, _)| {
                            arr(&self.display["rightAlign"]).iter().any(|v| v == *key)
                        })
                        .filter(|&i| i > 0)
                {
                    let left = combine(0..i);
                    let right = combine(i..entries.len());
                    line = format!(
                        "{left}{}{right}",
                        " ".repeat(w.saturating_sub(self.width(&left) + self.width(&right)))
                    );
                }
                rows.push((line, entries.iter().any(|(key, _)| ACTIVITY.contains(key))))
            }
        }
        let files = self.files();
        if !files.is_empty() {
            rows.push((files, false))
        }
        for k in ["sessionTokens", "compactions"] {
            if !seen.contains(k) {
                let v = self.detail(k);
                if !v.is_empty() {
                    rows.push((v, false))
                }
            }
        }
        rows
    }
}
