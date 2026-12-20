use super::*;
use chrono::{DateTime, Datelike};
use serde::Serialize;
use std::collections::BTreeMap;

fn amount(v: &V) -> Option<f64> {
    v.as_f64().filter(|x| *x >= 0.)
}
pub(super) fn speed(s: &V, ask: &mut Ask<'_>) -> Option<f64> {
    if strval(&s["transcript_path"]).trim().is_empty() {
        return None;
    }
    let usage = &s["context_window"]["current_usage"];
    let output = amount(&usage["output_tokens"])?;
    let api = amount(&s["cost"]["total_api_duration_ms"])?;
    let key = [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ]
    .map(|k| usage[k].as_f64().map(|n| n.to_string()).unwrap_or_default())
    .join(":");
    let prev = ask(Request::CacheRead("speed".into()));
    let mut speed = None;
    if let Some(old) = amount(&prev["apiDurationMs"])
        && api >= old
        && prev["usageKey"].is_string()
        && (prev["speed"].is_null() || amount(&prev["speed"]).is_some())
    {
        speed = amount(&prev["speed"]);
        if api == old {
            return speed;
        }
        if output > 0. && api - old >= 500. && prev["usageKey"] != key {
            speed = Some(output / ((api - old) / 1000.))
        }
    }
    ask(Request::CacheWrite {
        key: "speed".into(),
        value: json!({"apiDurationMs":api,"usageKey":key,"speed":speed}),
    });
    speed
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    baseline: f64,
    week_baseline: f64,
    total: f64,
    ts: i64,
}
impl Session {
    fn parse(v: &V) -> Option<Self> {
        let baseline = amount(&v["baseline"])?;
        Some(Self {
            baseline,
            week_baseline: amount(&v["weekBaseline"]).unwrap_or(baseline),
            total: amount(&v["total"])?,
            ts: v["ts"].as_i64().filter(|ts| *ts > 0)?,
        })
    }
    fn week(&self) -> f64 {
        (self.total - self.week_baseline).max(0.)
    }
}
const DAY: i64 = 86_400_000;
const DAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];

pub(super) fn totals(input: &Input, d: &V, reset: Option<i64>, ask: &mut Ask<'_>) -> Option<V> {
    let now = input.now;
    let offset = input.facts["timezoneOffset"]
        .as_i64()
        .unwrap_or(0)
        .clamp(-86400, 86400)
        * 1000;
    let local = now.checked_add(offset)?;
    let date = DateTime::from_timestamp_millis(local)?;
    let today = date.format("%Y%m%d").to_string();
    let old = ask(Request::CacheRead("daily-cost".into()));
    if !old.is_null() && !protocol::valid_ledger(&old) {
        return None;
    }
    // Compare calendar boundaries in local time. The current UTC offset may
    // differ from the one that applied when this week started.
    let mut start_offset = old["week"]["offsetMs"]
        .as_i64()
        .filter(|v| (-DAY..=DAY).contains(v))
        .unwrap_or(offset);
    let window = if let Some(day) = DAYS.iter().position(|s| d["weeklyCostPeriod"] == *s) {
        let days = (date.weekday().num_days_from_sunday() as i64 - day as i64).rem_euclid(7);
        Some(local.div_euclid(DAY) * DAY - start_offset - days * DAY)
    } else {
        reset.map(|t| t.saturating_sub(7 * DAY))
    };
    let key = strval(&old["date"]);
    let mut changed = key != today;
    let mut start = old["week"]["start"]
        .as_i64()
        .unwrap_or(if old.is_null() { now } else { 0 });
    let mut carry = amount(&old["week"]["carry"]).unwrap_or(0.);
    let mut sessions = BTreeMap::new();
    if let Some(map) = old["sessions"].as_object() {
        for (id, v) in map {
            let mut session = Session::parse(v)?;
            if now.saturating_sub(session.ts) > DAY {
                carry += session.week();
                changed = true;
                continue;
            }
            if key != today {
                session.baseline = session.total
            }
            sessions.insert(id.as_str(), session);
        }
    }
    if window.is_some_and(|t| t > start) {
        for s in sessions.values_mut() {
            s.week_baseline = s.total
        }
        start = now;
        start_offset = offset;
        carry = 0.;
        changed = true;
    }
    let stdin = &input.stdin;
    let id = strval(&stdin["session_id"]).trim();
    let model = strval(&stdin["model"]["id"]).to_ascii_lowercase();
    let routed = model.contains('@') || model.contains("anthropic.claude-");
    if !id.is_empty()
        && let Some(total) = amount(&stdin["cost"]["total_cost_usd"])
        && (!routed || (d["showRoutedCost"] == true && total > 0.))
    {
        if let Some(s) = sessions.get_mut(id) {
            changed |= total > s.total;
            s.total = s.total.max(total);
            s.ts = now;
        } else {
            sessions.insert(
                id,
                Session {
                    baseline: total,
                    week_baseline: total,
                    total,
                    ts: now,
                },
            );
            changed = true
        }
    }
    if sessions.is_empty() && carry == 0. {
        return None;
    }
    if changed
        || old["writtenAt"]
            .as_i64()
            .is_none_or(|t| now.saturating_sub(t) > 30000)
    {
        let saved = ask(Request::CacheWrite {
            key: "daily-cost".into(),
            value: json!({"date":today,"sessions":sessions,"week":{"start":start,"offsetMs":start_offset,"carry":carry},"writtenAt":now}),
        });
        if saved != true {
            return None;
        }
    }
    let daily = sessions
        .values()
        .map(|s| (s.total - s.baseline).max(0.))
        .sum::<f64>();
    let weekly = window.map(|_| carry + sessions.values().map(Session::week).sum::<f64>());
    Some(json!({"todayUsd":daily,"weekUsd":weekly}))
}
