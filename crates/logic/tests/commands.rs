use logic::run;
use protocol::{Input, Output, Request};
use serde_json::{Value, json};
fn command(args: &[&str]) -> Output {
    let input = Input {
        stdin: json!({"session_name":"sensitive","model":{"display_name":"Opus"},"context_window":{"used_percentage":91}}),
        now: 10000,
        columns: Some(90),
        command: args.iter().map(|s| s.to_string()).collect(),
        facts: json!({"runtime":{"path":"/new","version":"2"},"heartbeat":{"runtime":"1","path":"/old","at":1000,"outcome":"ok"},"tz":"Asia/Shanghai","platform":"darwin","timezoneOffset":28800}),
    };
    let mut ask = |req| match req {
        Request::Read(k) if k == "settings" => {
            json!([{"scope":"local","statusLine":{"command":"claude-hud --token=hunter2"},"disableAllHooks":false},{"scope":"user","disableAllHooks":true}])
        }
        Request::Read(k) if k == "config" => json!({"display":{"customLine":"private"}}),
        Request::Read(k) if k == "override" => Value::Null,
        _ if args[0] == "preview" && args.contains(&"--last") => Value::Null,
        _ => panic!("unexpected resource: {req:?}"),
    };
    run(input, &mut ask)
}
#[test]
fn stale_success() {
    let out = command(&["doctor"]).lines.join("\n");
    assert!(out.contains("another HUD version") && out.contains("[REDACTED]"));
    assert!(!out.contains("hunter2") && !out.contains("disableAllHooks"));
}
#[test]
fn report_is_scrubbed_and_isolated() {
    let out = command(&["report", "--expect", "contains 91%"])
        .lines
        .join("\n");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["case"]["tz"], "Asia/Shanghai");
    assert_eq!(v["case"]["timezoneOffset"], 28800);
    assert_eq!(v["case"]["now"], "1970-01-01T00:00:01.000Z");
    assert!(!out.contains("private") && !out.contains("sensitive"));
    assert!(v["actual"].to_string().contains("91%"));
    assert!(command(&["report", "--expect", "anything"]).failed);
}
#[test]
fn preview_replays_without_editing() {
    let out = command(&["preview", "--last", "--set", "language=zh"]);
    assert!(!out.failed && out.config.is_none() && out.snapshot.is_none());
    let s = out.lines.join("\n");
    assert!(s.contains("91%") && s.contains("上下文") && !s.contains('\x1b'));
    assert!(command(&["preview", "--width", "9"]).failed);
    assert!(command(&["preview"]).lines.join("\n").contains("45%"));
}
#[test]
fn preview_applies_every_pair_after_one_set() {
    let out = command(&[
        "preview",
        "--set",
        "language=zh",
        "display.contextValue=remaining",
        "--last",
    ]);
    let s = out.lines.join("\n");
    assert!(s.contains("上下文"), "{s}");
    assert!(s.contains(" 9%") && !s.contains("91%"), "{s}");
}
#[test]
fn preview_rejects_a_bad_later_pair() {
    let out = command(&["preview", "--set", "language=zh", "display.nope=1"]);
    assert!(out.failed, "{:?}", out.lines);
}
#[test]
fn report_keeps_an_unquoted_note() {
    let out = command(&["report", "--note", "bar", "looks", "wrong"]);
    let v: Value = serde_json::from_str(&out.lines.join("\n")).unwrap();
    assert_eq!(v["case"]["note"], "bar looks wrong");
}
#[test]
fn first_twenty_distinct_names() {
    let names = (0..8000).map(|n| format!("{n}")).collect::<Vec<_>>();
    let v = logic::config::normalize(&json!({"gitStatus":{"protectedBranches":names}}));
    let a = v["gitStatus"]["protectedBranches"].as_array().unwrap();
    assert_eq!(a.len(), 20);
    assert_eq!(a[19], "19");
}
