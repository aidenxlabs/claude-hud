//! JSON messages shared by the native host and the isolated HUD logic.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub stdin: Value,
    /// Host-supplied time in Unix epoch milliseconds.
    pub now: i64,
    pub columns: Option<usize>,
    pub command: Vec<String>,
    /// Named facts collected and scoped by the host.
    pub facts: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub lines: Vec<String>,
    pub config: Option<Value>,
    pub snapshot: Option<Value>,
    pub failed: bool,
}

/// A request for resources granted by the host for the current invocation.
/// The host validates each resource name, key, and byte range before acting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Request {
    Probe(Vec<String>),
    Read(String),
    Transcript { offset: u64, limit: u32 },
    Subagent(String),
    CacheRead(String),
    CacheWrite { key: String, value: Value },
}

/// A host response uses the variants of the `serde_json::Value` enum.
/// The wire representation is the JSON value itself, so recorded facts can
/// replay responses directly.
pub type Response = Value;

/// A daily-cost read returns null only for a missing ledger, false on
/// failure, or a validated ledger. Legacy ledgers may predate weekly totals.
pub fn valid_ledger(v: &Value) -> bool {
    let amount = |a: &Value| a.as_f64().is_some_and(|n| n >= 0.);
    let timestamp = |t: &Value| t.as_i64().is_some_and(|n| n >= 0);
    v["date"].as_str().is_some_and(|d| {
        d.len() == 8
            && d.bytes().all(|b| b.is_ascii_digit())
            && chrono::NaiveDate::parse_from_str(d, "%Y%m%d").is_ok()
    }) && v["sessions"].as_object().is_some_and(|sessions| {
        sessions.values().all(|s| {
            amount(&s["baseline"])
                && amount(&s["total"])
                && s.get("weekBaseline").is_none_or(amount)
                && s["ts"].as_i64().is_some_and(|n| n > 0)
        })
    }) && v.get("writtenAt").is_none_or(timestamp)
        && v.get("week").is_none_or(|w| {
            timestamp(&w["start"])
                && amount(&w["carry"])
                && w.get("offsetMs").is_none_or(|offset| {
                    offset
                        .as_i64()
                        .is_some_and(|n| (-86_400_000..=86_400_000).contains(&n))
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn golden_names() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../tests/golden/cases.json")).unwrap();
        let names: Vec<&str> = cases
            .iter()
            .map(|case| case["name"].as_str().unwrap())
            .collect();
        let expected: Vec<&str> = include_str!("../../../tests/golden/expected.txt")
            .lines()
            .filter_map(|line| line.strip_prefix("### "))
            .collect();

        assert_eq!(names.len(), 128);
        assert_eq!(names, expected);
    }

    #[test]
    fn input_round_trips_with_ordered_facts() {
        let wire = r#"{"stdin":{"model":"Opus"},"now":1790856000000,"columns":60,"command":["preview"],"facts":{"zeta":null,"alpha":true}}"#;
        let input: Input = serde_json::from_str(wire).unwrap();

        assert_eq!(input.stdin, json!({"model":"Opus"}));
        assert_eq!(input.now, 1_790_856_000_000);
        assert_eq!(input.columns, Some(60));
        assert_eq!(input.command, ["preview"]);
        assert_eq!(serde_json::to_string(&input).unwrap(), wire);
    }

    #[test]
    fn output_round_trips_with_optional_updates() {
        let wire = json!({
            "lines": ["\u{1b}[0mStatus"],
            "config": null,
            "snapshot": {"elapsed": 12},
            "failed": false
        });
        let output: Output = serde_json::from_value(wire.clone()).unwrap();

        assert_eq!(output.lines, ["\u{1b}[0mStatus"]);
        assert_eq!(output.config, None);
        assert_eq!(output.snapshot, Some(json!({"elapsed":12})));
        assert!(!output.failed);
        assert_eq!(serde_json::to_value(output).unwrap(), wire);
    }

    #[test]
    fn resource_requests_round_trip() {
        let requests = [
            (
                Request::Probe(vec!["git".into(), "memory".into()]),
                json!({"type":"probe","data":["git","memory"]}),
            ),
            (
                Request::Read("config".into()),
                json!({"type":"read","data":"config"}),
            ),
            (
                Request::Transcript {
                    offset: 256,
                    limit: 64,
                },
                json!({"type":"transcript","data":{"offset":256,"limit":64}}),
            ),
            (
                Request::Subagent("a1".into()),
                json!({"type":"subagent","data":"a1"}),
            ),
            (
                Request::CacheRead("cost".into()),
                json!({"type":"cache_read","data":"cost"}),
            ),
            (
                Request::CacheWrite {
                    key: "cost".into(),
                    value: json!({"total":0.5}),
                },
                json!({"type":"cache_write","data":{"key":"cost","value":{"total":0.5}}}),
            ),
        ];
        for (request, wire) in requests {
            assert_eq!(serde_json::to_value(&request).unwrap(), wire);
            assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
        }
    }

    #[test]
    fn resource_responses_use_direct_json_values() {
        let responses: [(Response, &str); 6] = [
            (Value::Null, "null"),
            (Value::Bool(true), "true"),
            (Value::Number(64.into()), "64"),
            (Value::String("main".into()), r#""main""#),
            (json!(["line", null]), r#"["line",null]"#),
            (
                json!({"git":{"branch":"main"},"memory":null}),
                r#"{"git":{"branch":"main"},"memory":null}"#,
            ),
        ];
        for (response, wire) in responses {
            assert_eq!(serde_json::to_string(&response).unwrap(), wire);
            assert_eq!(serde_json::from_str::<Response>(wire).unwrap(), response);
        }
    }

    #[test]
    fn unknown_request_is_rejected() {
        let wire = json!({"type":"unknown","data":"config"});
        assert!(serde_json::from_value::<Request>(wire).is_err());
    }
}
