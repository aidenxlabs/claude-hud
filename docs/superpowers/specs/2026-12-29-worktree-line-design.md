# 独立显示 worktree 设计

2026-12-29 · 基线 bddcbf4 · 用户已选方案 A，本文已批准

## 目的

用户新建 git worktree 后，要在 HUD 里独立看到它，并分清当前会话在哪个 worktree。

现状：`gitStatus.showWorktree: true` 只在会话目录位于 linked worktree 时，在分支后追加 `⎇ 名称`。会话留在主目录时不显示任何 worktree。60 列终端里，分支和 worktree 会被长路径挤掉。

## 方案选择（Approaches）

| 方案 | 取舍 |
| --- | --- |
| A，列出仓库的所有 worktree，用户已选 | 留在主目录也能看到。每次刷新多两条只读 git 命令。 |
| B，只把当前 worktree 挪到单独一行 | 不加 git 命令，但留在主目录时仍不显示。 |

## 用户看到的行为

会话在主目录：

```text
[Opus 5.6] │ claude-hud git:(main*)
Worktrees: ⎇ claude-hud (main) │ feat-x (feat/x) │ demo (worktree-demo)
```

会话进入 feat-x：

```text
[Opus 5.6] │ feat-x git:(feat/x)
Worktrees: claude-hud (main) │ ⎇ feat-x (feat/x) │ demo (worktree-demo)
```

- `⎇` 标记当前会话所在的 worktree，沿用 HUD 现有含义。当前项用 `colors.git` 和 `colors.gitBranch`，其余项变暗。只看文字、不看颜色也能分清。
- 主目录也列出，因此会话在哪里都有对应的一项可以标记。
- 顺序与 git 输出一致，主目录在最前。切换 worktree 时只有标记移动，各项位置不变。
- 每项是目录名加分支。两者完全相同时省略分支（截断前比较），游离 HEAD 显示 7 位提交号。
- 最多 5 项，其余显示 `+N more`。当前项排在第 5 之后时，占用第 5 个位置。
- 目录已删除的 worktree（git 标为 `prunable`）不显示。去掉这些之后没有 linked worktree，就不显示这一行。
- 这一行随 HUD 刷新。空闲时在别的终端新建 worktree，要等会话下次触发刷新才出现。

## 如何判断当前 worktree

在会话目录运行一条命令，取回三个绝对路径：worktree 根目录、当前 git 目录、公共 git 目录。

```text
git rev-parse --path-format=absolute --show-toplevel --absolute-git-dir --git-common-dir
```

1. 当前 git 目录等于公共 git 目录：会话在主目录，标记列表第一项，名称取自 worktree 根目录。
2. 两者不同：会话在 linked worktree，标记路径与 worktree 根目录全等的那一项。
3. 命令失败、输出不是三行，或没有全等的项：不加标记，列表照常显示。宁可不标，也不标错。

不采用的办法：

- stdin 的 `workspace.git_worktree` 是名称。两个目录都叫 `feat` 时，git 内部名是 `feat` 和 `feat1`，按目录名匹配会认错。
- 会话目录的字符串前缀。`.claude/worktrees/demo` 位于主目录之内，软链接和大小写也会造成误判。
- 只比较路径。在子模块和独立 git 目录的仓库里，`git worktree list` 的第一项是 git 内部目录，主目录会漏标。

已用 git 2.54.0 在 macOS 上实测 21 种目录布局，包括同名、嵌套、子目录、软链接、大小写、子模块、独立 git 目录、bare、游离 HEAD 和手动移动过的 worktree，结果都符合上述规则。

“当前会话所在”指 Claude Code 传入的 `cwd`。会话留在主目录、只用绝对路径或 `git -C` 修改别的 worktree 时，标记仍在主目录。

已知限制：会话位于独立 git 目录仓库的 linked worktree 时，主目录一项显示的是 git 目录名，因为 git 不提供它的工作目录。

## 配置

沿用 `gitStatus.showWorktree`，不新增键：

| 值 | 行为 |
| --- | --- |
| `false`（默认） | 不显示 |
| `true` | 保持现状，在分支后追加 `⎇ 名称` |
| `"line"` | 显示独立一行，分支后不再追加 |

`gitStatus.enabled` 为 false 时不运行探针，也不显示。jj 仓库不显示，与现状一致。

`worktree list -z` 需要 Git 2.36。版本更旧时命令失败，这一行不出现，其余 HUD 不受影响。`schema` 说明里写明这一要求。

回滚：改回 `true` 即恢复现状。退回 0.25.0 时，旧程序不认识 `"line"`，会按默认值 `false` 处理。

## 实现边界

- 宿主 `crates/host/src/collector.rs`：探针白名单新增 `git.worktrees`（`worktree list --porcelain -z`）和 `git.toplevel`（上节的 `rev-parse`）。沿用现有 `git()` 环境、1000 ms 超时和 1 MiB 输出上限。
- 逻辑 `crates/logic/src/metrics.rs`：仅在取值为 `"line"` 时，把两个探针加入首批并行请求。未启用 jj 时，它们与宿主预先启动的 `git.status` 并行。启用 jj 时，`git.status` 在这一批之后才运行，会多等约 20 ms。
- 逻辑 `crates/logic/src/vcs.rs`：解析列表，跳过 `bare` 和 `prunable` 项，标出当前项。
- 逻辑 `crates/logic/src/render/`：在 `project` 所在行之后输出这一行，属于非活动行。展开布局中，若 `project` 与其他元素合并，则放在整组之后；`elementOrder` 不含 `project` 时不显示。紧凑布局固定放在首行之后。
- 名称和分支先经 `clean()` 过滤，再各截到 24 个字符，超出部分用 `…`。
- 新增的非测试代码不使用 `unwrap` 和 `expect`。
- `crates/logic/src/schema.json`：`gitStatus.showWorktree` 改为 `oneOf`，可选 `false`、`true`、`"line"`。
- `crates/logic/src/render/locale.rs`：新增 `label.worktrees` 的四种语言。
- `CHANGELOG.md`：在 Unreleased 下新增条目。

协议 crate、`elementOrder`、README 和现有 golden 输出不变。README 没有逐项列出配置，用户通过 `hud schema worktree` 查到这一项。`report` 不向宿主请求探针，因此不会带出 worktree 路径或分支名。

## 测试

先写失败的测试，再改行为。

- 宿主：用真实 git 临时仓库，覆盖主目录、同名目录、嵌套、子目录、软链接和独立 git 目录，断言两个探针的原始输出。这组测试随 CI 在 Linux、macOS 和 Windows 上运行，其中软链接一项只在 Unix 上运行。
- 解析：主目录、linked、游离 HEAD、bare、prunable、locked、手动移动、子模块、空输出、行数不对的输出和格式损坏的输出。
- 渲染：标记位置、超过 5 项、当前项在第 5 之后、无 linked worktree、无法判断当前项、jj、紧凑布局、合并组、60 列终端。
- 配置：三种取值通过校验，其他值报错。
- 回归语料：新增一个语料文件，不修改已有文件。

## 非目标

不显示各 worktree 的脏状态或领先落后数，不提供点击切换，不监听文件变化，不修改用户的真实配置。

## 评审记录

| 轮次 | 发现的问题 | 修正 |
| --- | --- | --- |
| 1，判断是否可靠 | 只比较路径时，子模块和独立 git 目录的主目录会漏标 | 改为先比较 git 目录与公共 git 目录，实测 21 种布局 |
| 1 | 手动移动过的 worktree 可能被误标为主目录 | 没有全等的项时不标记 |
| 2，对照代码 | 紧凑布局总会输出首行，“不含 `project` 时不显示”只适用于展开布局 | 分开写明两种布局，并补上合并组 |
| 2 | 启用 jj 时 `git.status` 不会预先启动，不能说完全并行 | 写明这种情况约多等 20 ms |
| 2 | 担心 `report` 泄露路径 | 核对代码，确认它不请求探针 |
| 3，完整性 | 缺少最低 Git 版本、回滚和刷新时机 | 补入相应小节 |
| 3 | 省略分支的比较时机和截断方式有歧义 | 写明截断前比较，超出用 `…` |
| 3 | 方案说明里提到要改 README，但 README 不列出此类配置 | 从改动范围中去掉，并写明原因 |
