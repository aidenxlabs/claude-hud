# Claude HUD

一个 Claude Code 插件，常驻在输入框下方，实时显示上下文用量、使用率限制、正在运行的工具、子代理以及待办进度。

[![License](https://img.shields.io/github/license/aidenxlabs/claude-hud?v=2)](LICENSE)
[![Stars](https://img.shields.io/github/stars/aidenxlabs/claude-hud)](https://github.com/aidenxlabs/claude-hud/stargazers)

![Claude HUD 运行效果](claude-hud-preview-5-2.png)

> 🌐 [English](README.md) | 中文文档

## 安装

[aidenxlabs/claude-hud](https://github.com/aidenxlabs/claude-hud) 仓库只包含源码。**请先下载安装包或构建本机插件，再把所在目录添加为本地插件市场。** 直接把 GitHub 仓库添加为市场会缺少状态栏所需的可执行文件。

用 `claude --version` 确认 Claude Code 版本为 **2.1.260 或更高**。从源码构建需要 Git 和[通过 rustup 安装的稳定版 Rust](https://rustup.rs/)。使用下载的安装包则两者都不需要。安装完成后，HUD 运行时无需 Node.js、Rust 工具链或独立的 WebAssembly 运行时。

<details>
<summary>已经添加过名为 claude-hud 的插件市场？</summary>

运行 `claude plugin marketplace list` 查看来源。如果已指向 `~/.claude/plugins/claude-hud/package`，请直接看[更新](#更新)。如果指向以前的安装包或构建目录，例如 `~/.claude-hud/` 或 `target/distribution/`，请按下面的步骤重新安装一次。添加新目录后会替换原来的位置，配置会保留。如果要从其他用户级安装切换过来，先保存当前的 `statusLine` 设置。仅在确定要移除原插件和同名市场时执行以下命令。尚未安装插件时跳过第一条。

```sh
claude plugin uninstall claude-hud@claude-hud --keep-data
claude plugin marketplace remove claude-hud --scope user
```

</details>

### 下载安装包

[Releases 页面](https://github.com/aidenxlabs/claude-hud/releases/latest)为每个平台提供一个压缩包。把 `target` 设为你的平台：

| 平台 | `target` |
| --- | --- |
| macOS，Apple 芯片 | `aarch64-apple-darwin` |
| macOS，Intel | `x86_64-apple-darwin` |
| Linux，arm64 | `aarch64-unknown-linux-gnu` |
| Linux，x86_64 | `x86_64-unknown-linux-gnu` |
| Windows，x86_64 | `x86_64-pc-windows-msvc` |

Linux 安装包对 glibc 版本有要求：x86_64 需要 2.34 或更高（如 Ubuntu 22.04、Debian 12），arm64 需要 2.39 或更高（如 Ubuntu 24.04、Debian 13）。更旧的系统请[从源码构建](#从源码构建)。

在 macOS 和 Linux 上，执行以下命令下载、校验并解压到 Claude Code 的目录下。Linux 请把 `shasum -a 256 -c -` 换成 `sha256sum -c -`。

```bash
target=aarch64-apple-darwin
url=https://github.com/aidenxlabs/claude-hud/releases/latest/download
package="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/plugins/claude-hud/package"
mkdir -p "$package"
cd "$package"
curl -fLO "$url/$target.tar.gz"
curl -fLO "$url/SHA256SUMS"
grep "$target" SHA256SUMS | shasum -a 256 -c -
tar -xzf "$target.tar.gz"
```

macOS 安装包没有 Apple 开发者签名。用浏览器下载的文件可能会被系统拦截，请按上面的方式用 `curl` 下载。

<details>
<summary>Windows x86_64 · PowerShell</summary>

```powershell
$target = "x86_64-pc-windows-msvc"
$url = "https://github.com/aidenxlabs/claude-hud/releases/latest/download"
$config = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { "$HOME/.claude" }
$package = "$config/plugins/claude-hud/package"
New-Item -ItemType Directory -Force $package | Out-Null
cd $package
Invoke-WebRequest "$url/$target.tar.gz" -OutFile "$target.tar.gz"
Invoke-WebRequest "$url/SHA256SUMS" -OutFile SHA256SUMS
(Get-FileHash "$target.tar.gz").Hash
Select-String $target SHA256SUMS
tar -xzf "$target.tar.gz"
```

两个哈希值必须一致，不区分大小写。

</details>

然后继续[安装本地插件](#安装本地插件)。

### 从源码构建

**macOS 和 Linux** 支持 arm64 与 x86_64。使用 WSL 时，请在 Linux 发行版内执行。确保终端里的 `rustc` 和 `cargo` 来自 rustup。任一步骤报错时，请先解决错误再继续。

```bash
git clone https://github.com/aidenxlabs/claude-hud.git
cd claude-hud
target=$(rustc -vV | awk '/^host:/ {print $2}')
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target "$target"
cargo run --frozen -p tools -- package --target "$target"
package="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/plugins/claude-hud/package"
mkdir -p "$package"
cp -R "target/distribution/$target/." "$package/"
cd "$package"
```

<details>
<summary>Windows x86_64 · PowerShell</summary>

先安装 MSVC 版 Rust 工具链和 Visual Studio Build Tools，勾选“使用 C++ 的桌面开发”。在 PowerShell 中执行以下命令。

```powershell
git clone https://github.com/aidenxlabs/claude-hud.git
cd claude-hud
$target = "x86_64-pc-windows-msvc"
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target "$target"
cargo run --frozen -p tools -- package --target "$target"
$config = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { "$HOME/.claude" }
$package = "$config/plugins/claude-hud/package"
New-Item -ItemType Directory -Force $package | Out-Null
Copy-Item -Recurse -Force "target/distribution/$target/*" $package
cd $package
```

</details>

### 安装本地插件

上面两种方式都会把插件放到 `~/.claude/plugins/claude-hud/package`（设置了 `$CLAUDE_CONFIG_DIR` 时，放到该目录下的对应位置），并进入这个目录。其中包含 `.claude-plugin/`、`skills/` 和 `bin/`。

在该目录执行以下命令。`"$PWD"` 会传入当前目录的绝对路径。

```sh
claude plugin marketplace add "$PWD"
claude plugin install claude-hud@claude-hud
claude plugin list
```

### 启用状态栏

确认 `claude plugin list` 显示 `claude-hud@claude-hud` 已启用。打开 Claude Code，如果已有会话，先执行 `/reload-plugins`。然后运行[插件技能](https://code.claude.com/docs/en/skills)，根据提示确认安装。

```text
/claude-hud:hud
```

如果命令列表中有 `/hud`，也可以使用这个简写。发送一条消息，输入框下方应出现模型名称和上下文用量。如果没有显示，执行 `/claude-hud:hud 检查状态栏`。如提示缺少可执行文件，请检查市场路径是否误指向源码根目录或其他平台的安装包。

### 更新

Claude Code 从 `~/.claude/plugins/claude-hud/package` 读取插件，请保留这个目录。更新时先把它移到别处，例如改名为 `package.old`，不要直接覆盖。

从源码安装时，回到仓库根目录运行 `git pull --ff-only`，删除原来的 `target/distribution/<target>` 目录，再从设置 `target` 变量开始重新执行后面的构建命令。打包工具会拒绝覆盖已有目录。使用安装包时，重新执行下载命令。新开会话或执行 `/reload-plugins`，再通过 `/claude-hud:hud 重新安装状态栏` 更新本机启动器。确认新版正常后再删除 `package.old`。

**从旧版启动器迁移时**，通过插件技能执行一次安装即可沿用原配置和费用记录。如果已有其他状态栏，确认原命令后再决定是否替换。

**回退与卸载时**，如果原来已有设置文件，安装结果中的 `backupPath` 会给出备份路径。只恢复 `~/.claude/settings.json` 中原来的 `statusLine` 字段。如果该字段是 HUD 新增的，删除该字段即可。设置了 `CLAUDE_CONFIG_DIR` 时，请使用该目录下的 `settings.json`。仅卸载插件会保留已安装的状态栏。如需同时移除插件和市场，再执行上方的两条移除命令，然后删除 `~/.claude/plugins/claude-hud/package`。

## 显示效果

默认每个类别单独占一行：

```
[Opus] │ my-project git:(main*)
Context █████░░░░░ 45%
Usage ██░░░░░░░░ 25% (resets in 1h 30m)
```

- **第 1 行**：模型、检测到时的提供商标签（`Bedrock`、`Vertex`、`MiniMax`）、项目路径和 git 分支。
- **第 2 行**：上下文用量（随占用依次变为绿、黄、红）。
- **第 3 行**：订阅用户的使用率限制。

如需把上下文和使用率放回同一行，把 `display.mergeGroups` 设为 `[["context","usage"]]`。

可选行包括工具、子代理和待办，此外还有大约一百个选项：

```
◐ Edit: auth.rs | ✓ Read ×3 | ✓ Grep ×2        ← 工具
◐ explore [haiku]: Finding auth code (2m 15s)    ← 子代理
▸ Fix authentication bug (2/5)                   ← 待办
```

## 修改、修复与反馈

直接告诉 Claude，或输入 `/claude-hud:hud` 并说明你想要什么：“显示工具活动”、“使用紧凑布局”、“HUD 是空白的”、“上下文条看起来不对”。Claude 会查找相关选项，给你看预览，并在你同意后保存修改。该技能还可以撤销上一次修改，重放最近一次真实渲染来解释你看到的内容；如果确实是 bug，它会生成一份脱敏报告，你完整读过之后才会提交。

设置保存在 `~/.claude/plugins/claude-hud/config.json`（如设置了 `$CLAUDE_CONFIG_DIR` 则在其下）。要在某个会话中关闭 HUD，用 `CLAUDE_HUD_DISABLE=1` 启动 Claude Code。

## 安全

Rust 宿主在内嵌的 WebAssembly 环境中运行显示逻辑。它读取 Claude Code 输入、配置和会话记录，执行受限的 Git、jj 与内存探测，并过滤终端控制字符。正常刷新无需联网。启动器校验同源缓存包的目标平台、版本和 SHA-256，损坏时回退到可用版本。请只安装可信来源的包，校验和无法证明发布者身份。

`--extra-cmd` 会在每次刷新时运行一条 shell 命令，并把输出显示在第一行。除非 HUD 的环境中设置了 `CLAUDE_HUD_ALLOW_EXTRA_CMD=1`，否则它会被忽略。请把它视为任意代码执行，切勿使用来源不可信的命令。

构建验证和发布流程见[贡献指南](CONTRIBUTING.md)。

## 许可证

MIT，参见 [LICENSE](LICENSE)。

## Star 历史

[![Star History Chart](https://api.star-history.com/svg?repos=aidenxlabs/claude-hud&type=Date)](https://star-history.com/#aidenxlabs/claude-hud&Date)
