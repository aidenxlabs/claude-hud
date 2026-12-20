use super::*;
fn put(map: &mut Items, id: &str, item: V, max: usize) {
    map.insert(id.to_owned(), item);
    while map.len() > max {
        let Some(old) = map.keys().next().cloned() else {
            break;
        };
        map.shift_remove(&old);
    }
}
fn mcp(name: &str) -> Option<String> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    let server = label(server, 64, "…");
    (!server.is_empty() && !tool.is_empty()).then_some(server)
}
fn text(v: &V) -> Option<String> {
    let s = crate::render::clean(v.as_str()?);
    (!s.is_empty()).then_some(s)
}
fn target(name: &str, i: &V) -> Option<String> {
    match name {
        "Read" | "Write" | "Edit" => text(if i["file_path"].is_null() {
            &i["path"]
        } else {
            &i["file_path"]
        }),
        "Glob" | "Grep" => text(&i["pattern"]),
        "Skill" => Some(label(strval(&i["skill"]), 64, "…")).filter(|s| !s.is_empty()),
        "Bash" => {
            let s = text(&i["command"])?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if s.is_empty() {
                None
            } else if s.encode_utf16().count() > 30 {
                Some(format!("{}...", clip(&s, 30, "").trim_end()))
            } else {
                Some(s)
            }
        }
        _ => None,
    }
}
fn status(v: &V) -> Option<&'static str> {
    Some(match strval(v) {
        "pending" | "not_started" => "pending",
        "in_progress" | "running" => "in_progress",
        "completed" | "complete" | "done" => "completed",
        _ => return None,
    })
}
fn task_id(v: &V) -> Option<String> {
    if v.is_number() {
        Some(v.to_string())
    } else {
        v.as_str().map(String::from)
    }
}
fn tag<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let s = raw
        .split_once(&format!("<{key}>"))?
        .1
        .split_once(&format!("</{key}>"))?
        .0;
    (!s.is_empty() && !s.contains('<')).then_some(s)
}
impl State {
    fn replace(&mut self, raw: &[V]) {
        let mut old = BTreeMap::<String, VecDeque<usize>>::new();
        for (idx, v) in self.todos.iter().enumerate() {
            old.entry(strval(&v["content"]).into())
                .or_default()
                .push_back(idx)
        }
        let mut moved = BTreeMap::new();
        self.todos = raw
            .iter()
            .filter_map(|v| {
                let content = text(&v["content"])?;
                let status = status(&v["status"])?;
                Some(json!({"content":content,"status":status}))
            })
            .enumerate()
            .map(|(idx, v)| {
                if let Some(from) = old
                    .get_mut(strval(&v["content"]))
                    .and_then(VecDeque::pop_front)
                {
                    moved.insert(from, idx);
                }
                v
            })
            .collect();
        for ix in self.task_index.values_mut() {
            *ix = ix.and_then(|i| moved.get(&i).copied())
        }
    }
    fn update(&mut self, i: &V, content: Option<String>) {
        let Some(key) = task_id(&i["taskId"]) else {
            return;
        };
        let Some(idx) = self
            .task_index
            .get(&key)
            .copied()
            .unwrap_or_else(|| key.parse::<usize>().ok()?.checked_sub(1))
        else {
            return;
        };
        let Some(todo) = self.todos.get_mut(idx) else {
            return;
        };
        if i["status"] == "deleted" {
            self.todos.remove(idx);
            for ix in self.task_index.values_mut() {
                *ix = ix.and_then(|n| {
                    if n == idx {
                        None
                    } else {
                        Some(n - usize::from(n > idx))
                    }
                });
            }
        } else {
            if let Some(s) = status(&i["status"]) {
                todo["status"] = json!(s)
            }
            if let Some(s) = content {
                todo["content"] = json!(s)
            }
        }
    }
    fn open_id(&self, target: &str) -> Option<String> {
        if target.is_empty() {
            return None;
        }
        self.open
            .iter()
            .find(|(_, v)| v["agentId"] == target || v["taskId"] == target)
            .map(|(k, _)| k.clone())
    }
    pub(super) fn start(&mut self, b: &V, t: i64) {
        let id = strval(&b["id"]);
        let name = strval(&b["name"]);
        if id.is_empty() || name.is_empty() {
            return;
        }
        let i = &b["input"];
        let background = i["run_in_background"] == true;
        let agent = matches!(name, "Task" | "Agent");
        if name == "Workflow" || agent {
            let kind = if agent { "agent" } else { "workflow" };
            put(
                &mut self.open,
                id,
                json!({"kind":kind,"startTime":t,"background":background}),
                256,
            )
        } else if name == "TaskStop" {
            let target = i["task_id"]
                .as_str()
                .or_else(|| i["shell_id"].as_str())
                .unwrap_or_default();
            if let Some(open) = self.open_id(target) {
                put(&mut self.stops, id, json!(open), 64)
            }
        }
        let content = || text(&i["subject"]).or_else(|| text(&i["description"]));
        match name {
            "Task" | "Agent" => {
                let model = label(strval(&i["model"]), 80, "");
                put(
                    &mut self.agents,
                    id,
                    json!({"id":id,"type":i["subagent_type"].as_str().unwrap_or("agent"),"model":(!model.is_empty()).then_some(model),"description":i["description"].as_str(),"status":"running","startTime":t,"background":background}),
                    10,
                )
            }
            "TodoWrite" => {
                if let Some(a) = i["todos"].as_array() {
                    self.replace(a)
                }
            }
            "TaskCreate" => {
                let idx = self.todos.len();
                self.todos.push(json!({"content":content().unwrap_or_else(||"Untitled task".into()),"status":status(&i["status"]).unwrap_or("pending")}));
                self.next = self.next.saturating_add(1);
                if let Some(key) = task_id(&i["taskId"]).filter(|s| !s.is_empty()) {
                    self.task_index.insert(key, Some(idx));
                } else {
                    self.task_index.insert(self.next.to_string(), Some(idx));
                    self.task_index.insert(id.into(), Some(idx));
                }
            }
            "TaskUpdate" => self.update(i, content()),
            _ => {
                let target = target(name, i);
                if name == "Skill"
                    && let Some(s) = &target
                {
                    self.skills.insert(s.clone(), V::Null);
                }
                if let Some(s) = mcp(name) {
                    self.servers.insert(s, V::Null);
                }
                put(
                    &mut self.tools,
                    id,
                    json!({"id":id,"name":name,"target":target,"status":"running","startTime":t}),
                    256,
                );
            }
        }
    }
    pub(super) fn result(&mut self, b: &V, r: &V, t: i64) {
        let id = strval(&b["tool_use_id"]);
        if id.is_empty() {
            return;
        }
        let error = b["is_error"] == true;
        let background = r["isAsync"] == true || r["status"] == "async_launched";
        if let Some(open) = self.open.get_mut(id) {
            for k in ["agentId", "taskId"] {
                if r[k].is_string() {
                    open[k] = r[k].clone()
                }
            }
            if background {
                open["background"] = json!(true)
            }
            if error || open["background"] != true {
                self.open.shift_remove(id);
            }
        }
        if let Some(V::String(stop)) = self.stops.shift_remove(id)
            && !error
        {
            self.open.shift_remove(&stop);
        }
        if let Some(tool) = self.tools.get_mut(id) {
            tool["status"] = json!(if error { "error" } else { "completed" });
            tool["endTime"] = json!(t);
            if let Some(s) = mcp(strval(&tool["name"])) {
                if !error {
                    self.errors.shift_remove(&s);
                } else if r != "User rejected tool use" {
                    put(&mut self.errors, &s, V::Null, 64)
                }
            }
        }
        if let Some(a) = self.agents.get_mut(id) {
            if r["agentId"].is_string() {
                a["agentId"] = r["agentId"].clone()
            }
            let model = label(strval(&r["resolvedModel"]), 80, "");
            if !model.is_empty() {
                a["model"] = json!(model)
            }
            if background {
                a["background"] = json!(true)
            }
            if a["background"] != true {
                a["endTime"] = json!(t)
            }
        }
    }
    pub(super) fn notice(&mut self, s: &str, t: i64) {
        let Some(task) = tag(s, "task-id") else {
            return;
        };
        let id = tag(s, "tool-use-id")
            .or_else(|| {
                self.agents
                    .iter()
                    .find(|(_, a)| a["agentId"] == task)
                    .map(|(k, _)| k.as_str())
            })
            .map(String::from);
        if let Some(a) = id.as_ref().and_then(|k| self.agents.get_mut(k))
            && a["completedAt"].as_i64().is_none_or(|old| old > t)
        {
            a["completedAt"] = json!(t)
        }
        if let Some(k) = id
            .filter(|k| self.open.contains_key(k))
            .or_else(|| self.open_id(task))
            && self.open[&k]["background"] == true
        {
            self.open.shift_remove(&k);
        }
    }
}
