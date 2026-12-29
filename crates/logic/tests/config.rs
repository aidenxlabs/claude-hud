use logic::config::*;
use serde_json::json;

#[test]
fn config_roundtrip() {
    let cfg = normalize(&json!({}));
    assert!(keys().len() > 100);
    for item in keys() {
        let v = get(&cfg, &item.key).unwrap();
        assert_eq!(v, &item.default);
        assert!(check(&item.key, v).is_ok(), "{}", item.key);
        assert!(!item.description.is_empty());
    }
    assert!(problems(&cfg).is_empty());
    assert_eq!(normalize(&cfg), cfg);
}

#[test]
fn values_and_legacy() {
    let v = normalize(
        &json!({"layout":"separators","language":"zzz","maxWidth":20000,
 "display":{"mergeGroups":[["project","context"],["usage","project"],["tools","agents"]],"showCost":1,"usageThreshold":120,"modelOverride":"\u{1b}[0mX"},
 "gitStatus":{"protectedBranches":[" main ","main","\r","x"]},"colors":{"model":"#fff","git":0,"barEmpty":"x\u{200d}"}}),
    );
    assert_eq!(v["lineLayout"], "compact");
    assert_eq!(v["showSeparators"], true);
    assert_eq!(v["maxWidth"], 1000);
    assert_eq!(v["display"]["usageThreshold"], 100);
    assert_eq!(v["display"]["modelOverride"], "X");
    assert_eq!(v["display"]["showCost"], false);
    assert_eq!(v["colors"]["model"], "cyan");
    assert_eq!(v["colors"]["git"], 0);
    assert_eq!(v["colors"]["barEmpty"], "░");
    assert_eq!(v["gitStatus"]["protectedBranches"], json!(["main", "x"]));
    assert_eq!(
        v["display"]["mergeGroups"],
        json!([["project", "context"], ["tools", "agents"]])
    );
}

#[test]
fn worktree_modes() {
    for v in [json!(false), json!(true), json!("line")] {
        assert!(check("gitStatus.showWorktree", &v).is_ok());
        assert_eq!(
            normalize(&json!({"gitStatus":{"showWorktree":v}}))["gitStatus"]["showWorktree"],
            v
        );
    }
    assert_eq!(
        normalize(&json!({"gitStatus":{"showWorktree":"row"}}))["gitStatus"]["showWorktree"],
        false
    );
    for v in [json!("row"), json!(1), json!(null)] {
        assert_eq!(
            check("gitStatus.showWorktree", &v).unwrap_err(),
            r#"gitStatus.showWorktree must be true | false | "line""#
        );
    }
}
