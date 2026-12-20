//! Incremental JSONL parser. Only complete records contribute to saved statistics.
use crate::metrics::{Ask, clip, label, strval};
use protocol::Request;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as V, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
mod tasks;
use sha2::{Digest, Sha256};
type Items = Map<String, V>;
type Tokens = [u64; 4];
#[derive(Default, Serialize, Deserialize)]
struct State {
    data: Items,
    tools: Items,
    agents: Items,
    skills: Items,
    servers: Items,
    errors: Items,
    todos: Vec<V>,
    task_index: BTreeMap<String, Option<usize>>,
    next: usize,
    open: Items,
    stops: Items,
    usage: BTreeMap<String, Tokens>,
    order: VecDeque<String>,
    turn: BTreeSet<String>,
    settled: Tokens,
    turn_settled: Tokens,
    previous: Option<Tokens>,
    pending: bool,
}
fn add(total: &mut Tokens, u: Tokens) {
    for (x, y) in total.iter_mut().zip(u) {
        *x = x.saturating_add(y)
    }
}
fn tokens(u: Tokens) -> V {
    json!({"inputTokens":u[0],"outputTokens":u[1],"cacheCreationTokens":u[2],"cacheReadTokens":u[3]})
}
fn count(v: &V) -> u64 {
    v.as_f64().unwrap_or_default() as u64
}
fn at(v: &V) -> Option<i64> {
    v.as_i64().or_else(|| {
        chrono::DateTime::parse_from_rfc3339(v.as_str()?)
            .ok()
            .map(|d| d.timestamp_millis())
    })
}
fn blocks(v: &V) -> impl Iterator<Item = &V> {
    v.as_array().into_iter().flatten()
}

impl State {
    fn assistant(&mut self, e: &V, time: Option<i64>) {
        if let Some(t) = time {
            self.data.insert("lastAssistantResponseAt".into(), json!(t));
        }
        if let Some(a) = e["advisorModel"].as_str().filter(|a| !a.is_empty()) {
            self.data
                .insert("advisorModel".into(), json!(clip(a, 64, "")));
        }
        let m = &e["message"];
        let model = label(strval(&m["model"]), 80, "");
        if !model.is_empty() && model != "<synthetic>" {
            self.data.insert("lastAssistantModel".into(), json!(model));
        }
        let raw = &m["usage"];
        let previous = self.previous.take();
        if !raw.is_object() {
            return;
        }
        let u = [
            "input_tokens",
            "output_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]
        .map(|k| count(&raw[k]));
        if self.pending {
            self.turn.clear();
            self.turn_settled = [0; 4];
            self.pending = false
        }
        let context = u[0].saturating_add(u[2]).saturating_add(u[3]);
        if e["isSidechain"] != true && context > 0 {
            self.data.insert("contextTokens".into(), json!(context));
        }
        let id = strval(&m["id"]);
        if id.is_empty() || id.encode_utf16().count() > 128 {
            if previous != Some(u) {
                add(&mut self.settled, u);
                add(&mut self.turn_settled, u)
            }
            self.previous = Some(u);
            return;
        }
        if let Some(old) = self.usage.get_mut(id) {
            for (x, y) in old.iter_mut().zip(u) {
                *x = (*x).max(y)
            }
        } else {
            self.usage.insert(id.into(), u);
            self.order.push_back(id.into())
        }
        self.turn.insert(id.into());
        if self.order.len() > 4096
            && let Some(key) = self.order.pop_front()
            && let Some(old) = self.usage.remove(&key)
        {
            add(&mut self.settled, old);
            if self.turn.remove(&key) {
                add(&mut self.turn_settled, old)
            }
        }
    }
    fn line(&mut self, raw: &str, now: i64) {
        let Ok(e) = serde_json::from_str::<V>(raw) else {
            self.previous = None;
            return;
        };
        let time = at(&e["timestamp"]);
        if let Some(t) = time {
            self.data.entry("sessionStart").or_insert(json!(t));
        }
        let typ = strval(&e["type"]);
        let a = &e["attachment"];
        let c = &e["message"]["content"];
        if typ == "assistant" {
            self.assistant(&e, time)
        } else {
            self.previous = None
        }
        let notification = e["origin"]["kind"] == "task-notification";
        match typ {
            "user" => {
                if !notification
                    && ["isSidechain", "isMeta", "isCompactSummary"]
                        .iter()
                        .all(|k| e[*k] != true)
                    && (c.is_string()
                        || c.is_array() && !blocks(c).any(|b| b["type"] == "tool_result"))
                {
                    self.pending = true
                }
                if let Some(value) = strval(c)
                    .strip_prefix("<local-command-stdout>Set effort level to ")
                    .and_then(|s| {
                        s.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                            .next()
                    })
                    .filter(|s| !s.is_empty())
                {
                    self.data.insert(
                        "ultracodeActive".into(),
                        json!(value.eq_ignore_ascii_case("ultracode")),
                    );
                }
            }
            "attachment"
                if matches!(
                    strval(&a["type"]),
                    "ultra_effort_enter" | "ultra_effort_exit"
                ) =>
            {
                self.data.insert(
                    "ultracodeActive".into(),
                    json!(a["type"] == "ultra_effort_enter"),
                );
            }
            "system" if e["subtype"] == "compact_boundary" && time.is_some() => {
                let n = self
                    .data
                    .get("compactionCount")
                    .map(count)
                    .unwrap_or_default();
                self.data
                    .insert("compactionCount".into(), json!(n.saturating_add(1)));
                self.data.insert(
                    "contextTokens".into(),
                    json!(
                        e["compactMetadata"]["postTokens"]
                            .as_f64()
                            .filter(|x| *x >= 0.)
                            .map(|n| n as u64)
                    ),
                );
            }
            _ => (),
        }
        if let Some(t) = time {
            let notice = match typ {
                "queue-operation" if e["operation"] == "enqueue" => &e["content"],
                "attachment" if a["type"] == "queued_command" => &a["prompt"],
                "user" if notification => c,
                _ => &V::Null,
            };
            if let Some(s) = notice.as_str() {
                self.notice(s, t)
            }
        }
        if matches!(typ, "user" | "assistant") {
            for b in blocks(c) {
                match strval(&b["type"]) {
                    "tool_use" => self.start(b, time.unwrap_or(now)),
                    "tool_result" => self.result(b, &e["toolUseResult"], time.unwrap_or(now)),
                    _ => (),
                }
            }
        }
    }
    fn finish(mut self, d: &V, now: i64, ask: &mut Ask<'_>) -> V {
        for (key, u) in self.usage {
            add(&mut self.settled, u);
            if self.turn.contains(&key) {
                add(&mut self.turn_settled, u)
            }
        }
        let mut data = V::Object(self.data);
        if data["compactionCount"].is_null() {
            data["compactionCount"] = json!(0)
        }
        data["sessionTokens"] = tokens(self.settled);
        data["lastTurnTokens"] = tokens(self.turn_settled);
        data["tools"] = V::Array(
            self.tools
                .values()
                .skip(self.tools.len().saturating_sub(20))
                .cloned()
                .collect(),
        );
        let mut agents: Vec<_> = self
            .agents
            .into_iter()
            .map(|(_, mut a)| {
                if a["background"] == true && a["completedAt"].is_number() {
                    a["endTime"] = a["completedAt"].take()
                }
                if a["endTime"].is_number() {
                    a["status"] = json!("completed")
                }
                if let Some(m) = a.as_object_mut() {
                    m.shift_remove("completedAt");
                }
                a
            })
            .collect();
        if d["showAgents"] == true && d["showAgentEffort"] == true {
            let mut slots = 3;
            for agent in agents
                .iter_mut()
                .rev()
                .filter(|a| a["status"] == "running")
                .take(3)
            {
                effort(agent, ask);
                slots -= 1
            }
            for agent in agents
                .iter_mut()
                .rev()
                .filter(|a| {
                    a["endTime"]
                        .as_i64()
                        .is_some_and(|t| t <= now && now.saturating_sub(t) <= 60000)
                })
                .take(slots.min(2))
            {
                effort(agent, ask)
            }
        }
        data["agents"] = V::Array(agents);
        data["openTasks"] = json!(
            self.open
                .values()
                .map(|v| json!({"kind":v["kind"],"startTime":v["startTime"]}))
                .collect::<Vec<_>>()
        );
        data["todos"] = V::Array(self.todos);
        for (k, map) in [
            ("skills", self.skills),
            ("mcpServers", self.servers),
            ("mcpErrors", self.errors),
        ] {
            data[k] = json!(map.keys().collect::<Vec<_>>())
        }
        data
    }
}
fn effort(a: &mut V, ask: &mut Ask<'_>) {
    let id = strval(&a["agentId"]);
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return;
    }
    let response = ask(Request::Subagent(id.into()));
    if let Some(v) = strval(&response)
        .lines()
        .filter_map(|s| serde_json::from_str::<V>(s).ok())
        .find(|v| v["type"] == "assistant")
        && v["effort"].is_string()
    {
        a["effort"] = v["effort"].clone()
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    id: V,
    offset: u64,
    tail_bytes: u32,
    tail_hash: String,
    head_hash: Option<String>,
    // Once a record exceeds the limit, resume discarding it until the newline.
    #[serde(default)]
    discarding: bool,
    #[serde(skip)]
    tail: String,
    state: State,
}
const CHUNK: u32 = 128 * 1024;
const CHECKPOINT: u64 = 1 << 20;

// Bound cold scans so a long history does not exhaust the sandbox before rendering.
// Dense logs can contain many events even in a small number of bytes.
const SCAN_BYTES: u64 = 4 << 20;
const SCAN_LINES: usize = 12_000;

fn head_hash(id: &V, ask: &mut Ask<'_>) -> Option<String> {
    let page = ask(Request::Transcript {
        offset: 0,
        limit: 4096,
    });
    let text = page["text"].as_str()?;
    (&page["id"] == id && page["offset"] == 0 && !text.is_empty())
        .then(|| format!("{:x}", Sha256::digest(text.as_bytes())))
}

// Recheck the bytes preceding the saved offset, including the terminating newline.
// This also catches truncation followed by regrowth on the same inode.
fn resume(ask: &mut Ask<'_>) -> Option<Cursor> {
    let mut cursor: Cursor =
        serde_json::from_value(ask(Request::CacheRead("transcript".into()))).ok()?;
    if cursor.id.is_null()
        || cursor.tail_bytes > 4096
        || cursor.tail_bytes == 0
        || cursor
            .state
            .agents
            .values()
            .chain(cursor.state.tools.values())
            .chain(cursor.state.open.values())
            .chain(cursor.state.todos.iter())
            .any(|v| !v.is_object())
    {
        return None;
    }
    let offset = cursor.offset.checked_sub(cursor.tail_bytes as u64)?;
    if offset > 0 && cursor.head_hash.as_ref()? != &head_hash(&cursor.id, ask)? {
        return None;
    }
    let answer = ask(Request::Transcript {
        offset,
        limit: cursor.tail_bytes,
    });
    cursor.tail = answer["text"].as_str()?.into();
    (answer["id"] == cursor.id
        && answer["offset"] == offset
        && answer["next"] == cursor.offset
        && (cursor.discarding != cursor.tail.ends_with('\n'))
        && cursor.tail.len() == cursor.tail_bytes as usize
        && cursor.tail_hash == format!("{:x}", Sha256::digest(cursor.tail.as_bytes())))
    .then_some(cursor)
}
fn save(c: &mut Cursor, ask: &mut Ask<'_>) {
    // The cursor must not copy raw transcript text into the cache.
    if c.offset > c.tail.len() as u64 && c.head_hash.is_none() {
        c.head_hash = head_hash(&c.id, ask);
    }
    c.tail_bytes = c.tail.len() as u32;
    c.tail_hash = format!("{:x}", Sha256::digest(c.tail.as_bytes()));
    ask(Request::CacheWrite {
        key: "transcript".into(),
        value: json!(c),
    });
}
fn append_tail(tail: &mut String, line: &str) {
    if line.len() >= 4096 {
        tail.clear()
    }
    tail.push_str(line);
    let mut drop = tail.len().saturating_sub(4096);
    while !tail.is_char_boundary(drop) {
        drop += 1
    }
    tail.drain(..drop);
}
pub(super) fn read(enabled: bool, d: &V, now: i64, ask: &mut Ask<'_>) -> V {
    let empty =
        || json!({"tools":[],"skills":[],"mcpServers":[],"mcpErrors":[],"agents":[],"todos":[]});
    if !enabled {
        return empty();
    }
    let mut c = resume(ask).unwrap_or_else(|| Cursor {
        id: V::Null,
        offset: 0,
        tail: String::new(),
        tail_hash: String::new(),
        head_hash: None,
        discarding: false,
        tail_bytes: 0,
        state: State::default(),
    });
    let start = c.offset;
    let mut lines = 0;
    let mut saved = start;
    let mut offset = saved;
    let mut pending = String::new();
    loop {
        let page = ask(Request::Transcript {
            offset,
            limit: CHUNK,
        });
        let (Some(text), Some(next), Some(size)) = (
            page["text"].as_str(),
            page["next"].as_u64(),
            page["size"].as_u64(),
        ) else {
            if offset == 0 {
                return empty();
            }
            break;
        };
        if page["offset"] != offset
            || next < offset
            || next > size
            || next - offset != text.len() as u64
            || page["id"].is_null()
            || (!c.id.is_null() && page["id"] != c.id)
        {
            return empty();
        }
        c.id = page["id"].clone();
        for part in text.split_inclusive('\n') {
            offset += part.len() as u64;
            let complete = part.ends_with('\n');
            if c.discarding || pending.len() + part.len() > 8 << 20 {
                c.state.previous = None;
                c.tail.clear();
                append_tail(&mut c.tail, part);
                c.discarding = !complete;
                c.offset = offset;
            } else {
                pending.push_str(part);
                if complete {
                    c.state.line(&pending, now);
                    append_tail(&mut c.tail, &pending);
                }
            }
            if !complete {
                // A single valid line may exceed the scan budget. Let the next
                // refresh start at that line, then consume it in one pass.
                if offset - start >= SCAN_BYTES && c.offset > start && offset < size {
                    save(&mut c, ask);
                    return empty();
                }
                continue;
            }
            pending.clear();
            c.offset = offset;
            lines += 1;
            if offset < size && (offset - start >= SCAN_BYTES || lines >= SCAN_LINES) {
                save(&mut c, ask);
                // Never display partial counts or a stale model from the middle of the file.
                return empty();
            }
            if offset - saved >= CHECKPOINT {
                save(&mut c, ask);
                saved = offset
            }
        }
        if next == size || text.is_empty() {
            break;
        }
    }
    if c.offset > saved {
        save(&mut c, ask)
    }
    if !c.discarding && !pending.is_empty() {
        c.state.line(&pending, now)
    }
    c.state.finish(d, now, ask)
}
