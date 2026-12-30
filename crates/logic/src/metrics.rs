//! Assemble render inputs exclusively from the host's named resources.
use protocol::{Input, Request, Response};
use serde_json::{Value as V, json};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;
mod ledger;
mod usage;
pub(super) type Ask<'a> = dyn FnMut(Request) -> Response + 'a;
pub(super) fn strval(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
pub(super) fn clip(s: &str, n: usize, suffix: &str) -> String {
    if s.encode_utf16().count() <= n {
        return s.into();
    }
    let mut left = n.saturating_sub(suffix.encode_utf16().count());
    let mut out = String::new();
    for g in s.graphemes(true) {
        let Some(rem) = left.checked_sub(g.encode_utf16().count()) else {
            break;
        };
        out.push_str(g);
        left = rem;
    }
    out + suffix
}
pub(super) fn label(s: &str, n: usize, suffix: &str) -> String {
    clip(crate::render::clean(s).trim(), n, suffix)
}
fn extra(v: &V) -> Option<String> {
    let out = v.as_str()?;
    let text = match serde_json::from_str::<V>(out) {
        Ok(data) => data["label"].as_str()?.to_owned(),
        Err(_) => out
            .lines()
            .rev()
            .map(str::trim)
            .find(|s| !s.is_empty())?
            .to_owned(),
    };
    let text = crate::render::clean(&text);
    (!text.is_empty()).then(|| clip(&text, 50, "…"))
}

fn auth(root: &V, env: &V) -> V {
    let key = &env["ANTHROPIC_API_KEY"];
    if key == true || !strval(key).trim().is_empty() {
        return json!({"method":"API Key","email":null,"user":null});
    }
    let a = &root["oauthAccount"];
    let read = |k: &str| label(strval(&a[k]), 128, "");
    let mut method = read("organizationType")
        .split('_')
        .filter_map(|s| {
            let mut it = s.chars();
            Some(it.next()?.to_uppercase().to_string() + it.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ");
    let tier = read("organizationRateLimitTier");
    if !method.is_empty()
        && let Some((_, tail)) = tier.rsplit_once('_')
        && let Some(n) = tail.strip_suffix(['x', 'X'])
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && !method.to_lowercase().contains(&tail.to_lowercase())
    {
        method.push(' ');
        method.push_str(tail)
    }
    let email = read("emailAddress");
    let user = if email.is_empty() {
        read("displayName")
    } else {
        email.split('@').next().unwrap_or_default().to_owned()
    };
    json!({"method":(!method.is_empty()).then_some(method),"email":(!email.is_empty()).then_some(email),"user":(!user.is_empty()).then_some(user)})
}

fn memory(v: &V) -> Option<V> {
    let mut total = v["totalBytes"].as_u64().unwrap_or_default();
    let mut free = v["freeBytes"].as_u64();
    let kb = |key: &str| {
        let mut parts = v["meminfo"]
            .as_str()?
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace();
        let n = parts.next()?.parse::<u64>().ok()?;
        (parts.next()? == "kB").then(|| n.saturating_mul(1024))
    };
    let vm = |key: &str| {
        v["vmStat"]
            .as_str()?
            .split_once(key)?
            .1
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse::<u64>()
            .ok()
    };
    if let (Some(t), Some(f)) = (kb("MemTotal:"), kb("MemAvailable:")) {
        total = t;
        free = Some(f)
    } else if let (Some(page), Some(a), Some(w)) = (
        vm("page size of "),
        vm("Pages active:"),
        vm("Pages wired down:"),
    ) {
        free = Some(total.saturating_sub(page.saturating_mul(a.saturating_add(w))))
    }
    let free = free?.min(total);
    let used = total - free;
    (total>0).then(||json!({"totalBytes":total,"freeBytes":free,"usedBytes":used,"usedPercent":(used as f64*100./total as f64).round() as u64}))
}

fn keys(v: &V) -> impl Iterator<Item = &String> {
    v.as_object().into_iter().flat_map(|m| m.keys())
}
fn disabled<'a>(v: &'a V, k: &str) -> BTreeSet<&'a str> {
    v[k].as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .collect()
}
fn counts(v: &V, root: &V) -> V {
    let (user, project, local) = (
        &v["userSettings"],
        &v["projectSettings"],
        &v["localSettings"],
    );
    let blocked = disabled(root, "disabledMcpServers");
    let user_mcp = keys(&user["mcpServers"])
        .chain(keys(&root["mcpServers"]))
        .filter(|k| !blocked.contains(k.as_str()))
        .collect::<BTreeSet<_>>();
    let blocked = disabled(local, "disabledMcpjsonServers");
    let project_mcp = keys(&project["mcpServers"])
        .chain(keys(&local["mcpServers"]))
        .chain(keys(&v["mcpJson"]["mcpServers"]).filter(|k| !blocked.contains(k.as_str())))
        .collect::<BTreeSet<_>>();
    let hooks: usize = [user, project, local]
        .iter()
        .map(|s| keys(&s["hooks"]).count())
        .sum();
    json!({"claudeMdCount":v["claudeMdCount"].as_u64().unwrap_or_default(),"rulesCount":v["rulesCount"].as_u64().unwrap_or_default(),"hooksCount":hooks,"mcpCount":user_mcp.len()+project_mcp.len()})
}

pub fn gather(input: &Input, config: &V, ask: &mut Ask<'_>) -> V {
    let stdin = &input.stdin;
    let files = input.command.is_empty() || input.command.iter().any(|x| x == "--last");
    let d = &config["display"];
    let mut probes = vec!["extra".to_owned()];
    let show_memory = d["showMemoryUsage"] == true && config["lineLayout"] == "expanded";
    if show_memory {
        probes.push("memory".into())
    }
    if d["showUsage"] == true && !strval(&d["externalUsagePath"]).is_empty() {
        probes.push("usage.read".into())
    }
    let native = usage::native(&stdin["rate_limits"]);
    let write = !strval(&d["externalUsageWritePath"]).is_empty() && !native.is_null();
    if write {
        probes.push("usage.target".into())
    }
    let git = &config["gitStatus"];
    let show_worktrees = git["enabled"] == true
        && git["showWorktree"] == "line"
        && !strval(&stdin["cwd"]).is_empty();
    if show_worktrees {
        probes.extend(["git.worktrees".into(), "git.toplevel".into()])
    }
    let facts = ask(Request::Probe(probes));
    let show_auth = files && (d["showAuth"] == true || d["showAuthUser"] == true);
    let show_counts = files && d["showConfigCounts"] == true;
    let root = if show_auth || show_counts {
        ask(Request::Read("claudeJson".into()))
    } else {
        V::Null
    };
    let mut out = if show_counts {
        counts(&ask(Request::Read("counts".into())), &root)
    } else {
        counts(&V::Null, &V::Null)
    };
    if show_auth {
        out["authInfo"] = auth(&root, &input.facts["env"])
    }
    if show_memory {
        out["memoryUsage"] = json!(memory(&facts["memory"]))
    }
    out["extraLabel"] = json!(extra(&facts["extra"]));
    out["gitStatus"] = json!(crate::vcs::status(stdin, config, ask));
    if show_worktrees {
        out["worktrees"] = crate::vcs::worktrees(&facts["git.worktrees"], &facts["git.toplevel"])
    }
    out["transcript"] = crate::transcript::read(
        files && !strval(&stdin["transcript_path"]).is_empty() && needs_transcript(stdin, config),
        d,
        input.now,
        ask,
    );
    if write && let Some(snapshot) = usage::snapshot(&facts["usage.target"], &native, input.now) {
        out["snapshot"] = snapshot
    }
    if d["showUsage"] == true {
        out["usageData"] = usage::resolve(native, &facts["usage.read"], d, input.now)
    }
    if d["showSpeed"] == true {
        out["outputSpeed"] = json!(ledger::speed(stdin, ask))
    }
    if d["showDailyCost"] == true || d["showWeeklyCost"] == true {
        out["costTotals"] = json!(ledger::totals(
            input,
            d,
            out["usageData"]["sevenDayResetAt"].as_i64(),
            ask
        ))
    }
    out
}

fn needs_transcript(stdin: &V, config: &V) -> bool {
    let d = &config["display"];
    let compact = config["lineLayout"] == "compact";
    let visible = |name: &str| {
        compact
            || config["elementOrder"]
                .as_array()
                .is_none_or(|order| order.iter().any(|e| e == name))
    };
    let on = |k: &str| d[k] == true;
    // These summaries are appended even when omitted from elementOrder.
    if on("showSessionTokens") || on("showLastTurnTokens") || on("showCompactions") {
        return true;
    }
    if visible("project") {
        let served = matches!(strval(&d["modelSource"]), "auto" | "transcript")
            && strval(&d["modelOverride"]).is_empty();
        let effort = on("showEffortLevel") && !strval(&stdin["effort"]["level"]).trim().is_empty();
        if d["showModel"] != false && (served || effort)
            || on("showAdvisor") && strval(&d["advisorOverride"]).trim().is_empty()
            || on("showAgentCount")
            || on("showWorkflowCount")
        {
            return true;
        }
    }
    let context = &stdin["context_window"];
    (visible("tools") && on("showTools"))
        || (visible("agents") && on("showAgents"))
        || (visible("todos") && on("showTodos"))
        || (visible("skills") && on("showSkills"))
        || (visible("mcp") && on("showMcp"))
        // Expanded environment displays MCP errors next to config counts.
        || (!compact && visible("environment") && (on("showConfigCounts") || on("showMcp")))
        || (visible("sessionTime") && (on("showSessionStartDate") || on("showLastResponseAt")))
        || (visible("context") && context["used_percentage"].as_f64().unwrap_or_default() <= 0.
            && [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
            ]
            .iter()
            .all(|k| context["current_usage"][*k].as_f64().unwrap_or_default() == 0.))
}
