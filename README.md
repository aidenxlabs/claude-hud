# Claude HUD

A Claude Code plugin that shows what's happening: context usage, rate limits, active tools, running agents, and todo progress, always visible below your input.

[![License](https://img.shields.io/github/license/jarrodwatts/claude-hud?v=2)](LICENSE)
[![Stars](https://img.shields.io/github/stars/jarrodwatts/claude-hud)](https://github.com/jarrodwatts/claude-hud/stargazers)

![Claude HUD in action](claude-hud-preview-5-2.png)

> 🌐 English | [中文文档](README.zh.md)

## Install

Use a marketplace release that includes native binaries. To try a local build, replace the repository name on the first line with the absolute path to the unpacked plugin directory.

```
/plugin marketplace add jarrodwatts/claude-hud
/plugin install claude-hud
/reload-plugins
/hud
```

**Run `/hud` once after upgrading from the legacy launcher.** It checks the installation and asks before pointing your status line at a stable native executable. Your configuration, cost history and undo file stay in place. When settings already exist, the installer reports their backup in `backupPath`. To roll back, restore the `statusLine` field from that backup, keeping any subsequent unrelated changes.

<details>
<summary><strong>Prefer the terminal?</strong></summary>

```bash
claude plugin marketplace add jarrodwatts/claude-hud
claude plugin install claude-hud@claude-hud
```

Then run `/reload-plugins` and `/hud` inside a session.

</details>

**Updates:** Claude Code doesn't auto-update third-party plugins by default. To turn it on, run `/plugin`, open **Marketplaces**, select **claude-hud**, and choose **Enable auto-update**. Or update by hand with `claude plugin marketplace update claude-hud` and `claude plugin update claude-hud@claude-hud`, then `/reload-plugins`. Subsequent updates use verified packages from the original marketplace. Standalone builds and marketplace changes require another `install`.

## What You See

The default is two lines:

```
[Opus] │ my-project git:(main*)
Context █████░░░░░ 45% │ Usage ██░░░░░░░░ 25% (resets in 1h 30m)
```

- **Line 1**: model, a provider label when one is detected (`Bedrock`, `Vertex`, `MiniMax`), project path, and git branch.
- **Line 2**: context used (green, then yellow, then red as it fills) and your subscriber rate limits.

Optional lines include tools, agents and todos, plus about a hundred other options:

```
◐ Edit: auth.rs | ✓ Read ×3 | ✓ Grep ×2        ← tools
◐ explore [haiku]: Finding auth code (2m 15s)    ← agents
▸ Fix authentication bug (2/5)                   ← todos
```

## Change It, Fix It, Report It

Ask Claude, or type `/hud` and say what you want: "show tool activity", "use the compact layout", "the HUD is blank", "the context bar looks wrong". Claude looks up the options, shows you a preview, and saves the change once you approve it. `/hud` also undoes the last change, replays the last real render to explain what you see, and, for a real bug, writes a scrubbed report that you read in full before anything is filed.

Settings live in `~/.claude/plugins/claude-hud/config.json` (under `$CLAUDE_CONFIG_DIR` if set). To turn the HUD off for one session, start Claude Code with `CLAUDE_HUD_DISABLE=1`.

## Security

The native Rust host runs display logic in embedded WebAssembly. It reads Claude Code input, settings and transcripts, runs bounded Git, jj and memory probes, and filters terminal controls. Normal refreshes work offline. The launcher checks target, version and SHA-256 before using a cached package from the installed marketplace. It falls back to a working copy on corruption. Install only from trusted sources. Checksums alone cannot authenticate a publisher.

`--extra-cmd` runs a shell command on every refresh and puts its output on the first line. It is ignored unless `CLAUDE_HUD_ALLOW_EXTRA_CMD=1` is set in the HUD's environment. Treat it as arbitrary code execution and never use a command from an untrusted source.

## Requirements

- Claude Code v2.1.260 or later
- macOS or Linux on arm64 or x86_64, or Windows x86_64. Use Linux binaries under WSL.
- A packaged release needs no additional runtime or compiler.

## Build from source

Use stable Rust. This example creates a macOS arm64 package in `target/distribution/aarch64-apple-darwin`. Substitute your native target on other platforms.

```bash
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target aarch64-apple-darwin
cargo run --frozen -p tools -- package --target aarch64-apple-darwin
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT. See [LICENSE](LICENSE).

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=jarrodwatts/claude-hud&type=Date)](https://star-history.com/#jarrodwatts/claude-hud&Date)
