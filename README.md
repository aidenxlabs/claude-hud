# Claude HUD

A Claude Code plugin that shows what's happening: context usage, rate limits, active tools, running agents, and todo progress, always visible below your input.

[![License](https://img.shields.io/github/license/aidenxlabs/claude-hud?v=2)](LICENSE)
[![Stars](https://img.shields.io/github/stars/aidenxlabs/claude-hud)](https://github.com/aidenxlabs/claude-hud/stargazers)

![Claude HUD in action](claude-hud-preview-5-2.png)

> 🌐 English | [中文文档](README.zh.md)

## Install

The [aidenxlabs/claude-hud](https://github.com/aidenxlabs/claude-hud) checkout contains source code. **Build the native plugin first, then register the generated directory.** Adding the GitHub repository directly leaves the HUD without its executable.

Run `claude --version` to check for Claude Code **2.1.260+**. Building from source requires Git and [stable Rust with rustup](https://rustup.rs/). If you already have a native package, skip to [Install the local plugin](#install-the-local-plugin). The installed HUD needs no Node.js, Rust toolchain or separate WebAssembly runtime.

<details>
<summary>Already have a claude-hud marketplace?</summary>

Run `claude plugin marketplace list` and check its source. If it already points to your build directory, follow [Updates](#updates). To switch from a different user-scoped installation, first save your current `statusLine` setting. Run the following only if you intend to remove that plugin and its marketplace. Skip the first command if the plugin is absent.

```sh
claude plugin uninstall claude-hud@claude-hud --keep-data
claude plugin marketplace remove claude-hud --scope user
```

</details>

### Build from source

**macOS and Linux** support arm64 and x86_64. For WSL, run these commands inside your Linux distribution. Use a terminal where `rustc` and `cargo` come from rustup. Stop if any step fails.

```bash
git clone https://github.com/aidenxlabs/claude-hud.git
cd claude-hud
target=$(rustc -vV | awk '/^host:/ {print $2}')
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target "$target"
cargo run --frozen -p tools -- package --target "$target"
cd "target/distribution/$target"
```

<details>
<summary>Windows x86_64 · PowerShell</summary>

Install the MSVC Rust toolchain and Visual Studio Build Tools with Desktop development with C++. Run these commands in PowerShell.

```powershell
git clone https://github.com/aidenxlabs/claude-hud.git
cd claude-hud
$target = "x86_64-pc-windows-msvc"
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo build --frozen --release -p host --target "$target"
cargo run --frozen -p tools -- package --target "$target"
cd "target/distribution/$target"
```

</details>

### Install the local plugin

The final `cd` takes you to the plugin directory. If you already have a package for your platform, skip the build, extract it to a permanent location and open the directory containing `.claude-plugin/`, `skills/` and `bin/`.

Run the following from that directory. `"$PWD"` passes its absolute path.

```sh
claude plugin marketplace add "$PWD"
claude plugin install claude-hud@claude-hud
claude plugin list
```

### Activate the status line

Check that `claude plugin list` shows `claude-hud@claude-hud` as enabled. Open a Claude Code session. In an existing session, run `/reload-plugins` first. Then run the [plugin skill](https://code.claude.com/docs/en/skills) and approve the setup when prompted.

```text
/claude-hud:hud
```

If the short name `/hud` is available, it works too. Send a message and look for the model and context usage below the input. If the HUD stays blank, run `/claude-hud:hud check my status line`. A missing executable usually means the marketplace points to the source checkout or the wrong platform directory.

### Updates

Keep the registered directory in place. Before running `cargo clean`, remember that it removes `target/distribution/` as well.

For a source install, run `git pull --ff-only` from the repository root, move the old `target/distribution/<target>` directory aside, and repeat the build commands from the `target` assignment through `package`. The packager refuses to overwrite an existing directory. For an archive, replace the extracted contents at the same path. Start a new session or run `/reload-plugins`, then ask `/claude-hud:hud` to reinstall the native status line. Keep the previous package until the new one works.

**Migrating from the legacy launcher?** Install once through the skill to reuse your configuration and cost history. If another status line is configured, check its command before approving replacement.

**Rollback and removal.** If settings already existed, the installer reports a `backupPath`. Restore just the old `statusLine` entry in `~/.claude/settings.json`, or remove that entry if the HUD added it. Use `$CLAUDE_CONFIG_DIR` in place of `~/.claude` if set. Uninstalling the plugin alone leaves the installed status line in place. To remove the plugin and marketplace too, use the two removal commands above.

## What You See

The default gives each category its own line:

```
[Opus] │ my-project git:(main*)
Context █████░░░░░ 45%
Usage ██░░░░░░░░ 25% (resets in 1h 30m)
```

- **Line 1**: model, a provider label when one is detected (`Bedrock`, `Vertex`, `MiniMax`), project path, and git branch.
- **Line 2**: context used (green, then yellow, then red as it fills).
- **Line 3**: your subscriber rate limits.

To put context and usage back on one line, set `display.mergeGroups` to `[["context","usage"]]`.

Optional lines include tools, agents and todos, plus about a hundred other options:

```
◐ Edit: auth.rs | ✓ Read ×3 | ✓ Grep ×2        ← tools
◐ explore [haiku]: Finding auth code (2m 15s)    ← agents
▸ Fix authentication bug (2/5)                   ← todos
```

## Change It, Fix It, Report It

Ask Claude, or type `/claude-hud:hud` and say what you want: "show tool activity", "use the compact layout", "the HUD is blank", "the context bar looks wrong". Claude looks up the options, shows you a preview, and saves the change once you approve it. The skill also undoes the last change, replays the last real render to explain what you see, and, for a real bug, writes a scrubbed report that you read in full before anything is filed.

Settings live in `~/.claude/plugins/claude-hud/config.json` (under `$CLAUDE_CONFIG_DIR` if set). To turn the HUD off for one session, start Claude Code with `CLAUDE_HUD_DISABLE=1`.

## Security

The native Rust host runs display logic in embedded WebAssembly. It reads Claude Code input, settings and transcripts, runs bounded Git, jj and memory probes, and filters terminal controls. Normal refreshes work offline. The launcher checks target, version and SHA-256 before using a cached package from the installed marketplace. It falls back to a working copy on corruption. Install only from trusted sources. Checksums alone cannot authenticate a publisher.

`--extra-cmd` runs a shell command on every refresh and puts its output on the first line. It is ignored unless `CLAUDE_HUD_ALLOW_EXTRA_CMD=1` is set in the HUD's environment. Treat it as arbitrary code execution and never use a command from an untrusted source.

For testing and releases, see the [contributing guide](CONTRIBUTING.md).

## License

MIT. See [LICENSE](LICENSE).

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=aidenxlabs/claude-hud&type=Date)](https://star-history.com/#aidenxlabs/claude-hud&Date)
