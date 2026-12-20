use crate::render::clean;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    pub key: String,
    pub default: Value,
    pub accepts: String,
    pub free_text: bool,
    pub description: String,
    rule: String,
    #[serde(default)]
    choices: Vec<Value>,
}

pub fn keys() -> &'static [Key] {
    static KEYS: LazyLock<Vec<Key>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("schema.json")).expect("bundled schema")
    });
    &KEYS
}
pub fn entry(name: &str) -> Option<&'static Key> {
    keys().iter().find(|e| e.key == name)
}
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |node, k| node.get(k))
}
pub fn set(target: &mut Value, key: &str, value: Value) {
    let mut at = target;
    for k in key.split('.') {
        if !at.is_object() {
            *at = json!({});
        }
        at = &mut at[k];
    }
    *at = value;
}
pub fn merge(mut base: Value, patch: &Value) -> Value {
    if let (Some(to), Some(from)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in from {
            let old = to.entry(k).or_insert(Value::Null);
            *old = merge(old.take(), v);
        }
        base
    } else {
        patch.clone()
    }
}
fn migrate(mut raw: Value) -> Value {
    if raw.get("lineLayout").is_none()
        && let Some(layout) = raw.as_object_mut().and_then(|m| m.remove("layout"))
    {
        if let Some(s) = layout.as_str() {
            raw["lineLayout"] = json!("compact");
            raw["showSeparators"] = json!(s == "separators");
        } else {
            for (k, ok) in [
                ("lineLayout", layout["lineLayout"].is_string()),
                ("showSeparators", layout["showSeparators"].is_boolean()),
                (
                    "pathLevels",
                    layout["pathLevels"].is_number() || layout["pathLevels"] == "full",
                ),
            ] {
                if ok {
                    raw[k] = layout[k].clone();
                }
            }
        }
    }
    raw
}
fn clip(s: &str, n: usize) -> String {
    let mut left = n;
    s.graphemes(true)
        .take_while(|g| match left.checked_sub(g.encode_utf16().count()) {
            Some(rem) => {
                left = rem;
                true
            }
            None => false,
        })
        .collect()
}
fn unique(items: impl Iterator<Item = Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for v in items {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < i64::MAX as f64 {
        json!(n as i64)
    } else {
        json!(n)
    }
}
impl Key {
    fn parse(&self, v: &Value) -> Option<Value> {
        let n = || v.as_f64();
        let choices = &self.choices;
        Some(match self.rule.as_str() {
            "boolean" if v.is_boolean() => v.clone(),
            "oneOf" if choices.contains(v) => v.clone(),
            "width" if v.is_null() || n()? <= 0.0 => Value::Null,
            "width" => number(n()?.floor().min(1000.0)),
            "window" if v.is_null() => Value::Null,
            "window" if n()? > 0.0 && n()?.fract() == 0.0 => v.clone(),
            "floorAtLeastZero" => number(n()?.floor().max(0.0)),
            "count" if n()? >= 0.0 && n()?.fract() == 0.0 => v.clone(),
            "clamp" => number(n()?.clamp(0.0, 100.0)),
            "usagePath" => json!(v.as_str()?.trim()),
            "text40" | "text80" => json!(clip(
                &clean(v.as_str()?),
                if self.rule == "text40" { 40 } else { 80 }
            )),
            "names" => {
                let a = unique(
                    v.as_array()?
                        .iter()
                        .filter(|s| choices.contains(s))
                        .cloned(),
                );
                if a.is_empty() && self.key == "elementOrder" {
                    return None;
                }
                Value::Array(a)
            }
            "branchNames" => {
                let mut a = Vec::new();
                for name in v.as_array()?.iter().filter_map(Value::as_str) {
                    let name = clip(clean(name).trim(), 100);
                    if !name.is_empty() && !a.iter().any(|v: &Value| v == &name) {
                        a.push(Value::String(name));
                    }
                    if a.len() == 20 {
                        break;
                    }
                }
                Value::Array(a)
            }
            "mergeGroups" => {
                let groups = v.as_array()?;
                let mut used: Vec<Value> = Vec::new();
                let mut out = Vec::new();
                for g in groups.iter().filter_map(Value::as_array) {
                    let a = unique(
                        g.iter()
                            .filter(|s| choices.contains(s) && !used.contains(s))
                            .cloned(),
                    );
                    if a.len() > 1 {
                        used.extend_from_slice(&a);
                        out.push(Value::Array(a));
                    }
                }
                if out.is_empty() && !groups.is_empty() {
                    return None;
                }
                Value::Array(out)
            }
            "color"
                if choices.contains(v)
                    || v.as_u64().is_some_and(|n| n <= 255)
                    || v.as_str().is_some_and(|s| {
                        s.len() == 7
                            && s.starts_with('#')
                            && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
                    }) =>
            {
                v.clone()
            }
            "barChar" => {
                static INVISIBLE: LazyLock<regex::Regex> = LazyLock::new(|| {
                    regex::Regex::new(r"[\p{Cc}\p{Cf}\p{Variation_Selector}\p{Zl}\p{Zp}\p{Cn}]")
                        .unwrap()
                });
                let s = v.as_str()?;
                if s.graphemes(true).count() != 1 || INVISIBLE.is_match(s) {
                    return None;
                }
                v.clone()
            }
            _ => return None,
        })
    }
}
pub fn check(k: &str, v: &Value) -> Result<(), String> {
    let e = entry(k).ok_or_else(|| format!("{k} is not a config key"))?;
    let parsed = e.parse(v);
    if parsed.as_ref() == Some(v)
        || e.rule == "usagePath" && v.is_string()
        || (v.is_number() && parsed.as_ref().and_then(Value::as_f64) == v.as_f64())
    {
        Ok(())
    } else {
        Err(format!("{k} must be {}", e.accepts))
    }
}
pub fn normalize(raw: &Value) -> Value {
    let raw = migrate(raw.clone());
    let mut out = json!({});
    for k in keys() {
        let value = get(&raw, &k.key)
            .and_then(|v| k.parse(v))
            .unwrap_or_else(|| k.default.clone());
        set(&mut out, &k.key, value);
    }
    out
}
pub fn problems(raw: &Value) -> Vec<String> {
    let mut errs = vec![];
    if let Some(obj) = migrate(raw.clone()).as_object() {
        for (k, v) in obj {
            if entry(k).is_some() {
                if let Err(e) = check(k, v) {
                    errs.push(e);
                }
            } else if matches!(k.as_str(), "gitStatus" | "jjStatus" | "display" | "colors") {
                if let Some(section) = v.as_object() {
                    for (sub, value) in section {
                        let path = format!("{k}.{sub}");
                        if entry(&path).is_some()
                            && let Err(e) = check(&path, value)
                        {
                            errs.push(e);
                        }
                    }
                } else {
                    errs.push(format!("{k} must be an object"));
                }
            }
        }
    }
    errs
}
pub fn bounded(v: &Value, depth: usize) -> bool {
    depth <= 8
        && match v {
            Value::Array(a) => a.iter().all(|i| bounded(i, depth + 1)),
            Value::Object(m) => m.iter().all(|(k, v)| {
                !matches!(k.as_str(), "__proto__" | "constructor" | "prototype")
                    && bounded(v, depth + 1)
            }),
            _ => true,
        }
}
pub struct Loaded {
    pub base: Value,
    pub overlay: Value,
    pub config: Value,
    pub problems: Vec<String>,
    pub unreadable: Option<String>,
}
impl Loaded {
    pub fn new(base: Value, overlay: Value) -> Self {
        let mut issues = vec![];
        let mut load = |name: &str, v: Value| {
            if v.is_null() {
                return (json!({}), None);
            }
            if v.is_object() && bounded(&v, 0) {
                issues.extend(problems(&v).into_iter().map(|e| format!("{name}: {e}")));
                return (v, None);
            }
            let msg = format!(
                "{name} {}",
                v.as_str()
                    .unwrap_or("is not a JSON object (or nests too deep, or uses __proto__)")
            );
            issues.push(msg.clone());
            (json!({}), Some(msg))
        };
        let (base, unreadable) = load("config.json", base);
        let (overlay, _) = load("claude-hud.json", overlay);
        let config = normalize(&merge(base.clone(), &overlay));
        Self {
            base,
            overlay,
            config,
            problems: issues,
            unreadable,
        }
    }
}
