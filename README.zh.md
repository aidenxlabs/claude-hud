# Claude HUD

一个 Claude Code 插件，常驻在输入框下方，实时显示上下文用量、使用率限制、正在运行的工具、子代理以及待办进度。

[![License](https://img.shields.io/github/license/jarrodwatts/claude-hud?v=2)](LICENSE)
[![Stars](https://img.shields.io/github/stars/jarrodwatts/claude-hud)](https://github.com/jarrodwatts/claude-hud/stargazers)

![Claude HUD 运行效果](claude-hud-preview-5-2.png)

> 🌐 [English](README.md) | 中文文档

## 安装

使用已包含原生程序的市场版本。在 Claude Code 中运行以下命令。本地试用时，将第一行的仓库名换成解压后插件目录的绝对路径。

```
/plugin marketplace add jarrodwatts/claude-hud
/plugin install claude-hud
/reload-plugins
/hud
```

**从旧版升级时，请重新运行一次 `/hud`。** 它会检查环境，在确认后将状态栏迁移到固定的本机程序，保留原配置、费用记录与撤销文件。安装结果中的 `backupPath` 指向已存在设置的备份。如需回退，从备份恢复 `statusLine` 字段，保留其他新设置。

<details>
<summary><strong>更喜欢用终端？</strong></summary>

```bash
claude plugin marketplace add jarrodwatts/claude-hud
claude plugin install claude-hud@claude-hud
```

然后在会话中运行 `/reload-plugins` 和 `/hud`。

</details>

**更新：** 默认情况下，Claude Code 不会自动更新第三方插件。要开启自动更新，运行 `/plugin`，打开 **Marketplaces**，选择 **claude-hud**，然后选择 **Enable auto-update**。也可以手动运行 `claude plugin marketplace update claude-hud` 和 `claude plugin update claude-hud@claude-hud`，然后运行 `/reload-plugins`。同一市场的后续升级无需重新设置。独立安装或切换来源时需要重新运行 `install`。

## 显示效果

默认显示两行：

```
[Opus] │ my-project git:(main*)
Context █████░░░░░ 45% │ Usage ██░░░░░░░░ 25% (resets in 1h 30m)
```

- **第 1 行**：模型、检测到时的提供商标签（`Bedrock`、`Vertex`、`MiniMax`）、项目路径和 git 分支。
- **第 2 行**：上下文用量（随占用依次变为绿、黄、红）以及订阅用户的使用率限制。

可选行包括工具、子代理和待办，此外还有大约一百个选项：

```
◐ Edit: auth.rs | ✓ Read ×3 | ✓ Grep ×2        ← 工具
◐ explore [haiku]: Finding auth code (2m 15s)    ← 子代理
▸ Fix authentication bug (2/5)                   ← 待办
```

## 修改、修复与反馈

直接告诉 Claude，或输入 `/hud` 并说明你想要什么：“显示工具活动”、“使用紧凑布局”、“HUD 是空白的”、“上下文条看起来不对”。Claude 会查找相关选项，给你看预览，并在你同意后保存修改。`/hud` 还可以撤销上一次修改，重放最近一次真实渲染来解释你看到的内容；如果确实是 bug，它会生成一份脱敏报告，你完整读过之后才会提交。

设置保存在 `~/.claude/plugins/claude-hud/config.json`（如设置了 `$CLAUDE_CONFIG_DIR` 则在其下）。要在某个会话中关闭 HUD，用 `CLAUDE_HUD_DISABLE=1` 启动 Claude Code。

## 安全

Rust 宿主在内嵌的 WebAssembly 环境中运行显示逻辑。它读取 Claude Code 输入、配置和会话记录，执行受限的 Git、jj 与内存探测，并过滤终端控制字符。正常刷新无需联网。启动器校验同源缓存包的目标平台、版本和 SHA-256，损坏时回退到可用版本。请只安装可信来源的包，校验和无法证明发布者身份。

`--extra-cmd` 会在每次刷新时运行一条 shell 命令，并把输出显示在第一行。除非 HUD 的环境中设置了 `CLAUDE_HUD_ALLOW_EXTRA_CMD=1`，否则它会被忽略。请把它视为任意代码执行，切勿使用来源不可信的命令。

## 运行环境要求

- Claude Code v2.1.260 或更高版本
- macOS 或 Linux（arm64、x86_64），Windows x86_64。WSL 使用 Linux 包。
- 安装发行包后无需另外安装运行时或编译器。

## 从源码构建

源码检出需要 Rust stable。下例构建 macOS arm64 包，其他平台请替换为对应 Rust 目标。生成的本地市场位于 `target/distribution/<target>`。

```bash
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target aarch64-apple-darwin
cargo run --frozen -p tools -- package --target aarch64-apple-darwin
```

参见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

MIT，参见 [LICENSE](LICENSE)。

## Star 历史

[![Star History Chart](https://api.star-history.com/svg?repos=jarrodwatts/claude-hud&type=Date)](https://star-history.com/#jarrodwatts/claude-hud&Date)
