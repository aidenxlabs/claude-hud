use logic::metrics::gather;
use protocol::{Input, Request};
use serde_json::{Value, json};

fn input() -> Input {
    serde_json::from_value(json!({"stdin":{"cwd":"/repo","session_id":"one","transcript_path":"test","cost":{"total_cost_usd":3}},"command":[],"now":1790856000000_i64,"columns":80,"facts":{}})).unwrap()
}

#[test]
fn rotation() {
    let mut cache = json!({});
    let mut i = input();
    for (name, price, total) in [
        ("Read", 3, 0.),
        ("Read", 4, 1.),
        ("Bash", 4, 1.),
        ("LongToolName", 4, 1.),
        ("Edit", 5, 2.),
    ] {
        i.stdin["cost"]["total_cost_usd"] = json!(price);
        let log = format!(
            "{}\n",
            json!({"type":"assistant","message":{"id":"abc","content":[{"type":"tool_use","name":name,"id":name}],"usage":{"input_tokens":123}}})
        );
        let data = gather(
            &i,
            &json!({"display":{"showDailyCost":true,"showTools":true}}),
            &mut |r| match r {
                Request::CacheRead(k) => cache[k].clone(),
                Request::CacheWrite { key, value } => {
                    cache[key] = value;
                    Value::Bool(true)
                }
                Request::Transcript { offset, .. } => {
                    let pos = if offset as usize > log.len() {
                        0
                    } else {
                        offset as usize
                    };
                    json!({"id":"same","text":&log[pos..],"offset":pos,"next":log.len(),"size":log.len()})
                }
                _ => Value::Null,
            },
        );
        assert_eq!(data["transcript"]["tools"].as_array().unwrap().len(), 1);
        assert_eq!(data["transcript"]["tools"][0]["name"], name);
        assert_eq!(data["transcript"]["sessionTokens"]["inputTokens"], 123);
        assert_eq!(data["costTotals"]["todayUsd"].as_f64(), Some(total));
    }
}

#[test]
fn invalid_facts() {
    let data = gather(
        &input(),
        &json!({"lineLayout":"expanded","gitStatus":{"enabled":true},"display":{"showUsage":true,"showMemoryUsage":true,"showTools":true,"showConfigCounts":true}}),
        &mut |_| json!({"text":[],"git.status":{"stdout":false},"memory":{"meminfo":42}}),
    );
    for key in ["gitStatus", "usageData", "memoryUsage"] {
        assert!(data[key].is_null())
    }
    assert_eq!(data["mcpCount"], 0);
}

fn session(log: &str, cache: &mut Value) -> Value {
    let mut asks = vec![];
    let resumed = cache["transcript"]["offset"].as_u64();
    let mut answer = gather(
        &input(),
        &json!({"display":{"showAgents":true,"showAgentEffort":true}}),
        &mut |r| match r {
            Request::Transcript { offset, limit } => {
                let pos = offset as usize;
                asks.push(pos);
                let end = (pos + limit as usize).min(log.len());
                json!({"id":"test","offset":pos,"next":end,"text":&log[pos..end],"size":log.len()})
            }
            Request::CacheRead(k) => cache[k].clone(),
            Request::CacheWrite { key, value } => {
                cache[key] = value;
                Value::Null
            }
            Request::Subagent(id) if id == "child" => {
                json!("{\"type\":\"assistant\",\"effort\":\"max\"}")
            }
            _ => Value::Null,
        },
    );
    if let Some(at) = resumed {
        assert!(
            asks.contains(&(at as usize)),
            "did not resume at {at}: {asks:?}"
        )
    }
    answer["transcript"].take()
}

#[test]
fn recorded_transcript_and_resume() {
    let log = include_str!("../../../tests/golden/transcript.jsonl");
    let mut cache = json!({});
    let t = session(log, &mut cache);
    assert_eq!(
        t["sessionTokens"],
        json!({"inputTokens":5600,"outputTokens":1750,"cacheCreationTokens":26500,"cacheReadTokens":227900})
    );
    assert_eq!(t["mcpErrors"], json!(["github"]));
    assert_eq!(t["agents"][0]["status"], "completed");
    assert_eq!(t["tools"][6]["status"], "running");
    assert_eq!(t["todos"][1]["status"], "in_progress");
    assert_eq!(t["contextTokens"], 33400);
    assert_eq!(t["compactionCount"], 1);
    let new = format!(
        "{log}\n{}",
        json!({"type":"assistant","message":{"usage":{"input_tokens":5}}})
    );
    let updated = session(&new, &mut cache);
    assert_eq!(updated["sessionTokens"]["inputTokens"], 5605);
    assert_eq!(updated, session(&format!("{new}\n"), &mut cache));
    assert_eq!(updated, session(&new, &mut json!({})));
}

#[test]
fn agents_tasks_and_tokens() {
    let log=[
json!({"type":"assistant","message":{"id":"a","usage":{"input_tokens":4,"output_tokens":9},"content":[{"type":"tool_use","id":"p","name":"Agent","input":{"run_in_background":true}},{"type":"tool_use","id":"a","name":"TaskCreate","input":{"subject":"one"}},{"type":"tool_use","id":"b","name":"TaskCreate","input":{"subject":"two"}}]}}),
json!({"type":"user","toolUseResult":{"agentId":"child"},"message":{"content":[{"type":"tool_result","tool_use_id":"p"}]}}),
json!({"type":"assistant","message":{"id":"a","usage":{"input_tokens":8,"output_tokens":1},"content":[{"type":"tool_use","id":"c","name":"TaskUpdate","input":{"status":"deleted","taskId":1}},{"type":"tool_use","id":"d","name":"TaskUpdate","input":{"status":"done","taskId":2}}]}}),
json!({"type":"user","message":{"content":"continue"}}),
json!({"type":"assistant","message":{"id":"b","usage":{"input_tokens":3}}}),
json!({"type":"queue-operation","operation":"enqueue","content":"<task-id>child</task-id>","timestamp":input().now}),
].map(|v|v.to_string()).join("\n");
    let t = session(&log, &mut json!({}));
    assert_eq!(t["agents"][0]["status"], "completed");
    assert_eq!(t["agents"][0]["effort"], "max");
    assert_eq!(t["openTasks"], json!([]));
    assert_eq!(t["todos"], json!([{"content":"two","status":"completed"}]));
    assert_eq!(t["sessionTokens"]["inputTokens"], 11);
    assert_eq!(t["sessionTokens"]["outputTokens"], 9);
    assert_eq!(t["lastTurnTokens"]["inputTokens"], 3);
}

#[test]
fn vcs_fallback_numstat_and_links() {
    let mut i = input();
    i.stdin["workspace"] = json!({"repo":{"host":"github.com","owner":"demo","name":"hud"}});
    let config =
        json!({"gitStatus":{"enabled":true,"showFileStats":true},"jjStatus":{"enabled":true}});
    let data = gather(
        &i,
        &config,
        &mut |_| json!({"jj":"invalid","git.status":{"stdout":"# branch.head test/one#2\0# branch.ab +3 -1\x002 R. N... 1 2 3 a b R100 path/file name\0previous\0? x\0"},"git.numstat":{"stdout":"2\t1\t\0previous\0path/file name\0-\t-\tbinary\0"}}),
    );
    let v = &data["gitStatus"];
    assert_eq!(
        v["fileStats"]["trackedFiles"][0]["lineDiff"],
        json!({"added":2,"deleted":1})
    );
    assert_eq!(
        v["branchUrl"],
        "https://github.com/demo/hud/tree/test/one%232"
    );
    assert_eq!(v["ahead"], 3);
    let data = gather(
        &i,
        &config,
        &mut |_| json!({"jj":"abc\x1ffirst\x1esecond\x1f1\x1f0\n"}),
    );
    assert_eq!(data["gitStatus"]["branch"], "first");
    assert_eq!(data["gitStatus"]["isDirty"], true);
}

#[test]
fn external_usage_counts_auth_memory_and_extra() {
    let mut i = input();
    i.stdin["rate_limits"] = json!({"five_hour":{"used_percentage":12.5}});
    let config = json!({"lineLayout":"expanded","display":{"showAuth":true,"showConfigCounts":true,"showMemoryUsage":true,"showUsage":true,"externalUsagePath":"/in","externalUsageWritePath":"/out.json","externalUsageFreshnessMs":30000}});
    let snapshot=json!({"updated_at":i.now,"five_hour":{"used_percentage":90},"seven_day":{"used_percentage":33},"model_scoped":[{"display_name":"opus","utilization":150}]}).to_string();
    let data = gather(&i, &config, &mut |r| match r {
        Request::Read(k) if k == "claudeJson" => {
            json!({"oauthAccount":{"emailAddress":"user@mail","organizationType":"claude_max","organizationRateLimitTier":"default_20x"},"disabledMcpServers":["b"]})
        }
        Request::Read(k) if k == "counts" => {
            json!({"userSettings":{"hooks":{"a":1},"mcpServers":{"a":{},"b":{}}},"projectSettings":{"mcpServers":{"a":{}}},"localSettings":{"disabledMcpjsonServers":["b"]},"mcpJson":{"mcpServers":{"b":{}}}})
        }
        Request::Probe(_) => {
            json!({"extra":"line1\n\u{1b}[31mok","memory":{"meminfo":"MemTotal: 100 kB\nMemAvailable: 30 kB"},"usage.read":snapshot,"usage.target":{"text":null,"mtimeMs":null}})
        }
        _ => Value::Null,
    });
    assert_eq!(data["authInfo"]["method"], "Claude Max 20x");
    assert_eq!(data["authInfo"]["user"], "user");
    assert_eq!(data["extraLabel"], "ok");
    assert_eq!(data["mcpCount"], 2);
    assert_eq!(data["hooksCount"], 1);
    assert_eq!(data["memoryUsage"]["usedPercent"], 70);
    assert_eq!(data["usageData"]["fiveHour"], 13);
    assert_eq!(data["usageData"]["sevenDay"], 33);
    assert_eq!(data["usageData"]["scopedWindows"][0]["percent"], 100);
    assert!(data["snapshot"]["seven_day"]["used_percentage"].is_null());
}

#[test]
fn calendar_week_through_dst_and_speed() {
    let mut i = input();
    let mut cache = json!({});
    for (at, offset, id, total, weekly, api, output, speed) in [
        (
            "2026-11-01T00:30:00-04:00",
            -14400,
            "a",
            1.,
            0.,
            1000,
            10,
            None,
        ),
        (
            "2026-11-01T12:00:00-05:00",
            -18000,
            "a",
            3.,
            2.,
            2000,
            20,
            Some(20.),
        ),
        (
            "2026-11-07T23:30:00-05:00",
            -18000,
            "b",
            1.,
            2.,
            2100,
            21,
            Some(20.),
        ),
        (
            "2026-11-08T00:30:00-05:00",
            -18000,
            "b",
            2.5,
            1.5,
            0,
            1,
            None,
        ),
    ] {
        i.now = chrono::DateTime::parse_from_rfc3339(at)
            .unwrap()
            .timestamp_millis();
        i.facts["timezoneOffset"] = json!(offset);
        i.stdin["session_id"] = json!(id);
        i.stdin["cost"] = json!({"total_cost_usd":total,"total_api_duration_ms":api});
        i.stdin["context_window"] = json!({"current_usage":{"output_tokens":output}});
        let data = gather(
            &i,
            &json!({"display":{"showWeeklyCost":true,"weeklyCostPeriod":"sunday","showSpeed":true}}),
            &mut |r| match r {
                Request::CacheRead(k) => cache[k].clone(),
                Request::CacheWrite { key, value } => {
                    cache[key] = value;
                    Value::Bool(true)
                }
                _ => Value::Null,
            },
        );
        assert_eq!(data["costTotals"]["weekUsd"].as_f64(), Some(weekly));
        assert_eq!(data["outputSpeed"].as_f64(), speed);
    }
}

#[test]
fn large_transcript_message_eviction_and_unterminated_line() {
    let mut lines = String::new();
    for id in 0..4097 {
        lines.push_str(&format!("{{\"type\":\"assistant\",\"message\":{{\"id\":\"m{id}\",\"usage\":{{\"output_tokens\":1}}}}}}\n"));
    }
    let mut cache = json!({});
    let first = session(&lines, &mut cache);
    assert_eq!(first["sessionTokens"]["outputTokens"], 4097);
    assert_eq!(
        cache["transcript"]["state"]["usage"]
            .as_object()
            .unwrap()
            .len(),
        4096
    );
    let idless = json!({"type":"assistant","message":{"usage":{"output_tokens":3}}});
    lines.push_str(&format!("{idless}\n{idless}\nmalformed\n{idless}"));
    let updated = session(&lines, &mut cache);
    assert_eq!(updated["sessionTokens"]["outputTokens"], 4103);
    assert_eq!(updated, session(&lines, &mut cache));
}
#[test]
fn snapshot_throttle_and_expiry() {
    let mut i = input();
    i.stdin["rate_limits"] = json!({"five_hour":{"used_percentage":15,"resets_at":1790856000}});
    let config = json!({"display":{"showUsage":true,"externalUsagePath":"/in","externalUsageWritePath":"/out.json","externalUsageFreshnessMs":30000}});
    let first = gather(
        &i,
        &config,
        &mut |_| json!({"usage.target":{"text":null,"mtimeMs":null}}),
    );
    assert_eq!(
        first["snapshot"]["five_hour"]["resets_at"],
        "2026-10-01T12:00:00.000Z"
    );
    let facts = json!({"usage.read":json!({"updated_at":i.now-30001,"seven_day":{"used_percentage":55}}).to_string(),"usage.target":{"text":first["snapshot"].to_string(),"mtimeMs":i.now}});
    i.now += 1000;
    let data = gather(&i, &config, &mut |_| facts.clone());
    assert!(data["usageData"]["sevenDay"].is_null());
    assert!(data["snapshot"].is_null());
    i.now += 30000;
    assert!(gather(&i, &config, &mut |_| facts.clone())["snapshot"].is_object());
}

#[test]
fn transcript_reads_follow_visible_elements_and_stdin_fallbacks() {
    let mut i = input();
    i.stdin["context_window"] = json!({"used_percentage":45,"context_window_size":200000});
    for (config, expected) in [
        (
            json!({"elementOrder":["context"],"display":{"showTools":true,"showAgents":true,"modelSource":"auto","showConfigCounts":true}}),
            false,
        ),
        (
            json!({"display":{"showModel":false,"modelSource":"auto","showEffortLevel":true,"showAdvisor":true,"advisorOverride":"Fixed"}}),
            false,
        ),
        (
            json!({"display":{"modelSource":"auto","modelOverride":"Fixed","showEffortLevel":true}}),
            false,
        ),
        (
            json!({"lineLayout":"compact","display":{"showConfigCounts":true}}),
            false,
        ),
        (
            json!({"elementOrder":["context"],"display":{"showCompactions":true}}),
            true,
        ),
        (
            json!({"lineLayout":"compact","elementOrder":["context"],"display":{"showTools":true}}),
            true,
        ),
        (json!({"display":{"showConfigCounts":true}}), true),
        (json!({"display":{"modelSource":"auto"}}), true),
    ] {
        let mut read = false;
        let output = logic::run(i.clone(), &mut |r| match r {
            Request::Read(key) if key == "config" => config.clone(),
            Request::Transcript { .. } | Request::CacheRead(_) => {
                read = true;
                Value::Null
            }
            _ => Value::Null,
        });
        assert!(!output.failed);
        assert_eq!(read, expected, "{config}");
    }
}

fn token_scan(log: &str, cache: &mut Value) -> (Value, usize) {
    let mut read = 0;
    let data = gather(
        &input(),
        &json!({"display":{"showSessionTokens":true}}),
        &mut |r| match r {
            Request::Transcript { offset, limit } => {
                let start = offset as usize;
                let end = (start + limit as usize).min(log.len());
                read += end - start;
                json!({"id":"same","offset":offset,"text":&log[start..end],"next":end,"size":log.len()})
            }
            Request::CacheRead(k) => cache[k].clone(),
            Request::CacheWrite { key, value } => {
                cache[key] = value;
                json!(true)
            }
            _ => Value::Null,
        },
    );
    (data, read)
}

#[test]
fn transcript_rewrite_preserving_tail_and_inode_drops_old_counts() {
    let mut cache = json!({});
    for n in [1, 2] {
        let record = json!({"type":"assistant","message":{"usage":{"input_tokens":n}}});
        let log = format!("{record}\n{}\n", " ".repeat(5000));
        let (data, _) = token_scan(&log, &mut cache);
        assert_eq!(data["transcript"]["sessionTokens"]["inputTokens"], n);
    }
}

#[test]
fn transcript_skips_oversize_records_incrementally_at_page_boundaries() {
    let mut cache = json!({});
    let before = json!({"type":"assistant","message":{"usage":{"input_tokens":23}}});
    let after = json!({"type":"assistant","message":{"usage":{"input_tokens":45}}});
    let log = format!(
        "{before}\n{{\"type\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n{after}\n",
        "x".repeat(24 << 20)
    );
    let mut previous = 0;
    for _ in 0..8 {
        let (data, read) = token_scan(&log, &mut cache);
        assert!(read < 10 << 20, "read {read} bytes in a single refresh");
        let saved = cache["transcript"]["offset"].as_u64().unwrap();
        assert!(saved > previous);
        previous = saved;
        if saved as usize == log.len() {
            assert_eq!(data["transcript"]["sessionTokens"]["inputTokens"], 68);
            return;
        }
    }
    panic!("did not get past oversized record");
}

#[test]
fn ledger_unavailable_suppresses_totals() {
    for read in [json!(false), json!({}), Value::Null] {
        let mut writes = 0;
        let data = gather(
            &input(),
            &json!({"display":{"showDailyCost":true}}),
            &mut |r| match r {
                Request::CacheRead(k) if k == "daily-cost" => read.clone(),
                Request::CacheWrite { key, .. } if key == "daily-cost" => {
                    writes += 1;
                    json!(false)
                }
                _ => Value::Null,
            },
        );
        assert!(data["costTotals"].is_null());
        assert_eq!(writes, usize::from(read.is_null()));
    }
}

fn record(path: &str, tail: &str) -> String {
    format!("worktree {path}\0HEAD {}\0{tail}\0\0", "a1b2c3d4".repeat(5))
}
fn worktrees(list: Value, here: &str) -> Value {
    let config = json!({"gitStatus":{"enabled":true,"showWorktree":"line"}});
    let facts = json!({"git.worktrees":list,"git.toplevel":{"stdout":here}});
    gather(&input(), &config, &mut |_| facts.clone())["worktrees"].take()
}
fn sample() -> Value {
    let list = [
        record("/w/repo", "branch refs/heads/main"),
        record("/w/a/feat", "branch refs/heads/one"),
        record("/w/b/feat", "branch refs/heads/two"),
        record("/w/repo/.claude/worktrees/demo", "branch refs/heads/demo"),
        record("/w/det", "detached"),
        record(
            "/w/gone",
            "branch refs/heads/gone\0prunable gitdir file points to non-existent location",
        ),
        record("/w/lock", "branch refs/heads/x\0locked reason"),
    ];
    json!({"stdout":list.concat()})
}
const MAIN: &str = "/w/repo\n/w/repo/.git\n/w/repo/.git\n";

#[test]
fn worktrees_mark_only_the_current_one() {
    assert_eq!(
        worktrees(sample(), MAIN),
        json!([
            {"name":"repo","branch":"main","current":true},
            {"name":"feat","branch":"one","current":false},
            {"name":"feat","branch":"two","current":false},
            {"name":"demo","branch":"","current":false},
            {"name":"det","branch":"a1b2c3d","current":false},
            {"name":"lock","branch":"x","current":false}
        ])
    );
    let v = worktrees(
        sample(),
        "/w/b/feat\n/w/repo/.git/worktrees/feat1\n/w/repo/.git\n",
    );
    let marked: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["current"] == true)
        .collect();
    assert_eq!(marked, [false, false, true, false, false, false]);
}
#[test]
fn worktrees_never_guess_the_current_one() {
    for here in [
        "",
        "/w/new\n/w/repo/.git/worktrees/old\n/w/repo/.git\n", // 手动移动过
        "/w/b/feat\n/w/repo/.git\n",
        "/w/re\npo\n/w/repo/.git\n/w/repo/.git\n", // 路径含换行
    ] {
        let v = worktrees(sample(), here);
        assert_eq!(v.as_array().unwrap().len(), 6);
        assert!(
            v.as_array().unwrap().iter().all(|e| e["current"] == false),
            "{here:?}"
        );
    }
}
#[test]
fn worktrees_in_submodules_and_bare_repositories() {
    let list = record("/s/.git/modules/m", "branch refs/heads/main")
        + &record("/s/wt", "branch refs/heads/sw");
    let v = worktrees(
        json!({"stdout":list}),
        "/s/lib\n/s/.git/modules/m\n/s/.git/modules/m\n",
    );
    assert_eq!(v[0], json!({"name":"lib","branch":"main","current":true}));
    let list =
        "worktree /w/bare.git\0bare\0\0".to_owned() + &record("/w/x", "branch refs/heads/main");
    let v = worktrees(
        json!({"stdout":list}),
        "/w/x\n/w/bare.git/worktrees/x\n/w/bare.git\n",
    );
    assert_eq!(v, json!([{"name":"x","branch":"main","current":true}]));
}
#[test]
fn worktrees_absent_or_unreadable() {
    let main = record("/w/repo", "branch refs/heads/main");
    let gone = record("/w/gone", "branch refs/heads/g\0prunable x");
    for list in [
        json!({"stdout":""}),
        json!({"stdout":main}),
        json!({"stdout":main.clone() + &gone}),
        json!({"stdout":"garbage\0\0"}),
        json!({"stdout":main.clone() + "garbage\0\0"}),
        json!({"stdout":false}),
        json!({"error":"failed"}),
        json!({"error":"timeout"}),
        Value::Null,
    ] {
        assert!(worktrees(list.clone(), MAIN).is_null(), "{list}");
    }
}
#[test]
fn worktree_names_are_cleaned_and_cut() {
    let (a30, a31) = ("a".repeat(30), "a".repeat(31));
    let list = record("/w/repo", "branch refs/heads/main")
        + &record("/w/\u{1b}[31mred\u{202e}", "branch refs/heads/r")
        + &record(&format!("/w/{a30}"), &format!("branch refs/heads/{a30}"))
        + &record(&format!("/w/x/{a30}"), &format!("branch refs/heads/{a31}"));
    let v = worktrees(json!({"stdout":list}), MAIN);
    let cut = "a".repeat(23) + "…";
    assert_eq!(v[1]["name"], "red");
    assert_eq!((&v[2]["name"], &v[2]["branch"]), (&json!(cut), &json!("")));
    assert_eq!((&v[3]["name"], &v[3]["branch"]), (&json!(cut), &json!(cut)));
}
#[test]
fn worktrees_are_requested_only_for_the_line() {
    for (git, wanted) in [
        (json!({"enabled":true,"showWorktree":"line"}), true),
        (json!({"enabled":true,"showWorktree":true}), false),
        (json!({"enabled":true}), false),
        (json!({"enabled":false,"showWorktree":"line"}), false),
    ] {
        let mut batches = vec![];
        gather(&input(), &json!({"gitStatus":git}), &mut |r| {
            if let Request::Probe(names) = r {
                batches.push(names)
            }
            Value::Null
        });
        for name in ["git.worktrees", "git.toplevel"] {
            assert_eq!(batches[0].iter().any(|n| n == name), wanted, "{git} {name}");
            assert!(batches[1..].iter().flatten().all(|n| n != name));
        }
    }
}
