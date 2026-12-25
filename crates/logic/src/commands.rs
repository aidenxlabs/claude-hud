use crate::{
    Ask,
    config::{self, Loaded},
    draw, lines, render,
};
use protocol::{Input, Output, Request};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;
fn fail(msg: impl Into<String>) -> Output {
    Output {
        failed: true,
        ..lines(vec![msg.into()])
    }
}
fn pretty(v: Value) -> Output {
    lines(
        serde_json::to_string_pretty(&v)
            .unwrap()
            .lines()
            .map(String::from)
            .collect(),
    )
}

fn schema(words: &[String]) -> Output {
    let wanted = words
        .iter()
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>();
    let mut found = vec![];
    for e in config::keys() {
        let text = format!("{} {}", e.key, e.description).to_lowercase();
        let score = wanted.iter().filter(|w| text.contains(*w)).count();
        if wanted.is_empty() || score > 0 {
            found.push((
                score,
                format!(
                    "{} = {} ({}): {}",
                    e.key, e.default, e.accepts, e.description
                ),
            ));
        }
    }
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut result: Vec<_> = found.into_iter().map(|(_, s)| s).collect();
    let notes: Vec<Value> = serde_json::from_str(include_str!("notes.json")).unwrap();
    for note in notes {
        if wanted
            .iter()
            .any(|w| note["words"].as_array().unwrap().iter().any(|a| a == w))
        {
            result.push(format!("Note: {}", note["text"].as_str().unwrap()));
        }
    }
    if result.is_empty() {
        result.push(format!(
            "No config key or note matches \"{}\". `hud schema` with no words lists every key.",
            words.join(" ")
        ));
    }
    lines(result)
}

fn apply(base: &mut Value, overlay: &Value, pairs: &[String]) -> Result<Vec<String>, Vec<String>> {
    let mut errors = vec![];
    let mut messages = vec![];
    for pair in pairs {
        let Some((k, val)) = pair.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            errors.push(format!("{} is not key=value", json!(pair)));
            continue;
        };
        let k = k.trim();
        if matches!(
            k,
            "display.externalUsagePath" | "display.externalUsageWritePath"
        ) {
            errors.push(format!("{k} names a file the HUD reads or writes, so only the user sets it, by editing config.json"));
            continue;
        }
        let v = serde_json::from_str(val).unwrap_or_else(|_| json!(val));
        if let Err(err) = config::check(k, &v) {
            errors.push(err);
            continue;
        }
        let shadow = config::get(overlay, k);
        let prev = shadow
            .or_else(|| config::get(base, k))
            .filter(|x| !x.is_null())
            .unwrap_or(&config::entry(k).unwrap().default);
        let suffix = if shadow.is_some() {
            " claude-hud.json also sets it, and its value wins."
        } else {
            ""
        };
        messages.push(format!("Set {k} = {v} (was {prev}).{suffix}"));
        config::set(base, k, v);
    }
    if errors.is_empty() {
        Ok(messages)
    } else {
        Err(errors)
    }
}
fn set(mut loaded: Loaded, args: &[String]) -> Output {
    if args.is_empty() {
        return fail("Usage: hud set key=value [key=value...], or hud set --undo");
    }
    if let Some(reason) = loaded.unreadable {
        return fail(format!(
            "{reason}, so set would lose what is in it. Fix or move it first. Nothing was changed."
        ));
    }
    match apply(&mut loaded.base, &loaded.overlay, args) {
        Ok(mut msg) => {
            msg.push("`hud set --undo` puts it back.".into());
            Output {
                config: Some(loaded.base),
                ..lines(msg)
            }
        }
        Err(mut errs) => {
            errs.push("Nothing was changed.".into());
            Output {
                failed: true,
                ..lines(errs)
            }
        }
    }
}

fn mask(text: &str) -> String {
    text.graphemes(true)
        .map(|s| match (s, render::width(s)) {
            ("/" | "\\", _) => s,
            (_, 0) => "",
            (_, 1) => "x",
            _ => "全",
        })
        .collect()
}
fn scrub(v: &mut Value, path: &str) {
    match v {
        Value::Array(items) => {
            for item in items {
                scrub(item, "*");
            }
        }
        Value::Object(obj) => {
            for (k, item) in obj {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                scrub(item, &p);
            }
        }
        Value::String(s)
            if !matches!(
                path,
                "version"
                    | "model.id"
                    | "model.display_name"
                    | "effort.level"
                    | "prompt_cache.ttl"
                    | "workspace.repo.host"
            ) =>
        {
            *s = mask(s)
        }
        _ => {}
    }
}
fn minimal(config: &Value) -> Value {
    let mut result = json!({});
    for e in config::keys() {
        let Some(val) = config::get(config, &e.key) else {
            continue;
        };
        if *val == e.default {
            continue;
        }
        let mut val = val.clone();
        if e.free_text {
            scrub(&mut val, "*");
        }
        config::set(&mut result, &e.key, val);
    }
    result
}
type Flags = HashMap<String, Vec<String>>;
fn flags(args: &[String]) -> Flags {
    let mut flags = Flags::new();
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        if a.starts_with("--") {
            let values = flags.entry(a.clone()).or_default();
            values.push(
                it.next_if(|v| !v.starts_with("--"))
                    .cloned()
                    .unwrap_or_default(),
            );
            while let Some(v) = it.next_if(|v| !v.starts_with("--")) {
                values.push(v.clone());
            }
        }
    }
    flags
}
fn preview(mut input: Input, mut loaded: Loaded, f: Flags, ask: &mut Ask<'_>) -> Output {
    if let Some(pairs) = f.get("--set")
        && let Err(errors) = apply(&mut loaded.base, &loaded.overlay, pairs)
    {
        return Output {
            failed: true,
            ..lines(errors)
        };
    }
    let last = f.contains_key("--last");
    if last && input.stdin.is_null() {
        return fail(
            "No real render to replay yet: Claude Code hasn't run the HUD since it was installed.",
        );
    }
    let state = f
        .get("--state")
        .and_then(|v| v.last())
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("{}");
    let Ok(patch) = serde_json::from_str::<Value>(state) else {
        return fail(
            " --state must be JSON, such as '{\"context_window\":{\"used_percentage\":90}}'".trim(),
        );
    };
    let width = f
        .get("--width")
        .and_then(|v| v.last())
        .map(|n| n.parse().unwrap_or(0))
        .unwrap_or_else(|| input.columns.unwrap_or(100));
    if !(10..=1000).contains(&width) {
        return fail("--width must be a whole number from 10 to 1000");
    }
    let sample = if last {
        input.stdin
    } else {
        serde_json::from_str(include_str!("sample.json")).unwrap()
    };
    input.stdin = config::merge(sample, &patch);
    input.columns = Some(width);
    let cfg = config::normalize(&config::merge(loaded.base, &loaded.overlay));
    let out = if last {
        draw(&input, &cfg, ask)
    } else {
        draw(&input, &cfg, &mut |_| Value::Null)
    };
    let title = if last {
        "replaying the last real render"
    } else {
        "with a sample session"
    };
    let mut msg = vec![format!("Preview at {width} columns, {title}:")];
    msg.extend(out.lines.iter().map(|s| render::strip_ansi(s)));
    lines(msg)
}
fn report(mut input: Input, loaded: Loaded, flags: Flags) -> Output {
    if input.stdin.is_null() {
        return fail(
            "No render to report yet: Claude Code hasn't run the HUD since it was installed. Use `hud doctor`.",
        );
    }
    let valid=Regex::new(r"(?s)^(exit 0|finishes within [0-9]+ms|at most [0-9]+ lines|no line wider than columns|every line closes its OSC 8 link|only safe escapes|no lone surrogate|contains .+|lacks .+)$").unwrap();
    let mut expect = vec![
        "exit 0",
        "only safe escapes",
        "no line wider than columns",
        "every line closes its OSC 8 link",
    ];
    for word in flags.get("--expect").into_iter().flatten() {
        if !valid.is_match(word) {
            return fail(format!("Not in the case vocabulary: {}", json!(word)));
        }
        if !expect.contains(&word.as_str()) {
            expect.push(word);
        }
    }
    scrub(&mut input.stdin, "");
    input.columns = Some(input.columns.unwrap_or(100));
    let beat = &input.facts["heartbeat"];
    input.now = beat["at"].as_i64().unwrap_or(input.now);
    let time = chrono::DateTime::from_timestamp_millis(input.now)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let cfg = minimal(&loaded.config);
    let case = json!({
        "note":flags.get("--note").map(|a|a.join(" ")).unwrap_or_default(),
        "columns":input.columns,"stdin":input.stdin,"expect":expect,"config":cfg,
        "versions":{"claudeCode":input.stdin["version"],"runtime":beat["runtime"],"hud":input.facts["plugin"]["version"]},
        "platform":input.facts["platform"],"tz":input.facts["tz"].as_str().unwrap_or("UTC"),
        "timezoneOffset":input.facts["timezoneOffset"], "now":time
    });
    input.facts["env"] = json!({});
    let actual = draw(&input, &config::normalize(&cfg), &mut |_| Value::Null);
    pretty(
        json!({"case":case,"actual":actual.lines.iter().map(|s|render::strip_ansi(s)).collect::<Vec<_>>()}),
    )
}
fn doctor(input: &Input, loaded: Loaded, ask: &mut Ask<'_>) -> Output {
    let facts = &input.facts;
    let beat = &facts["heartbeat"];
    let settings = ask(Request::Read("settings".into()));
    let mut status = json!({"kind":"none"});
    let mut hooks = None;
    for item in settings.as_array().into_iter().flatten() {
        if hooks.is_none() && item["disableAllHooks"].is_boolean() {
            hooks = Some(item);
        }
        if status.get("scope").is_none() && item["statusLine"].is_object() {
            let command = item["statusLine"]["command"].as_str().unwrap_or("");
            let kind = if command.is_empty() {
                "none"
            } else if command.contains("claude-hud") {
                "claude-hud"
            } else {
                "other"
            };
            status = json!({"scope":item["scope"],"file":item["file"],"kind":kind,"command":redact(command)});
        }
    }
    let mut findings = vec![];
    match status["kind"].as_str() {
        Some("none") => findings.push("No statusLine is set. Fix: `hud install`.".to_owned()),
        Some("other") => findings.push(
            "statusLine runs another command. Ask the user, then run hud install --replace.".into(),
        ),
        _ if status["command"]
            .as_str()
            .is_some_and(|s| s.contains(".mjs") || s.contains("statusline.cmd")) =>
        {
            findings.push("Legacy launcher detected. Run hud install to migrate.".into())
        }
        _ if beat.is_null() => findings.push(
            "Claude Code hasn't run the HUD yet. Send a message or run hud install again.".into(),
        ),
        _ => {}
    }
    if let Some(item) = hooks
        && item["disableAllHooks"] == true
    {
        findings.push(format!(
            "disableAllHooks is true in {} settings. Ask the user before changing it.",
            item["scope"]
        ));
    }
    let last = if let Some(at) = beat["at"].as_i64() {
        if status["kind"] == "claude-hud"
            && (beat["runtime"] != facts["runtime"]["version"]
                || (beat["path"] != facts["runtime"]["path"]
                    && beat["path"] != facts["launcherPath"]))
        {
            findings.push("The last render used another HUD version or installation. Check the plugin update or run hud install.".into());
        }
        if beat["outcome"] != "ok" {
            findings.push(format!("The last render failed: {}", beat["outcome"]));
        }
        json!({"secondsAgo":((input.now.saturating_sub(at) as f64)/1000.).round(),"runtime":beat["runtime"],"path":beat["path"],"outcome":beat["outcome"],"columns":beat["columns"]})
    } else {
        Value::Null
    };
    findings.extend(
        loaded
            .problems
            .iter()
            .map(|s| format!("{s}. Run hud schema and hud set to correct this.")),
    );
    if findings.is_empty() {
        findings.push("None. The HUD is set up and rendering.".into());
    }
    pretty(
        json!({"runtime":facts["runtime"],"plugin":facts["plugin"],"lastRender":last,"statusLine":status,"config":{"path":facts["configPath"],"problems":loaded.problems},"findings":findings}),
    )
}
fn redact(s: &str) -> String {
    let mut result = s.to_owned();
    for (pat, to) in [
        (r#"(?i)\b(Bearer)\s+["']?[^"'\s]+"#, "$1 [REDACTED]"),
        (
            r#"(?i)\b(Authorization\s*:\s*)["']?[^"'\s]+"#,
            "$1[REDACTED]",
        ),
        (
            r#"(?i)\b(token|api[_-]?key|secret|password|pass|auth)(=|:|\s+)\s*["']?[^"'\s]+"#,
            "$1$2[REDACTED]",
        ),
        (r"\bsk-[A-Za-z0-9_-]{8,}\b", "sk-[REDACTED]"),
        (r"\bgh[pousr]_[A-Za-z0-9_]{8,}\b", "[GITHUB_TOKEN_REDACTED]"),
    ] {
        result = Regex::new(pat)
            .unwrap()
            .replace_all(&result, to)
            .into_owned();
    }
    let clean = result.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > 160 {
        format!("{}...", clean.chars().take(157).collect::<String>())
    } else {
        clean
    }
}
pub fn dispatch(input: Input, loaded: Loaded, ask: &mut Ask<'_>) -> Output {
    let args = &input.command[1..];
    match input.command[0].as_str() {
        "set" => set(loaded, args),
        "schema" => schema(args),
        "preview" => {
            let f = flags(args);
            preview(input, loaded, f, ask)
        }
        "doctor" => doctor(&input, loaded, ask),
        "report" => {
            let f = flags(args);
            report(input, loaded, f)
        }
        name => fail(format!("Unknown command {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets() {
        assert_eq!(
            redact("bash ~/line.sh --token=hunter2"),
            "bash ~/line.sh --token=[REDACTED]"
        );
        assert_eq!(mask("/home/ü/项目"), "/xxxx/x/全全");
    }
    #[test]
    fn scope() {
        let base = json!({"display":{"customLine":"private"},"gitStatus":{"protectedBranches":["main","other"]}});
        let safe = minimal(&config::normalize(&base));
        assert_eq!(safe["display"]["customLine"], "xxxxxxx");
        assert_eq!(
            safe["gitStatus"]["protectedBranches"],
            json!(["xxxx", "xxxxx"])
        );
    }
    #[test]
    fn atomic_set() {
        let v = Loaded::new(json!({"x":2}), Value::Null);
        let out = set(
            v,
            &[
                "display.showTools=true".into(),
                "display.externalUsagePath=/tmp/x".into(),
            ],
        );
        assert!(out.failed && out.config.is_none());
    }
    #[test]
    fn search() {
        assert!(schema(&["tools".into()]).lines[0].starts_with("display.showTools = false"));
        assert!(
            schema(&["refresh".into()])
                .lines
                .iter()
                .any(|s| s.contains("refreshInterval"))
        );
    }
}
