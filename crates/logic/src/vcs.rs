use super::metrics::{Ask, label, strval};
use protocol::Request;
use serde_json::{Value as V, json};
use std::collections::BTreeMap;

fn probe(ask: &mut Ask<'_>, key: &str) -> V {
    ask(Request::Probe(vec![key.into()]))
        .get_mut(key)
        .map(V::take)
        .unwrap_or_default()
}

fn jj(raw: &str) -> Option<V> {
    let raw = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    let fields: Vec<_> = raw.split('\x1f').collect();
    let [change, list, dirty, conflict] = fields.as_slice() else {
        return None;
    };
    if raw.contains(['\r', '\n'])
        || !matches!(*dirty, "0" | "1")
        || !matches!(*conflict, "0" | "1")
        || label(change, 64, "").is_empty()
    {
        return None;
    }
    let first = if list.is_empty() {
        change
    } else {
        if list.split('\x1e').any(str::is_empty) {
            return None;
        }
        list.split('\x1e').next()?
    };
    let branch = label(first, 64, "");
    (!branch.is_empty()).then(||json!({"branch":branch,"isDirty":*dirty=="1","ahead":0,"behind":0,"vcs":"jj","conflict":*conflict=="1"}))
}

fn github(repo: &V, branch: &str) -> Option<String> {
    let owner = repo["owner"].as_str()?;
    let name = repo["name"].as_str()?;
    if repo["host"] != "github.com"
        || [owner, name].iter().any(|s| {
            s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
    {
        return None;
    }
    let base = format!("https://github.com/{owner}/{name}");
    if let Some(sha) = branch.strip_prefix("detached:").filter(|s| hex(s)) {
        return Some(format!("{base}/commit/{sha}"));
    }
    let mut url = format!("{base}/tree/");
    for b in branch.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.!~*'()".contains(&b) {
            url.push(b as char)
        } else {
            url.push_str(&format!("%{b:02X}"))
        }
    }
    Some(url)
}
fn hex(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn numstat(raw: &str, files: &mut [V]) -> V {
    let mut records = raw.split('\0');
    let mut map = BTreeMap::new();
    while let Some(rec) = records.next() {
        let Some((added, rest)) = rec.split_once('\t') else {
            continue;
        };
        let Some((deleted, path)) = rest.split_once('\t') else {
            continue;
        };
        let path = if path.is_empty() {
            records.nth(1).unwrap_or_default()
        } else {
            path
        };
        if let (Ok(a), Ok(d)) = (added.parse::<u32>(), deleted.parse::<u32>()) {
            map.insert(path, (a, d));
        }
    }
    for f in files {
        if let Some((a, d)) = map.get(strval(&f["fullPath"])) {
            f["lineDiff"] = json!({"added":a,"deleted":d})
        }
    }
    let (a, d) = map
        .values()
        .fold((0u64, 0u64), |(a, d), &(x, y)| (a + x as u64, d + y as u64));
    json!({"added":a,"deleted":d})
}

// `here` holds the session's root, git directory and common git directory.
// Without a certain match no entry is current.
pub(super) fn worktrees(list: &V, here: &V) -> V {
    let here: Vec<_> = strval(&here["stdout"]).lines().collect();
    let (root, in_main) = match here.as_slice() {
        [root, dir, common] => (Some(*root), dir == common),
        _ => (None, false),
    };
    let mut entries = vec![];
    let (mut linked, mut marked) = (false, false);
    let records = strval(&list["stdout"]).split_terminator("\0\0");
    for (i, record) in records.enumerate() {
        let fields: Vec<_> = record.split('\0').collect();
        let value = |key: &str| fields.iter().find_map(|f| f.strip_prefix(key));
        let Some(path) = fields[0].strip_prefix("worktree ") else {
            return V::Null;
        };
        if fields
            .iter()
            .any(|f| matches!(f.split(' ').next(), Some("bare" | "prunable")))
        {
            continue;
        }
        let current = !marked
            && if i == 0 {
                in_main
            } else {
                !in_main && root == Some(path)
            };
        marked |= current;
        linked |= i > 0;
        // For submodules git lists the main checkout by its git directory.
        let path = root.filter(|_| current).unwrap_or(path);
        let name = path
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or(path);
        let branch = value("branch ")
            .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
            .or_else(|| value("HEAD ").filter(|h| hex(h))?.get(..7))
            .filter(|b| *b != name)
            .unwrap_or_default();
        entries.push(
            json!({"name":label(name, 24, "…"),"branch":label(branch, 24, "…"),"current":current}),
        );
    }
    if linked { V::Array(entries) } else { V::Null }
}

pub(super) fn status(stdin: &V, c: &V, ask: &mut Ask<'_>) -> Option<V> {
    if strval(&stdin["cwd"]).is_empty() {
        return None;
    }
    if c["jjStatus"]["enabled"] == true
        && let Some(v) = jj(strval(&probe(ask, "jj")))
    {
        return Some(v);
    }
    if c["gitStatus"]["enabled"] != true {
        return None;
    }
    let repo = &stdin["workspace"]["repo"];
    let answer = probe(ask, "git.status");
    if answer["error"] == "timeout" {
        let fallback = probe(ask, "git.branch");
        let branch = fallback["stdout"].as_str()?.trim();
        return (!branch.is_empty()&&branch!="HEAD").then(||json!({"branch":branch,"isDirty":false,"ahead":0,"behind":0,"branchUrl":github(repo,branch)}));
    }
    let mut records = answer["stdout"].as_str()?.split('\0');
    let (mut head, mut oid, mut ahead, mut behind, mut dirty) =
        (String::new(), "", 0u64, 0u64, false);
    let mut stats = json!({"added":0,"deleted":0,"modified":0,"untracked":0});
    let mut files = Vec::new();
    while let Some(rec) = records.next() {
        if let Some(s) = rec.strip_prefix("# branch.head ") {
            head = s.to_owned()
        } else if let Some(s) = rec.strip_prefix("# branch.oid ") {
            oid = s
        } else if let Some((a, b)) = rec
            .strip_prefix("# branch.ab +")
            .and_then(|s| s.split_once(" -"))
            && let (Ok(x), Ok(y)) = (a.parse(), b.parse())
        {
            ahead = x;
            behind = y
        } else if let Some((code, tail)) = rec.split_once(' ') {
            let n = match code {
                "?" => 0,
                "1" => 8,
                "2" => {
                    records.next();
                    9
                }
                "u" => 10,
                _ => continue,
            };
            dirty = true;
            let kind = if n == 0 {
                "untracked"
            } else {
                match tail.as_bytes() {
                    [b'A', ..] | [b'U', b'A', ..] => "added",
                    [b'D', ..] | [_, b'D', ..] => "deleted",
                    [b'M' | b'R' | b'C' | b'U', ..] | [_, b'M', ..] => "modified",
                    _ => continue,
                }
            };
            stats[kind] = json!(stats[kind].as_u64().unwrap_or_default() + 1);
            if n > 0 {
                let path = rec.splitn(n + 1, ' ').nth(n).unwrap_or_default();
                files.push(json!({"fullPath":path,"basename":path.rsplit('/').next(),"type":kind}));
            }
        }
    }
    if head.is_empty() || head == "(detached)" {
        head = strval(&probe(ask, "git.describe")["stdout"])
            .trim()
            .to_owned();
        if head.is_empty() && oid.len() >= 7 && hex(oid) {
            head = format!("detached:{}", &oid[..7])
        }
    }
    if head.is_empty() {
        return None;
    }
    let mut status = json!({"branch":head,"isDirty":dirty,"ahead":ahead,"behind":behind,"branchUrl":github(repo,&head)});
    if dirty {
        if c["gitStatus"]["showFileStats"] == true
            && let Some(raw) = probe(ask, "git.numstat")["stdout"].as_str()
        {
            status["lineDiff"] = numstat(raw, &mut files);
        }
        stats["trackedFiles"] = V::Array(files);
        status["fileStats"] = stats;
    }
    Some(status)
}
