# Contributing

Thanks for contributing to Claude HUD. This repo is small and fast-moving, so we optimize for clarity and quick review.

## Scope

The default HUD stays a local statusline with one line per category. New display stays opt-in unless it fixes a wrong default. Do not add onboarding steps.

We will not take:

- `extra-cmd` in `config.json`, or raw multiline extra-cmd output. The command stays on argv behind `CLAUDE_HUD_ALLOW_EXTRA_CMD`.
- Per-window `timeFormat` knobs. Use `display.timeFormat`.
- Per-metric color slots beyond the existing `colors.*` keys.
- Timer-based fade for Skills or MCP. Use `showTools`, `showSkills`, and `showMcp`.
- A hardcoded catalog of Anthropic-compatible proxies. Use `display.providerName`.
- OS disk or other system gauges. Use `extra-cmd`.
- A HUD-side guess for advisor or multi-iteration context double-count, or for local models that omit `context_window`. Those need a same-invocation stdin fixture from Claude Code.
- Direct OS access in `crates/logic`. Fixed probes belong in `crates/host/src/collector.rs`.

## Development

Use current stable Rust, Git and a temporary home for any manual installation tests.

```bash
rustup target add wasm32-unknown-unknown
cargo fetch --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --frozen -- -D warnings
cargo run --frozen -p tools -- verify
cargo build --frozen --release -p host
cargo run --frozen -p tools -- benchmark
```

The verifier checks manifests, the [architecture](ARCHITECTURE.md), compiled imports and all workspace tests. Run `cargo test --frozen -p host --test golden` on Unix to replay the complete golden set. The corpus is append-only. Preserve existing expectations and use deterministic clocks, temporary paths and local fakes. See [migration evidence](docs/migration.md) for the previous test entry points and benchmark procedure.

For the interactive Linux x86_64 test, follow [.github/workflows/verify.yml](.github/workflows/verify.yml). The verifier checks the fixed Claude Code archive digest, installs the plugin in a disposable home and runs tmux against a loopback API. It checks status text, latency and read-only skill permissions. The screenshot step captures the saved HTML inside the isolated namespace.

## Pull requests and releases

Explain the observed failure, include a regression test and describe the checks run. Keep owner changes separate where practical. The maintainer applies its permission policy to the exact revision under review.

For a single-platform marketplace, follow the [source build](README.md#build-from-source). Move the previous distribution aside before packaging. A manual [release workflow](.github/workflows/release.yml) builds all five targets at one commit, then assembles individual archives, a marketplace, a repository patch and checksums. Review the binary changes and manifests together in an owner-approved release PR before publishing. A version-only edit cannot deliver new binaries.

For release review, run `cargo run --frozen -p tools -- verify release target/distribution` after full assembly. The `marketplace` and `patch` directories must each contain all five targets. The verifier checks the file modes and link counts of Unix executables on Unix, package versions, target names and hashes. A per-platform package can instead be checked with `cargo run --frozen -p tools -- verify manifests target/distribution/aarch64-apple-darwin`.

If a system Cargo takes precedence over rustup, use `rustup run stable cargo` for the commands above. The host build invokes Cargo again to build the embedded module using the selected toolchain.
