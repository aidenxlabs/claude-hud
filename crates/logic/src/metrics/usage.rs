use super::*;
use chrono::{DateTime, SecondsFormat};
fn date(v: &V, external: bool) -> Option<i64> {
    if let Some(n) = v.as_f64().filter(|n| *n > 0.) {
        let ms = if external && n > 1e12 { n } else { n * 1000. };
        return DateTime::from_timestamp_millis(ms as i64).map(|t| t.timestamp_millis());
    }
    if !external {
        return None;
    }
    DateTime::parse_from_rfc3339(v.as_str()?.trim())
        .ok()
        .map(|t| t.timestamp_millis())
}
fn pct(v: &V) -> Option<u8> {
    v.as_f64().map(|n| n.clamp(0., 100.).round() as u8)
}
fn windows(v: &V, external: bool) -> V {
    let mut data = json!({});
    for (src, key) in [("five_hour", "fiveHour"), ("seven_day", "sevenDay")] {
        let raw = &v[src]["resets_at"];
        let at = date(raw, external);
        if external && !raw.is_null() && at.is_none() {
            return V::Null;
        }
        data[key] = json!(pct(&v[src]["used_percentage"]));
        data[format!("{key}ResetAt")] = json!(at);
    }
    if external {
        let balance = label(strval(&v["balance_label"]), 50, "...");
        if !balance.is_empty() {
            data["balanceLabel"] = json!(balance)
        }
        let scoped:Vec<_>=v["model_scoped"].as_array().into_iter().flatten().filter_map(|entry|{
let label=label(strval(&entry["display_name"]),64,"");
let raw=entry.get("utilization")?;
let percent=pct(raw);
if label.is_empty()||(!raw.is_null()&&percent.is_none()){return None}
let at=&entry["resets_at"];
Some(json!({"label":label,"percent":percent,"resetAt":at.is_string().then(||date(at,true)).flatten()}))
}).take(8).collect();
        if !scoped.is_empty() {
            data["scopedWindows"] = V::Array(scoped)
        }
    }
    if ["fiveHour", "sevenDay", "balanceLabel", "scopedWindows"]
        .iter()
        .all(|k| data[*k].is_null())
    {
        V::Null
    } else {
        data
    }
}
pub(super) fn native(v: &V) -> V {
    windows(v, false)
}
pub(super) fn resolve(mut native: V, text: &V, d: &V, now: i64) -> V {
    if strval(&d["externalUsagePath"]).is_empty() {
        return native;
    }
    let Ok(v) = serde_json::from_str::<V>(strval(text)) else {
        return native;
    };
    let Some(at) = date(&v["updated_at"], true) else {
        return native;
    };
    if now.saturating_sub(at) > d["externalUsageFreshnessMs"].as_i64().unwrap_or_default() {
        return native;
    }
    let other = windows(&v, true);
    if native.is_null() {
        return other;
    }
    for k in ["balanceLabel", "scopedWindows"] {
        if !other[k].is_null() {
            native[k] = other[k].clone()
        }
    }
    if native["sevenDay"].is_null() && !other["sevenDay"].is_null() {
        native["sevenDay"] = other["sevenDay"].clone();
        native["sevenDayResetAt"] = other["sevenDayResetAt"].clone();
    }
    native
}
fn iso(ms: i64) -> Option<String> {
    Some(DateTime::from_timestamp_millis(ms)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}
pub(super) fn snapshot(target: &V, native: &V, now: i64) -> Option<V> {
    target.as_object()?;
    let window = |k: &str| json!({"used_percentage":native[k],"resets_at":native[format!("{k}ResetAt")].as_i64().and_then(iso)});
    let next = json!({"updated_at":iso(now)?,"five_hour":window("fiveHour"),"seven_day":window("sevenDay")});
    if target["mtimeMs"]
        .as_f64()
        .is_some_and(|n| now as f64 - n <= 30000.)
        && let Ok(mut prev) = serde_json::from_str::<V>(strval(&target["text"]))
        && let Some(obj) = prev.as_object_mut()
    {
        obj.shift_remove("updated_at");
        if obj.len() == 2
            && prev["five_hour"] == next["five_hour"]
            && prev["seven_day"] == next["seven_day"]
        {
            return None;
        }
    }
    Some(next)
}
