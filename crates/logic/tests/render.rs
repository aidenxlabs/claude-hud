use logic::render::*;
use serde_json::json;

#[test]
fn narrow_link() {
    let s = "\x1b]8;;https://example.com\x1b\\中文分支👩‍💻e\u{301}very-long-name\x1b]8;;\x1b\\";
    let cut = truncate(s, 20);
    assert!(width(&cut) <= 20);
    assert!(cut.ends_with("\x1b]8;;\x1b\\...\x1b[0m"));
    assert_eq!(strip_ansi(&cut), "中文分支👩‍💻e\u{301}very-l...");
    assert_eq!(clean("\x1b[33mhi\x07\u{202E}"), "hi");
}
#[test]
fn narrow_render() {
    let ctx = json!({"config":{"language":"zh","elementOrder":["context"]}});
    let lines = render(&ctx, Some(20), 0);
    assert!(!lines.is_empty());
    assert!(lines.iter().all(|line| width(line) <= 20));
}
fn plain(ctx: serde_json::Value) -> String {
    strip_ansi(&render(&ctx, None, 0).join("\n"))
}

#[test]
fn links_and_badges_are_indivisible() {
    let ctx = json!({"env":{"CLAUDE_CODE_USE_VERTEX":"1"},"stdin":{"model":{"id":"Opus"},"cwd":"/tmp/a │ b-project"},"config":{"elementOrder":["project"]}});
    let lines = render(&ctx, Some(15), 0);
    assert_eq!(
        strip_ansi(&lines.join("\n")),
        "[Opus | Vertex]\na │ b-project"
    );
    let lines = render(&ctx, Some(8), 0);
    assert_eq!(strip_ansi(&lines.join("\n")), "[Opus...\na │ b...");
    assert!(lines[1].contains("\x1b]8;;\x1b\\..."));
}
#[test]
fn protected_branch_link_at_every_width() {
    let ctx = json!({"gitStatus":{"branch":"中文 | feature👩‍💻e\u{301}","branchUrl":"https://example.com/a b"},"config":{"language":"zh-TW","elementOrder":["project"],"display":{"showModel":false}}});
    for n in 1..=50 {
        let lines = render(&ctx, Some(n), 0);
        for line in lines {
            assert!(width(&line) <= n);
            assert_eq!(
                line.matches("\x1b]8;;https").count(),
                line.matches("\x1b]8;;\x1b\\").count()
            );
        }
    }
}
#[test]
fn windows_file_urls_and_unsafe_branch_protocol() {
    let ctx = json!({"platform":"win32","stdin":{"cwd":"D:\\桌面\\a b#%E6"},"gitStatus":{"branch":"test","branchUrl":"javascript:bad"},"config":{"elementOrder":["project"]}});
    let line = render(&ctx, None, 0).join("");
    assert!(line.contains("file:///D:/桌面/a%20b%23%25E6"));
    assert!(!line.contains("javascript"));
}
#[test]
fn model_effort_and_routed_cost() {
    let mut ctx = json!({"stdin":{"model":{"id":"anthropic.claude-opus","display_name":"Claude Opus (1M context)"},"effort":{"level":"HIGH"},"cost":{"total_cost_usd":0.1234}},"transcript":{"ultracodeActive":true,"lastAssistantModel":"proxy"},"config":{"display":{"showEffortLevel":true,"effortFormat":"symbol","showCost":true,"modelSource":"auto","modelFormat":"short"},"elementOrder":["project"]}});
    assert_eq!(plain(ctx.clone()), "[proxy ◑ ultracode(high)]");
    ctx["config"]["display"]["showRoutedCost"] = json!(true);
    ctx["transcript"]["lastAssistantModel"] = json!("claude-haiku");
    assert_eq!(plain(ctx), "[Opus ◑ ultracode(high)] │ Cost $0.123");
}
#[test]
fn context_window_fallback_and_critical_breakdown() {
    let mut ctx = json!({"stdin":{"context_window":{"used_percentage":0,"context_window_size":200000}},"transcript":{"contextTokens":100000},"config":{"display":{"showContextBar":false,"contextValue":"both"},"elementOrder":["context"]}});
    assert_eq!(plain(ctx.clone()), "Context 50% (100k/200k)");
    ctx["stdin"]["context_window"]["current_usage"] =
        json!({"input_tokens":45000,"cache_read_input_tokens":55000});
    ctx["stdin"]["context_window"]["used_percentage"] = json!(90);
    assert_eq!(
        plain(ctx),
        "Context 50% (100k/200k) · auto-compact 90% (in: 45k, cache: 55k)"
    );
}
#[test]
fn context_percent_matches_the_model_limit_beside_it() {
    let line = |lang: &str, size: u64, percent: Option<u64>, live: u64, saved: u64| {
        let usage = (live > 0).then(|| json!({"input_tokens":2,"cache_read_input_tokens":live-2}));
        plain(
            json!({"stdin":{"context_window":{"context_window_size":size,"used_percentage":percent,"current_usage":usage}},"transcript":{"contextTokens":saved},"config":{"language":lang,"display":{"contextValue":"both"},"elementOrder":["context"]}}),
        )
    };
    // One session on a 1M model that auto-compacts at 400k: start, early, late, just compacted, next reply.
    for (percent, live, saved, expected) in [
        (None, 0, 0, "░░░░░░░░░░ 0% (0/1.0M)"),
        (
            Some(4),
            16000,
            0,
            "░░░░░░░░░░ 2% (16k/1.0M) · auto-compact 4%",
        ),
        (
            Some(29),
            115085,
            0,
            "█░░░░░░░░░ 12% (115k/1.0M) · auto-compact 29%",
        ),
        (
            Some(87),
            347994,
            0,
            "████░░░░░░ 35% (348k/1.0M) · auto-compact 87% (in: 2, cache: 348k)",
        ),
        (None, 0, 93504, "█░░░░░░░░░ 9% (94k/1.0M)"),
        (
            Some(23),
            93504,
            0,
            "█░░░░░░░░░ 9% (94k/1.0M) · auto-compact 23%",
        ),
    ] {
        assert_eq!(
            line("en", 1000000, percent, live, saved),
            format!("Context {expected}")
        );
    }
    // The limit follows the model, and a rounding difference is not a second window.
    assert_eq!(
        line("en", 200000, Some(45), 91800, 0),
        "Context █████░░░░░ 46% (92k/200k)"
    );
    for (lang, expected) in [
        ("zh", "自动压缩 29%"),
        ("zh-TW", "自動壓縮 29%"),
        ("pt-BR", "compactação automática 29%"),
    ] {
        let text = line(lang, 1000000, Some(29), 115085, 0);
        assert!(text.ends_with(&format!(" · {expected}")), "{text}");
    }
}
#[test]
fn pace_alert_overrides_threshold_and_limit_uses_absolute_clock() {
    let mut ctx = json!({"usageData":{"fiveHour":10,"fiveHourResetAt":17100000},"config":{"elementOrder":["usage"],"display":{"usageBarEnabled":false,"usageThreshold":50,"timeFormat":"elapsedAndAbsolute","hourCycle":"h23"}}});
    assert!(plain(ctx.clone()).is_empty());
    ctx["config"]["display"]["usagePace"] = json!(true);
    assert_eq!(plain(ctx.clone()), "Usage 5h 10% ▲ (5% elapsed, at 04:45)");
    ctx["usageData"]["fiveHour"] = json!(100);
    assert_eq!(plain(ctx), "Usage ⚠ Limit reached (resets at 04:45)");
}
#[test]
fn cache_memory_and_time() {
    let ctx = json!({"memoryUsage":{"usedPercent":50,"usedBytes":1610612736_i64,"totalBytes":3221225472_i64},"stdin":{"prompt_cache":{"caching_observed":true,"warm":true,"expires_at":45,"hit_ratio":0.125}},"transcript":{"sessionStart":0,"lastAssistantResponseAt":-65000},"config":{"elementOrder":["promptCache","cacheHitRate","memory","sessionTime"],"display":{"showPromptCache":true,"promptCacheFormat":"relative","showCacheHitRate":true,"showMemoryUsage":true,"showSessionStartDate":true,"showLastResponseAt":true}}});
    assert_eq!(
        plain(ctx),
        "Cache ⏱ 45s │ Cache hit 12.5%\nApprox RAM █████░░░░░ 1.5 GB / 3.0 GB (50%)\nStarted: 1970-01-01 00:00 │ Last reply: 1m ago"
    );
}
#[test]
fn running_tools_skills_agents_and_todos() {
    let ctx = json!({"transcript":{"tools":[{"name":"Skill"},{"name":"Read"},{"name":"Read"},{"name":"Edit","status":"running","target":"a.txt"}],"skills":["debug"],"agents":[{"id":"1","type":"worker","status":"running","startTime":-4000,"model":"claude-haiku-4-5-20251001"},{"id":"2","status":"completed","endTime":-65000}],"todos":[{"status":"completed"},{"status":"in_progress","content":"ship"}]},"config":{"elementOrder":["tools","skills","agents","todos"],"display":{"showSkills":true}}});
    assert_eq!(
        plain(ctx),
        "◐ Edit: a.txt | ✓ Read ×2\n✓ Skills (1): debug\n◐ worker [haiku-4.5] (4s)\n▸ ship (1/2)"
    );
}
#[test]
fn default_layout_gives_each_category_its_own_line() {
    let display = json!({"showCost":true,"showMemoryUsage":true,"showPromptCache":true,"showCacheHitRate":true,"showSessionTokens":true,"showSessionStartDate":true,"showOutputStyle":true,"showTools":true,"showSkills":true});
    let mut ctx = json!({
        "stdin":{"model":{"id":"Opus"},"cwd":"/tmp/app","output_style":{"name":"default"},"cost":{"total_cost_usd":1.5},"context_window":{"used_percentage":45,"context_window_size":200000},"prompt_cache":{"caching_observed":true,"warm":true,"expires_at":45,"hit_ratio":0.125}},
        "usageData":{"fiveHour":25,"fiveHourResetAt":17100000},
        "memoryUsage":{"usedPercent":50,"usedBytes":1610612736_i64,"totalBytes":3221225472_i64},
        "transcript":{"sessionStart":0,"sessionTokens":{"inputTokens":1000,"outputTokens":200},"tools":[{"name":"Skill"},{"name":"Read"}],"skills":["debug"]},
        "config":logic::config::normalize(&json!({"display":display}))
    });
    let text = plain(ctx.clone());
    let lines: Vec<_> = text.lines().collect();
    let starts = [
        "[Opus] │ app",
        "Context ",
        "Usage ",
        "Approx RAM ",
        "Cache ",
        "Cost $1.50 │ Tokens ",
        "style: default │ Started:",
        "✓ Read",
        "✓ Skills",
    ];
    assert_eq!(lines.len(), starts.len(), "{text}");
    for (line, start) in lines.iter().zip(starts) {
        assert!(line.starts_with(start), "{line:?} lacks {start:?}\n{text}");
    }
    assert!(lines[4].contains(" │ Cache hit "), "{text}");
    // A context without layout keys falls back to the schema defaults.
    ctx["config"] = json!({"display":display});
    assert_eq!(plain(ctx), text);
}
#[test]
fn translations_and_aliases() {
    for (lang, name) in [
        ("zh", "上下文"),
        ("zh-Hans", "上下文"),
        ("zh-TW", "上下文"),
        ("zh-Hant", "上下文"),
        ("pt-BR", "Contexto"),
        ("en", "Context"),
    ] {
        assert_eq!(init(lang, true).len(), 2);
        assert_eq!(
            plain(
                json!({"config":{"language":lang,"display":{"showContextBar":false},"elementOrder":["context"]}})
            ),
            format!("{name} 0%")
        );
    }
}
