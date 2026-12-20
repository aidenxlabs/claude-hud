# Claude HUD Rust Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 34bd955 的 Claude HUD 全量迁到 Rust，交付无需 Node 的预编译插件并完成三轮审查。

**Architecture:** Cargo workspace 中，host 独占本机权限，logic 编译为内嵌的无 WASI 模块，protocol 定义消息。独立的 tools 负责验证、维护和打包。所有运行时边界由宿主验证。

**Tech Stack:** Rust 2024、serde_json、wasmi、wasm32-unknown-unknown、Cargo、GitHub Actions。

**Spec:** [2026-12-20-rust-rewrite-design.md](../specs/2026-12-20-rust-rewrite-design.md)（已确认）

## Global Constraints

- Claude Code ≥ 2.1.260，用户机器无需 Node、Bun、npm、Rust 或外置 Wasm 运行时。
- macOS 与 Linux 各 arm64/x86_64、Windows x86_64，WSL 使用 Linux 包。
- 256 KiB 输入、250 ms 首包与空闲、64 KiB 配置、8 层深度、1000 列上限、4 列边距、3 秒额外命令、10 秒总限时。
- 128 项黄金输出、25 份只增不改的语料、30 个旧测试文件的行为覆盖、Linux 端到端 P95 < 300 ms。
- 仅使用临时配置和假服务。禁止改动真实设置、提交外部工单或执行远程发布。每项仅提交其列明的路径。

## Review Focus

1. 管道发送半个 JSON 后不关闭时，程序及时结束。
2. 日志同路径轮转或截断后重新解析，不重复累计费用。
3. 窄屏中文、组合字符和带链接分支不溢出，不留未闭合链接。
4. 错误的覆盖配置或软链接不应覆盖真实设置或外部文件。
5. 异源高版本与同源损坏包同时出现时回退到同源可用版本。

---

### Task 1: 固定基线和跨模块协议

**Files:** Cargo.toml、Cargo.lock、crates/protocol/src/lib.rs、tests/golden/cases.json、docs/migration.md、.gitignore。

**Interfaces:** 共享 `Input { stdin: Value, now: i64, columns: Option<usize>, command: Vec<String>, facts: Value }`、`Output { lines: Vec<String>, config: Option<Value>, snapshot: Option<Value>, failed: bool }`、枚举 Request 与 Response。宿主资源请求限定为命名的探测、只读数据、游标与账本操作。

- [x] 保存旧测试结果和三类性能基线。用旧版 cases.mjs 导出固定输入，测试 `golden_names` 断言 `assert_eq!(names.len(), 128)` 且顺序与 expected.txt 一致。
- [x] 运行 `cargo test -p protocol`，先确认无协议包。
- [x] 实现序列化协议与测试，记录每个旧测试文件对应的新测试入口。拒绝未知请求变体。
- [x] 重跑命令，确认名称、顺序及协议往返通过。提交基线和协议。

### Task 2: 配置、数据与渲染

**Files:** crates/logic/src/{lib,config,transcript,metrics,vcs,commands}.rs、crates/logic/src/render/、crates/logic/tests/。

**Interfaces:** `run(input: Input, ask: &mut dyn FnMut(Request) -> Response) -> Output`。向宿主导出分配、处理和释放函数，消息用有长度限制的 JSON。渲染只读传入的时间、宽度和数据。

- [x] 写 `config_roundtrip`、`rotation`、`narrow_link`，断言所有默认键可查询，截断后仅出现新工具且费用不翻倍，宽度不超 20 列并闭合 OSC 8。为命令、会话与指标各迁移对应旧测试。
- [x] 运行 `cargo test -p logic`，确认入口尚未实现。
- [x] 移植原 schema、覆盖规则、四套语言、逐行会话解析、增量状态、用量与费用、VCS、完整布局、诊断和命令。校验配置后才返回写入意图。
- [x] 用录制的 facts 验证全部纯逻辑测试，构建 `cargo build -p logic --release --target wasm32-unknown-unknown`。提交逻辑与测试。

### Task 3: 原生宿主与第一轮 review

**Files:** crates/host/src/{main,sandbox,collector,storage,terminal}.rs、crates/host/tests/{golden,corpus,stdin,security}.rs、crates/host/build.rs。

**Interfaces:** `execute(input: Input, resources: &mut Resources) -> Result<Output, Error>` 加载随构建嵌入的模块。生产入口和回放共享执行路径，回放时注入测试时钟、探测与临时资源。

- [x] 写 `partial_open_pipe`，断言残缺输入不关管道也在 1500 ms 内返回。写 `denied_io` 断言敏感路径、未知导入、越界消息和无限计算均被拒绝。
- [x] 运行 `cargo test -p host` 确认宿主缺失时失败。
- [x] 实现资源配额、探测并发与清理、状态迁移、终端过滤和 CLI。让测试加载真实模块，逐项执行黄金和 corpus 回放。
- [x] **第一轮审查功能兼容。** 对照 34bd955 检查输出、数据兼容、各命令与语言，补缺失测试。修复后重跑全部回放，记录结果并提交。

### Task 4: 安装、更新与第二轮 review

**Files:** crates/host/src/{install,launcher}.rs、crates/host/tests/install.rs、skills/hud/SKILL.md、crates/tools/src/package.rs、.github/workflows/release.yml。

**Interfaces:** `install(root: &Path, args: &[String]) -> Result<Value, Error>`、`select(root: &Path, market: &str, target: &str) -> Option<PathBuf>`、`cargo run -p tools -- package`。

- [x] 写 `safe_settings` 断言无效 JSON 原字节保留，正常软链接仍指向原文件。写 `same_market` 断言同源 v2 损坏且异源 v3 正常时仍选同源 v1。
- [x] 运行 `cargo test -p host --test install` 确认失败。
- [x] 实现备份、替换保护、稳定入口、来源记录、校验、回退与按平台打包。修改 /hud 只读权限清单，保留写操作确认。仅生成发布包和补丁。
- [x] **第二轮审查安全与安装。** 检查宿主边界、异常路径、命令授权、环境脱敏和包来源。修复后在无 Node 的临时目录复测首次安装、旧版迁移、升级、回退和卸载后设置恢复，提交安装链路。

### Task 5: 维护、验证与第三轮 review

**Files:** crates/tools/src/{main,maintainer,verify,benchmark}.rs、crates/tools/tests/、.github/workflows/{ci,verify,maintain}.yml、ARCHITECTURE.md、CLAUDE.md、CONTRIBUTING.md、README.md、README.zh.md、maintainer/PLAYBOOK.md、docs/migration.md。

**Interfaces:** `cargo run -p tools -- verify`、`cargo run -p tools -- maintain <harness|apply|gate>`、`cargo run -p tools -- benchmark`。

- [x] 写 `gate_owner`、`budget`、`unsafe_outbox`，断言无精确审批时宿主变更不能放行、预算用尽即停、非法出站操作零请求。建立隔离的假 GitHub 和 Claude 服务。
- [x] 运行 `cargo test -p tools` 确认缺失的维护和验证命令报错。
- [x] 移植维护代理、预算、计分、验证器、架构约束、固定版本 Claude Code 端到端与截图。切换工作流和中英文说明。逐项核对原测试映射后删除受版本控制的 .js/.mjs/.ts、package*.json 和 tsconfig.json。
- [x] **第三轮审查整体交付。** 复核设计条目与完整差异，修复并重跑 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`、verify、benchmark 及 release 包冒烟。比对默认、Git、长会话中位数、P95 和峰值内存。分别列出通过、失败和未运行项目，提交工具、清理和审查记录。

## 计划复核与修订（2026-12-20）

已依据独立审查更新后续步骤。新工作树基线为 3dd6159，开发分支 rust-hud-tdd。以下细分任务取代原先笼统的收尾步骤。每个行为先增加能复现差异的测试，观察失败，再改代码、重跑、重构和提交。用户已明确授权连续实施。

- [x] Task 1 固定 128 份输入与 25 份原始语料，补测协议往返和基线重放说明。
- [x] Task 2 完成配置、命令、渲染和数据采集逻辑。已复核并修复旧版心跳误判、报告时区和分支数量上限。
- [x] Task 3a 在新工作树复跑 cargo test --locked -p host --test golden --test corpus。检查 Rust 工具链包含 wasm32-unknown-unknown。用解析后的字符串替换占位符，让反斜杠、引号也能往返。
- [x] Task 3b 在 crates/host/tests/security.rs 先覆盖外部用量覆盖设置、凭据和父目录软链接。修复 storage、lib，限制读写目标。增加撤销写入失败保留可恢复副本、Unix 后台子进程清理回归，核对原版行为并复审。
- [x] Task 4a 增补 Cargo.toml、Cargo.lock、crates/tools/{Cargo.toml,src/main.rs} 及 crates/host/src/{main,lib}.rs。先验证没有 install 时安装失败，再接入 install 与 launcher。验证三个 shell、空格路径、备份、--replace、失败回滚和旧数据复用。
- [x] Task 4b 用实际入口测试同源接管、跨市场拒绝、逐级回退、所有缓存失效时使用安装副本、独立安装不扫描、路径越界及递归拒绝。验证 5 个目标的包目录、根目录补丁、清单和校验和，缺包必须拒绝生成完整发行版。安全审查覆盖 PR 无发布凭据及二进制变更审批。
- [x] Task 5a 独立验证维护权限、预算、模拟服务、精确提交审批，未经批准的宿主变更应被拦截。
- [x] Task 5b 先用负例确认验证器拒绝未授权导入和失配清单，再测无网络锁定构建。Linux 端到端使用固定原生 Claude Code、回环模拟服务和 tmux，保留截图与 P95 < 300 ms 验收。
- [x] Task 5c 用相同输入采样默认、Git 和长会话，核对迁移表每条命令确实运行用例。清理旧语言文件，复测工作区和本机发布包，完成第三轮审查与修复，单列尚未运行的平台与外部环境限制。

复核说明：勾选表示实现与本机可执行检查已完成。跨平台实际运行、Linux 隔离账户和真实 CLI 联调单独记录在 [迁移报告](../../migration.md)，不能据此认定远端矩阵通过。

最终审查记录见[迁移报告](../../migration.md)。原始 25 份语料与黄金预期保持不变，新增 3 份用于夏令时、POSIX 时区别名和固定偏移的语料。
