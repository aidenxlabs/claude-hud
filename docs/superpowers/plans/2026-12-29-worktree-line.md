# 独立显示 worktree Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `gitStatus.showWorktree` 设为 `"line"` 时，在项目行下面单独列出仓库的所有 worktree，并用 `⎇` 标出当前会话所在的那个。

**Architecture:** 宿主新增两个只读 git 探针。逻辑层把探针输出解析成 `ctx["worktrees"]`，渲染层据此输出一行。协议不变，默认输出不变。

**Tech Stack:** Rust 2024、serde_json、Git 命令行，不新增依赖。

**Spec:** [2026-12-29-worktree-line-design.md](../specs/2026-12-29-worktree-line-design.md)（已批准）

## Global Constraints

- 默认值仍为 `false`，`true` 的输出逐字节不变。现有 golden 和语料文件不得修改。
- `"line"` 需要 Git 2.36。命令失败时这一行不出现，其余 HUD 不受影响。
- 最多 5 项，名称和分支各最多 24 个字符，含结尾的 `…`。
- 宁可不标，也不标错。任何情况下最多标记一项。
- 新增的非测试代码不使用 `unwrap` 和 `expect`，新函数不超过 50 行，clippy 零告警。
- 只用临时配置目录和临时仓库测试，不改用户的真实配置，不替换已安装的程序。
- 在 `feat/worktree-line` 分支上工作，每个任务提交一次，不推送。提交信息末尾加 `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`。

## 影响范围、风险与回滚

- **影响范围：** 只有设为 `"line"` 的用户会多运行两条 git 命令，超时各 1000 ms。其他用户不运行新命令。
- **风险：** Windows 上两条命令的路径写法若不一致，结果是不加标记，不会标错。任务 1 的测试在 Windows CI 上检查这一点。
- **回滚：** 用户改回 `true` 即可。代码按提交 `git revert`。

## Review Focus

1. 会话所在的 worktree 已被删除：HUD 正常输出，不出现这一行。
2. Git 版本过旧或列表命令超时，但另一条命令成功：不出现这一行，首行照常。
3. 目录名或分支名含 ANSI 或双向控制字符：过滤后显示，不影响终端。
4. 目录路径含换行，`rev-parse` 输出多于三行：不加标记。
5. 名称和分支只在第 24 个字符之后不同：分支照常显示，不误判为相同。

## 文件

| 文件 | 改动 |
| --- | --- |
| `crates/host/src/collector.rs` | 修改：探针白名单、两条 git 命令、测试 |
| `crates/logic/src/vcs.rs` | 修改：新增 `worktrees()` |
| `crates/logic/src/metrics.rs` | 修改：`gather()` 请求探针并写入结果 |
| `crates/logic/src/render/project.rs` | 修改：新增 `Frame::worktrees()` |
| `crates/logic/src/render/mod.rs` | 修改：`rows()` 插入这一行 |
| `crates/logic/src/render/locale.rs`、`crates/logic/src/schema.json`、`CHANGELOG.md` | 修改：标签、配置项、更新说明 |
| `crates/logic/tests/{data,render,config}.rs` | 修改：新增测试 |
| `tests/corpus/worktree-line-marks-current.json` | 新增：回归语料 |

---

### Task 1: 宿主探针

**Files:** Modify `crates/host/src/collector.rs`（`Probes::start`、`Inputs::git`、`mod tests`）

**Interfaces:**
- Produces: 探针 `git.worktrees` 和 `git.toplevel`。值为 `{"stdout": String}`、`{"error": "failed" | "timeout"}` 或 `null`，与现有 git 探针一致。

- [ ] **Step 1: 建分支并提交文档**

```bash
git switch -c feat/worktree-line
git add -- docs/superpowers/specs/2026-12-29-worktree-line-design.md docs/superpowers/plans/2026-12-29-worktree-line.md
git commit -m "docs: design and plan the worktree line"
```

- [ ] **Step 2: 写失败的测试**

测试模块新增 `fn git_in(dir: &Path, args: &[&str])`，写法同 `crates/host/tests/golden.rs` 的 `repo()`：隔离全局配置、固定用户名、禁用 hooks，并断言命令成功。

```rust
#[test]
fn worktree_list_and_toplevel_agree() {
    let d = tempfile::tempdir().unwrap();
    for dir in ["repo/sub", "a", "b", "sep"] {
        std::fs::create_dir_all(d.path().join(dir)).unwrap();
    }
    let repo = d.path().join("repo");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    for (path, branch) in [("../a/feat", "one"), ("../b/feat", "two"), (".claude/worktrees/demo", "demo")] {
        git_in(&repo, &["worktree", "add", "-q", path, "-b", branch]);
    }
    git_in(&d.path().join("sep"), &["init", "-q", "--separate-git-dir", "../gd"]);
    // (会话目录, 根目录结尾, 是否 linked, 在列表中出现的次数)
    for (dir, end, linked, listed) in [
        ("repo", "/repo", false, 1),
        ("repo/sub", "/repo", false, 1),
        ("a/feat", "/a/feat", true, 1),
        ("b/feat", "/b/feat", true, 1),
        ("repo/.claude/worktrees/demo", "/repo/.claude/worktrees/demo", true, 1),
        ("sep", "/sep", false, 0),
    ] {
        let mut p = Probes::new(Some(d.path().join(dir)), &[]);
        let list = p.get("git.worktrees")["stdout"].as_str().unwrap().to_owned();
        let here = p.get("git.toplevel")["stdout"].as_str().unwrap().to_owned();
        let here: Vec<_> = here.lines().collect();
        assert_eq!(here.len(), 3, "{dir}");
        assert!(here[0].ends_with(end), "{dir}: {here:?}");
        assert_eq!(here[1] != here[2], linked, "{dir}: {here:?}");
        let entry = format!("worktree {}", here[0]);
        assert_eq!(list.split('\0').filter(|s| *s == entry).count(), listed, "{dir}: {list}");
    }
}
#[test]
fn removed_directory_reports_errors() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Probes::new(Some(d.path().join("gone")), &[]);
    for name in ["git.worktrees", "git.toplevel"] {
        assert_eq!(p.get(name), json!({"error":"failed"}));
    }
}
```

另加 `#[cfg(unix)] fn toplevel_resolves_symlinks()`：软链接 `link` 指向一个 linked worktree，断言从 `link` 得到的第一行与从真实目录得到的相同。

- [ ] **Step 3: 确认失败**

Run: `cargo test --frozen -p host --lib collector`
Expected: 三个新测试 FAIL（探针返回 `null`），原有测试 PASS。

- [ ] **Step 4: 实现**

在 `start` 的白名单和 `Inputs::git` 的 `match` 中加入两项，都用 `run(…, 1000, 1 << 20)`：

- `git.worktrees`：`worktree list --porcelain -z`
- `git.toplevel`：`rev-parse --path-format=absolute --show-toplevel --absolute-git-dir --git-common-dir`

两者不运行 filter，不需要 `git.status` 使用的 `prefix`。

- [ ] **Step 5: 确认通过并提交**

Run: `cargo test --frozen -p host --lib collector`，Expected: 全部 PASS。

```bash
git add -- crates/host/src/collector.rs
git commit -m "feat: probe the repository's worktrees"
```

### Task 2: 解析并判断当前 worktree

**Files:** Modify `crates/logic/src/vcs.rs`、`crates/logic/src/metrics.rs`；Test `crates/logic/tests/data.rs`

**Interfaces:**
- Consumes: 任务 1 的两个探针值。
- Produces: `pub(super) fn worktrees(list: &V, here: &V) -> V`。`gather()` 把结果写入 `out["worktrees"]`，值为 `null` 或按 git 顺序排列的数组，每项为 `{"name": String, "branch": String, "current": bool}`。`branch` 为空串表示不显示分支。

- [ ] **Step 1: 写失败的测试**

```rust
fn record(path: &str, tail: &str) -> String {
    format!("worktree {path}\0HEAD {}\0{tail}\0\0", "a1b2c3d4".repeat(5))
}
fn worktrees(list: Value, here: &str) -> Value {
    let config = json!({"gitStatus":{"enabled":true,"showWorktree":"line"}});
    let facts = json!({"git.worktrees":list,"git.toplevel":{"stdout":here}});
    gather(&input(), &config, &mut |_| facts.clone())["worktrees"].take()
}
fn sample() -> Value {
    let list = [
        record("/w/repo", "branch refs/heads/main"),
        record("/w/a/feat", "branch refs/heads/one"),
        record("/w/b/feat", "branch refs/heads/two"),
        record("/w/repo/.claude/worktrees/demo", "branch refs/heads/demo"),
        record("/w/det", "detached"),
        record("/w/gone", "branch refs/heads/gone\0prunable gitdir file points to non-existent location"),
        record("/w/lock", "branch refs/heads/x\0locked reason"),
    ];
    json!({"stdout":list.concat()})
}
const MAIN: &str = "/w/repo\n/w/repo/.git\n/w/repo/.git\n";

#[test]
fn worktrees_mark_only_the_current_one() {
    assert_eq!(
        worktrees(sample(), MAIN),
        json!([
            {"name":"repo","branch":"main","current":true},
            {"name":"feat","branch":"one","current":false},
            {"name":"feat","branch":"two","current":false},
            {"name":"demo","branch":"","current":false},
            {"name":"det","branch":"a1b2c3d","current":false},
            {"name":"lock","branch":"x","current":false}
        ])
    );
    let v = worktrees(sample(), "/w/b/feat\n/w/repo/.git/worktrees/feat1\n/w/repo/.git\n");
    let marked: Vec<_> = v.as_array().unwrap().iter().map(|e| e["current"] == true).collect();
    assert_eq!(marked, [false, false, true, false, false, false]);
}
#[test]
fn worktrees_never_guess_the_current_one() {
    for here in [
        "",
        "/w/new\n/w/repo/.git/worktrees/old\n/w/repo/.git\n", // 手动移动过
        "/w/b/feat\n/w/repo/.git\n",
        "/w/re\npo\n/w/repo/.git\n/w/repo/.git\n", // 路径含换行
    ] {
        let v = worktrees(sample(), here);
        assert_eq!(v.as_array().unwrap().len(), 6);
        assert!(v.as_array().unwrap().iter().all(|e| e["current"] == false), "{here:?}");
    }
}
#[test]
fn worktrees_in_submodules_and_bare_repositories() {
    let list = record("/s/.git/modules/m", "branch refs/heads/main") + &record("/s/wt", "branch refs/heads/sw");
    let v = worktrees(json!({"stdout":list}), "/s/lib\n/s/.git/modules/m\n/s/.git/modules/m\n");
    assert_eq!(v[0], json!({"name":"lib","branch":"main","current":true}));
    let list = "worktree /w/bare.git\0bare\0\0".to_owned() + &record("/w/x", "branch refs/heads/main");
    let v = worktrees(json!({"stdout":list}), "/w/x\n/w/bare.git/worktrees/x\n/w/bare.git\n");
    assert_eq!(v, json!([{"name":"x","branch":"main","current":true}]));
}
#[test]
fn worktrees_absent_or_unreadable() {
    let main = record("/w/repo", "branch refs/heads/main");
    let gone = record("/w/gone", "branch refs/heads/g\0prunable x");
    for list in [
        json!({"stdout":""}), json!({"stdout":main}), json!({"stdout":main.clone() + &gone}),
        json!({"stdout":"garbage\0\0"}), json!({"stdout":main.clone() + "garbage\0\0"}),
        json!({"stdout":false}), json!({"error":"failed"}), json!({"error":"timeout"}), Value::Null,
    ] {
        assert!(worktrees(list.clone(), MAIN).is_null(), "{list}");
    }
}
#[test]
fn worktree_names_are_cleaned_and_cut() {
    let (a30, a31) = ("a".repeat(30), "a".repeat(31));
    let list = record("/w/repo", "branch refs/heads/main")
        + &record("/w/\u{1b}[31mred\u{202e}", "branch refs/heads/r")
        + &record(&format!("/w/{a30}"), &format!("branch refs/heads/{a30}"))
        + &record(&format!("/w/x/{a30}"), &format!("branch refs/heads/{a31}"));
    let v = worktrees(json!({"stdout":list}), MAIN);
    let cut = "a".repeat(23) + "…";
    assert_eq!(v[1]["name"], "red");
    assert_eq!((&v[2]["name"], &v[2]["branch"]), (&json!(cut), &json!("")));
    assert_eq!((&v[3]["name"], &v[3]["branch"]), (&json!(cut), &json!(cut)));
}
#[test]
fn worktrees_are_requested_only_for_the_line() {
    for (git, wanted) in [
        (json!({"enabled":true,"showWorktree":"line"}), true),
        (json!({"enabled":true,"showWorktree":true}), false),
        (json!({"enabled":true}), false),
        (json!({"enabled":false,"showWorktree":"line"}), false),
    ] {
        let mut batches = vec![];
        gather(&input(), &json!({"gitStatus":git}), &mut |r| {
            if let Request::Probe(names) = r { batches.push(names) }
            Value::Null
        });
        for name in ["git.worktrees", "git.toplevel"] {
            assert_eq!(batches[0].iter().any(|n| n == name), wanted, "{git} {name}");
            assert!(batches[1..].iter().flatten().all(|n| n != name));
        }
    }
}
```

- [ ] **Step 2: 确认失败**

Run: `cargo test --frozen -p logic --test data worktree`
Expected: 5 个 FAIL。`worktrees_absent_or_unreadable` 此时已经 PASS，它防止实现后误显示。

- [ ] **Step 3: 实现 `worktrees()` 并接入 `gather()`**

规则：
- 记录以 `\0\0` 分隔，字段以 `\0` 分隔。每条记录的首个字段必须是 `worktree <路径>`，任何一条不符合就返回 `null`。
- 第一条记录是主目录，其余是 linked。跳过含 `bare` 或 `prunable` 字段的记录。剩余记录中没有 linked 就返回 `null`。
- `here` 必须恰好三行：根目录、git 目录、公共 git 目录。后两行相等时标记主目录，且名称改用根目录的最后一段。不相等时标记第一条路径与根目录全等的 linked 记录。
- 名称取路径最后一段。分支去掉 `refs/heads/`；`detached` 用 `HEAD` 的前 7 位。原始名称与分支相等时 `branch` 为空串，然后两者各经 `label(x, 24, "…")`。

`gather()` 仅在 `gitStatus.enabled == true`、`showWorktree == "line"` 且 `cwd` 非空时，把两个探针加入首批 `probes`，并写入 `out["worktrees"]`。

- [ ] **Step 4: 确认通过并提交**

Run: `cargo test --frozen -p logic --test data`，Expected: 全部 PASS。

```bash
git add -- crates/logic/src/vcs.rs crates/logic/src/metrics.rs crates/logic/tests/data.rs
git commit -m "feat: find the worktree a session is in"
```

### Task 3: 配置项和独立一行

**Files:** Modify `crates/logic/src/schema.json`、`crates/logic/src/render/{project,mod,locale}.rs`、`CHANGELOG.md`；Create `tests/corpus/worktree-line-marks-current.json`；Test `crates/logic/tests/{render,config}.rs`

**Interfaces:**
- Consumes: 任务 2 的 `ctx["worktrees"]`。
- Produces: `pub(super) fn worktrees(&self) -> String`（`render/project.rs`），无内容时返回空串。

- [ ] **Step 1: 写失败的测试**

`config.rs`：

```rust
#[test]
fn worktree_modes() {
    for v in [json!(false), json!(true), json!("line")] {
        assert!(check("gitStatus.showWorktree", &v).is_ok());
        assert_eq!(normalize(&json!({"gitStatus":{"showWorktree":v}}))["gitStatus"]["showWorktree"], v);
    }
    assert_eq!(normalize(&json!({"gitStatus":{"showWorktree":"row"}}))["gitStatus"]["showWorktree"], false);
    for v in [json!("row"), json!(1), json!(null)] {
        assert_eq!(check("gitStatus.showWorktree", &v).unwrap_err(), r#"gitStatus.showWorktree must be true | false | "line""#);
    }
}
```

`render.rs`：

```rust
fn worktree_ctx() -> serde_json::Value {
    json!({"stdin":{"cwd":"/w/repo","workspace":{"git_worktree":"feat-x"}},"gitStatus":{"branch":"main"},
        "worktrees":[{"name":"repo","branch":"main","current":true},{"name":"feat-x","branch":"feat/x","current":false},{"name":"demo","branch":"","current":false}],
        "config":{"gitStatus":{"showWorktree":"line"},"elementOrder":["project","context"],"display":{"showModel":false,"showContextBar":false}}})
}
#[test]
fn worktree_line_marks_the_session_checkout() {
    let mut ctx = worktree_ctx();
    assert_eq!(plain(ctx.clone()), "repo git:(main)\nWorktrees: ⎇ repo (main) │ feat-x (feat/x) │ demo\nContext 0%");
    let raw = render(&ctx, None, 0).remove(1);
    assert!(raw.contains("\x1b[35m⎇ repo\x1b[0m \x1b[36m(main)\x1b[0m"), "{raw:?}");
    assert!(raw.contains("\x1b[2mfeat-x (feat/x)\x1b[0m"), "{raw:?}");
    ctx["worktrees"][0]["current"] = json!(false);
    assert!(!plain(ctx.clone()).contains('⎇'));
    ctx["worktrees"][1]["current"] = json!(true);
    assert!(plain(ctx.clone()).contains("\nWorktrees: repo (main) │ ⎇ feat-x (feat/x) │ demo\n"));
    ctx["worktrees"] = json!(null);
    assert_eq!(plain(ctx.clone()), "repo git:(main)\nContext 0%");
    ctx["config"]["gitStatus"]["showWorktree"] = json!(true);
    assert_eq!(plain(ctx), "repo git:(main) ⎇ feat-x\nContext 0%");
}
#[test]
fn worktree_line_keeps_five_and_the_current_one() {
    let mut ctx = worktree_ctx();
    for (count, current, want) in [
        (5, 4, "n0 (b0) │ n1 (b1) │ n2 (b2) │ n3 (b3) │ ⎇ n4 (b4)"),
        (7, 0, "⎇ n0 (b0) │ n1 (b1) │ n2 (b2) │ n3 (b3) │ n4 (b4) │ +2 more"),
        (7, 6, "n0 (b0) │ n1 (b1) │ n2 (b2) │ n3 (b3) │ ⎇ n6 (b6) │ +2 more"),
    ] {
        ctx["worktrees"] = (0..count)
            .map(|i| json!({"name":format!("n{i}"),"branch":format!("b{i}"),"current":i == current}))
            .collect();
        assert_eq!(plain(ctx.clone()).lines().nth(1), Some(format!("Worktrees: {want}").as_str()));
    }
}
#[test]
fn worktree_line_follows_the_project_row() {
    let base = worktree_ctx();
    let row = |ctx: &serde_json::Value| plain(ctx.clone()).lines().position(|l| l.starts_with("Worktrees:"));
    let mut ctx = base.clone();
    ctx["config"]["display"]["mergeGroups"] = json!([["project", "context"]]);
    assert!(plain(ctx.clone()).starts_with("repo git:(main) │ Context 0%\nWorktrees:"));
    ctx = base.clone();
    ctx["config"]["lineLayout"] = json!("compact");
    assert_eq!(row(&ctx), Some(1));
    ctx = base.clone();
    ctx["config"]["elementOrder"] = json!(["context"]);
    assert_eq!(row(&ctx), None);
    ctx = base.clone();
    ctx["gitStatus"]["vcs"] = json!("jj");
    ctx["config"]["jjStatus"] = json!({"enabled":true});
    assert_eq!(row(&ctx), None);
    for (lang, name) in [("zh", "工作树"), ("zh-TW", "工作樹"), ("pt-BR", "Worktrees")] {
        ctx = base.clone();
        ctx["config"]["language"] = json!(lang);
        assert!(plain(ctx).contains(&format!("\n{name}: ⎇ repo")));
    }
}
#[test]
fn worktree_line_wraps_between_entries() {
    let mut ctx = worktree_ctx();
    ctx["worktrees"][2]["branch"] = json!("worktree-demo");
    let lines = render(&ctx, Some(60), 0);
    assert!(lines.iter().all(|l| width(l) <= 60));
    assert!(strip_ansi(&lines.join("\n")).contains("\nWorktrees: ⎇ repo (main) │ feat-x (feat/x)\ndemo (worktree-demo)\n"));
}
```

`tests/corpus/worktree-line-marks-current.json`，字段结构同 `0902-protected-branch-flag.json`：
- `columns` 为 100，`stdin.cwd` 为 `/home/user/feat-x`，`stdin.workspace.git_worktree` 为 `feat-x`，配置为 `{"gitStatus":{"showWorktree":"line"}}`。
- `facts["git.status"].stdout` 的分支为 `feat/x`。
- `facts["git.worktrees"].stdout` 依次含 `/home/user/proj`（`main`）和 `/home/user/feat-x`（`feat/x`）。
- `facts["git.toplevel"].stdout` 为 `/home/user/feat-x\n/home/user/proj/.git/worktrees/feat-x\n/home/user/proj/.git\n`。
- `expect`：`exit 0`、`only safe escapes`、`no line wider than columns`、`contains Worktrees: proj (main) │ ⎇ feat-x (feat/x)`、`lacks git:(feat/x) ⎇`。

- [ ] **Step 2: 确认失败**

Run: `cargo test --frozen -p logic --test config --test render worktree`；`cargo test --frozen -p host --test corpus corpus`
Expected: 新增的 5 个 logic 测试 FAIL，语料测试因缺少 `Worktrees:` FAIL。

- [ ] **Step 3: 实现**

- `schema.json`：该项改为 `"accepts": "true | false | \"line\""`、`"rule": "oneOf"`、`"choices": [false, true, "line"]`，默认值不变。`description` 用下面的原文：

  > In a linked git worktree, `true` shows its name after the branch, e.g. `git:(feat/x) ⎇ feat-x`. `"line"` instead lists all of the repository's worktrees on their own line and marks the one this session is in with `⎇`, e.g. `Worktrees: repo (main) │ ⎇ feat-x (feat/x)`. It needs Git 2.36 or later

- `locale.rs`：`"label.worktrees" => ["Worktrees", "工作树", "工作樹", "Worktrees"]`。
- `Frame::worktrees()`：`gitStatus.vcs == "jj"` 时返回空串。标签写法同 `advisor()`，各项用 ` │ ` 连接。当前项为 `tint("git", "⎇ 名称")` 加 `tint("gitBranch", "(分支)")`，其余项整体 `dim`。取前 5 项，当前项排在其后时替换第 5 项，末尾加 `dim("+N more")`。
- `rows()`：非空时以非活动行 `(行, false)` 插入。紧凑布局紧跟首行，展开布局紧跟包含 `project` 的那一组。
- `vcs()` 不改：它只在值为 `true` 时追加行尾标记。
- `CHANGELOG.md`：Unreleased 下、`### Fixed` 之前新增 `### Added`：

  > - `gitStatus.showWorktree` accepts `"line"`, which lists all of the repository's worktrees below the project line and marks the one this session is in, e.g. `Worktrees: repo (main) │ ⎇ feat-x (feat/x)`. New worktrees show up even while the session stays in the main checkout. It needs Git 2.36 or later. `true` still adds the name after the branch.

- [ ] **Step 4: 确认通过并提交**

Run: `cargo test --frozen -p logic`；`cargo test --frozen -p host --test corpus --test golden`
Expected: 全部 PASS，`git diff --stat -- tests/golden` 无输出。

```bash
git add -- crates/logic CHANGELOG.md tests/corpus/worktree-line-marks-current.json
git commit -m "feat: list worktrees on their own line"
```

### Task 4: 整体验证

不改代码。发现问题就回到对应任务，先补失败的测试再修。

- [ ] **Step 1: 静态检查和全部测试**

Run: `cargo fmt --all --check`；`cargo clippy --workspace --all-targets --frozen -- -D warnings`；`cargo run --frozen -p tools -- verify`
Expected: 退出码均为 0，无告警。

- [ ] **Step 2: 用真实程序验证**

`cargo build --frozen --release -p host`，然后以临时 `CLAUDE_CONFIG_DIR` 和含 2 个 linked worktree 的临时仓库运行 `target/release/claude-hud`。确认：
1. 会话在主目录时标记主目录，在 worktree 及其子目录时标记对应项。
2. 删除一个 worktree 后，它从下一次输出中消失。
3. `hud schema worktree` 能查到新取值，`hud set gitStatus.showWorktree=line` 和 `--undo` 正常。
4. 启用和不启用 jj 时，`"line"` 与 `true` 各运行 20 次，记录耗时中位数。预期启用 jj 时多约 20 ms，如实报告实测值。

- [ ] **Step 3: 汇报**

逐项列出原逻辑、新逻辑、命令和实际输出，以及未验证项（Windows 和 Linux 只能由 CI 验证）。推送、开 PR、更新本机安装的程序和改用户配置，都要另行征得同意。

## 与设计的逐条核对

| 设计要求 | 任务 |
| --- | --- |
| `⎇` 标记、颜色、主目录列出、顺序不变 | 2、3 |
| 省略相同分支、游离 HEAD 7 位、24 字符截断、`clean()` 过滤 | 2 |
| 最多 5 项、`+N more`、当前项占第 5 位 | 3 |
| `prunable` 和 bare 不显示，无 linked 时不显示 | 2 |
| 三条判断规则，无法确定时不标记 | 1、2 |
| 三种取值、默认值、`true` 保持现状 | 3 |
| `enabled` 为 false 时不运行探针，jj 不显示 | 2、3 |
| Git 2.36 说明、旧版 Git 降级 | 2、3 |
| 两个探针、环境、超时、输出上限、首批并行 | 1、2 |
| 行的位置、合并组、紧凑布局、不含 `project` | 3 |
| 四种语言、schema、CHANGELOG | 3 |
| 协议、README、`elementOrder`、golden 不变 | 3、4 |
| 回滚，无效取值按默认值处理 | “影响范围、风险与回滚”、3 |
| 随 HUD 刷新、非目标 | 无需改动，计划中没有相关内容 |
