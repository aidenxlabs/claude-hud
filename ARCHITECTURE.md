# Claude HUD architecture

The status line starts a native executable. Its Rust host runs an embedded WebAssembly module under wasmi. A refresh uses local data and has no network dependency.

## Cargo dependencies within the workspace

```mermaid
graph TD
    host --> protocol
    logic --> protocol
    tools
```

The host build script builds logic for wasm32-unknown-unknown offline with the lockfile and embeds the resulting bytes. Only tests compile the logic for local execution. Cargo automatic binary, example, benchmark and build script discovery are disabled in the guest. The tools executable is separate from the plugin.

## Runtime boundary

1. The native launcher resolves the installed marketplace, validates a matching target and version, and checks the binary digest. The stable copy is its own fallback. The installation path, source metadata and Claude Code settings remain host-owned.
2. The host bounds stdin, prepares the clock, terminal columns and command arguments, and validates resources against the user's configuration. An input or transcript is data, never a command. Only an explicitly opted-in extra command may invoke a user shell.
3. The Wasm instance has bounded memory and instruction fuel. Its two function imports are hud.ask and hud.receive. No WASI is linked. The protocol crate defines requests, input, output and JSON facts. The host selects paths and manages probes, caches and the cost ledger. It checks requested actions independently of guest configuration.
4. Logic applies settings, accounts for session data and renders text. The host filters terminal output and applies validated writes for the current command. Replay tests supply clocks and facts through the same Wasm entry point.

## Ownership and verification

Host code, protocol, build inputs, manifests, binaries, the skill, workflows, tools and guest interface require owner review. The maintainer checks paths and approval against the exact head commit. See [the playbook](maintainer/PLAYBOOK.md). The verification tool checks this graph, the compiled imports, package versions and the workspace suites. The platform matrix also exercises the installed program. See [developer commands](CONTRIBUTING.md).
