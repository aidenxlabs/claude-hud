use chrono::Offset;
use host::{Resources, execute, storage, terminal};
use protocol::Input;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    io::Cursor,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

struct Pipe(Cursor<Vec<u8>>, bool);
impl std::io::Read for Pipe {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(b)?;
        if n == 0 && self.1 {
            thread::sleep(Duration::from_secs(2));
        }
        Ok(n)
    }
}
#[test]
fn corpus() {
    let codes = Regex::new(r"\x1b(?:\[[0-9;]*m|\]8;;([^\x07\x1b]*)\x1b\\)").unwrap();
    let mut count = 0;
    let mut failures = vec![];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
    for path in fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|d| d.path())
        .filter(|p| p.extension().is_some_and(|s| s == "json"))
    {
        let case: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        if case.get("platform").is_some_and(|v| v != host::platform()) {
            continue;
        }
        count += 1;
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        let dir = home.join(".claude");
        let cwd = case["stdin"]["cwd"]
            .as_str()
            .or_else(|| case["stdin"]["workspace"]["current_dir"].as_str());
        let project = home.join(
            cwd.and_then(|s| {
                s.rsplit(['/', '\\'])
                    .find(|s| !s.is_empty() && *s != "." && *s != "..")
            })
            .unwrap_or("project"),
        );
        fs::create_dir_all(&project).unwrap();
        if let Some(config) = case.get("config") {
            let d = storage::hud(&dir);
            fs::create_dir_all(&d).unwrap();
            storage::save(&d.join("config.json"), config).unwrap();
        }
        let stdin = case["stdin"].clone();
        let data = if let Some(s) = stdin.as_str() {
            s.to_owned()
        } else if let Some(s) = cwd {
            stdin.to_string().replace(
                json!(s).to_string().trim_matches('"'),
                json!(project).to_string().trim_matches('"'),
            )
        } else {
            let mut data = stdin;
            data["cwd"] = json!(project);
            data.to_string()
        };
        let start = Instant::now();
        let now = case["now"]
            .as_str()
            .map(|s| {
                chrono::DateTime::parse_from_rfc3339(s)
                    .unwrap()
                    .timestamp_millis()
            })
            .unwrap_or_else(host::now);
        let tz = case["tz"].as_str().unwrap_or("UTC");
        let tz = tz.strip_prefix(':').unwrap_or(tz);
        let offset = tz
            .parse::<chrono_tz::Tz>()
            .ok()
            .and_then(|zone| {
                chrono::DateTime::from_timestamp_millis(now)
                    .map(|stamp| stamp.with_timezone(&zone).offset().fix().local_minus_utc())
            })
            .map(i64::from)
            .or_else(|| {
                case["timezoneOffset"]
                    .as_i64()
                    .filter(|n| (-86400..=86400).contains(n))
            })
            .unwrap_or(0);
        let input = Input {
            stdin: host::input_stream(Pipe(
                Cursor::new(data.into_bytes()),
                case["stdinOpen"] == true,
            )),
            now,
            columns: case["columns"].as_u64().map(|n| n as usize),
            command: vec![],
            facts: json!({"platform":host::platform(),"env":{"HOME":home,"LANG":"en_US.UTF-8","TZ":tz},"tz":tz,"timezoneOffset":offset}),
        };
        let mut res = Resources::new(&dir, &input, &[]);
        res.replay = Some(case["facts"].clone());
        let out = execute(&input, &mut res).unwrap();
        let elapsed = start.elapsed().as_millis();
        let filtered = out
            .lines
            .iter()
            .map(|s| terminal::filter(s, &input.stdin))
            .collect::<Vec<_>>();
        let visible = codes.replace_all(&filtered.join("\n"), "").into_owned();
        let expectations = case["expect"].as_array().unwrap();
        assert!(!expectations.is_empty());
        for word in expectations.iter().map(|w| w.as_str().unwrap()) {
            let ok = match word {
                "exit 0" => !out.failed,
                "only safe escapes" => filtered == out.lines,
                "no line wider than columns" => {
                    visible.lines().all(|s| s.width() <= input.columns.unwrap())
                }
                "no lone surrogate" => !visible.contains('\u{fffd}'),
                "every line closes its OSC 8 link" => filtered.iter().all(|s| {
                    codes
                        .captures_iter(s)
                        .filter_map(|c| c.get(1))
                        .last()
                        .is_none_or(|m| m.as_str().is_empty())
                }),
                _ if word.starts_with("contains ") => visible.contains(&word[9..]),
                _ if word.starts_with("lacks ") => !visible.contains(&word[6..]),
                _ if word.starts_with("finishes within ") => {
                    elapsed <= word[16..].trim_end_matches("ms").parse().unwrap()
                }
                _ if word.starts_with("at most ") => {
                    out.lines.len() <= word[8..].trim_end_matches(" lines").parse().unwrap()
                }
                _ => panic!("unknown expectation {word}"),
            };
            if !ok {
                failures.push(format!("{path:?} {word}: {visible}"));
            }
        }
    }
    assert!(count >= 25);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
