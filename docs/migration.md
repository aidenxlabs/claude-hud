# Rust migration baseline

The behavior baseline is Claude HUD v0.23.0 at commit `34bd955`. The
legacy suite ran on macOS arm64 with Node v26.12.1. The full suite rerun
passed 479 tests, with five skipped because jj was unavailable. The first
run passed 477 and skipped five, with an intermittent Git dirty flag
failure in a golden subtest and its enclosing golden test. Separate
legacy runs passed all 128 golden cases, all 25 corpus cases, and the
architecture check.

## Cold startup

Measured on the same macOS arm64 machine with `COLUMNS=100`, `TZ=UTC`,
one warmup and 20 fresh process launches per scenario. Durations are
wall-clock milliseconds and peak RSS is the maximum reported by
macOS `/usr/bin/time -l`.

| Legacy scenario | Median (ms) | P95 (ms) | Peak RSS (bytes) |
| --- | ---: | ---: | ---: |
| Default status line | 273.7 | 297.0 | 55,050,240 |
| Git status in an initialized `main` worktree | 269.5 | 292.0 | 55,050,240 |
| Long transcript with tools and agents enabled | 279.8 | 322.9 | 56,246,272 |

Use a fresh temporary directory as `HOME` and create an empty
`<home>/project` as the working directory. Inherit `PATH` and set
`CLAUDE_CONFIG_DIR=<home>/.claude`, `TZ=UTC`, `LANG=en_US.UTF-8`,
`COLUMNS=100`, `GIT_CONFIG_NOSYSTEM=1`, and
`GIT_CONFIG_GLOBAL=/dev/null`. Supply this JSON on stdin to
`/usr/bin/time -l node <repo>/hud.mjs`, substituting the absolute
working directory for `<project>`.

```json
{"model":{"display_name":"Opus"},"cwd":"<project>","context_window":{"used_percentage":45,"context_window_size":200000}}
```

For the Git scenario, run `git init -q -b main` in the working directory
with the same environment. The long scenario uses the same Git setup and
adds `"transcript_path":"<home>/session.jsonl"` to stdin. To make that
file, concatenate 500 copies of the raw bytes of
`tests/golden/transcript.jsonl`, appending one LF after each copy. Set
`<home>/.claude/plugins/claude-hud/config.json` to
`{"display":{"showTools":true,"showAgents":true}}`.

For each scenario, run one warmup and discard it, then collect 20
wall-clock measurements and maximum resident set size values. Sort the
durations ascending, average the 10th and 11th values for the median,
and use the 19th value for P95 (`sorted[18]` with zero-based indexes).
Take the highest RSS of the 20 launches. Replay the same setup and inputs
when measuring the native program.

## Golden replay

`tests/golden/cases.json` preserves the order and JSON values emitted by
the baseline `tests/golden/cases.mjs`, with the fixture clock
(`2026-10-01T12:00:00Z`) stored as `now` in Unix epoch milliseconds on
each case. Resolve a fresh temporary directory to its real path as
`<BASE>`. Set `HOME=<BASE>/home`, `CLAUDE_CONFIG_DIR=<HOME>/.claude`,
`TZ=UTC`, `LANG=en_US.UTF-8`, and `LC_ALL=en_US.UTF-8`. Inherit
`PATH` and use `GIT_CONFIG_NOSYSTEM=1` and
`GIT_CONFIG_GLOBAL=/dev/null`. Set `COLUMNS` only when the case has
`columns`.

Create the project under `<HOME>/dev` and launch with that project as
the working directory. The default basename is `my-project`, and
`projectName` overrides it. Copy the source transcript fixture
(`transcript.jsonl` by default, or the case's `transcript` filename)
to `<HOME>/.claude/projects/golden/transcript.jsonl`. Replace
`<PROJECT>` and `<TRANSCRIPT>` in stdin with the absolute project and
transcript paths. Write the optional `config` JSON to
`<HOME>/.claude/plugins/claude-hud/config.json`.

For any `git` state, initialize `main` and make an empty initial
commit. Use `Golden <golden@example.com>` as the commit identity. Leave
the repository as-is for `clean`. For `dirty`, commit `tracked.txt`
with `one\n`, then change it to `one\ntwo\nthree\n` and add an
untracked `untracked.txt` containing `new\n`. For `ahead`, create a
bare remote beside the project, add it as `origin`, push `main` and
set upstream tracking, then make two empty local commits.

Normalize the temporary directory and its file URL to `<BASE>` and
`file://<BASE>`. Record ESC as `\e`, NBSP as `<NBSP>`, and trim the
end of stdout before comparing with the original `expected.txt`.
`cargo test -p protocol golden_names` checks the fixture count and
order against that file. The host golden suite owns byte-for-byte output
comparison after normalization. The host corpus suite replays the 25
original append-only JSON fixtures under `tests/corpus/`.

## Legacy test coverage map

This table assigns the Rust test entry points for migrating each legacy
test file. Use the named behavior to locate the corresponding tests
within each target. This is a behavioral map, not an assertion-by-assertion equivalence claim.

| Legacy file under `tests/` | Rust test entry | Behavior to preserve |
| --- | --- | --- |
| `ansi.test.js` | `cargo test -p logic --test render` | Visible width, ANSI skipping, cell width, wrapping |
| `auth.test.js` | `cargo test -p logic --test data` | Account tier, identity fallback and API key presence |
| `cage.test.js` | `cargo test -p host --test security` | Resource grants, legacy state migration and denial of out-of-scope access |
| `commands.test.js` | `cargo test -p logic --test commands` and `cargo test -p host` | Doctor, schema, preview, set, undo, reports and persistence |
| `config-reader.test.js` | `cargo test -p host` | Project and global config counts, overrides and deduplication |
| `config.test.js` | `cargo test -p logic --test config` | Defaults, merging, validation, and all schema keys |
| `daily-cost.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | Session deltas, time buckets and cost ledger persistence |
| `effort.test.js` | `cargo test -p logic --test data` | Symbols, ultracode and escape removal |
| `external-usage.test.js` | `cargo test -p host --test security` and `cargo test -p logic --test data` | Freshness, authorized paths and usage snapshot I/O |
| `extra-cmd.test.js` | `cargo test -p host --test security` | Opt-in, invocation, output parsing and limits |
| `format-reset-time.test.js` | `cargo test -p logic --test render` | Relative and absolute reset formats |
| `git-runner.test.js` | `cargo test -p host` | Subprocess conditions, timeout and child tree cleanup |
| `git.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | Porcelain parsing, refs, diffs, remote URLs and Git probes |
| `golden.test.js` | `cargo test -p host --test golden` and `cargo test -p protocol golden_names` | Golden case order and all 128 rendered outputs |
| `hud.test.js` | `cargo test -p host` and `cargo test -p logic --test render` | Refresh entry point, disabled HUD, malformed input, rule grants and session time |
| `hyperlinks.test.js` | `cargo test -p logic --test render` and `cargo test -p host --test security` | Platform-specific file URLs and allowed terminal links |
| `i18n.test.js` | `cargo test -p logic --test render` | Locale keys, aliases, patterns and cell widths |
| `install.test.js` | `cargo test -p host --test install` | Status line settings, launcher, paths, versions and fallback |
| `integration.test.js` | `cargo test -p host --test golden` and `cargo test -p host --test corpus` | End-to-end rendering with transcripts, settings and workspace paths |
| `jj.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | jj parsing, detection, dirty and conflict facts, and Git fallback |
| `memory-coverage.test.js` | `cargo test -p logic --test data` | Missing, invalid and bounded memory values |
| `memory.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | Host memory accounting and platform probe formats |
| `prompt-cache.test.js` | `cargo test -p logic --test render` | Cache visibility, TTL, expiration and warning labels |
| `render.test.js` | `cargo test -p logic --test render` and `cargo test -p host --test golden` | Expanded and compact layout, colors, ordering and values |
| `speed.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | Completed-turn speed, samples and saved speed state |
| `stdin.test.js` | `cargo test -p host --test stdin` and `cargo test -p logic --test data` | Streaming JSON, first byte and idle deadlines, context normalization |
| `terminal.test.js` | `cargo test -p host` | Terminal width precedence, validation and bounds |
| `transcript.test.js` | `cargo test -p logic --test data` and `cargo test -p host` | Event parsing, deduplication, cursors, rotation and truncation |
| `truncate.test.js` | `cargo test -p logic --test render` | Grapheme-preserving truncation |
| `usage-pace.test.js` | `cargo test -p logic --test data` | Window projections, grades and missing data |

## Native measurements and reproduction

Build the release host and run `cargo run --frozen -p tools -- benchmark`. Measurements below use the same machine, input and process sampling policy described above. They include process startup and exit with a warm filesystem cache. RSS is the largest sampled value. The first sample in each scene is measured separately and excluded from the percentiles.

| Rust 0.24.0 scenario | Median (ms) | P95 (ms) | Peak RSS (bytes) |
| --- | ---: | ---: | ---: |
| Default status line | 46.1 | 58.6 | 22,609,920 |
| Git status | 50.2 | 53.4 | 22,609,920 |
| Long transcript | 63.7 | 67.7 | 22,921,216 |

The first invocation of this fresh native build took 869 ms. Reading and indexing the 3.8 MB log for the first time took 1,075 ms. A preliminary long-log run during concurrent builds reached P95 323.4 ms. The table reports the final run with builds and tests scheduled separately. No comparable first-use sample was captured for the legacy build. The installed Linux command has a separate P95 limit of 300 ms in the interactive job.

## Review and verification record

The design uses the precompiled native option. The implementation plan was independently reviewed before work continued in the new `rust-hud-tdd` checkout. The migration is split by subsystem, with test-first changes and integration checks at the host boundary. Direct JSON responses preserve the original recorded facts. This keeps the wire format compatible but requires consumers to check each fact's shape.

1. **Compatibility.** Checked the wire round trip, schema, commands, rendering, time zones and replay against the baseline. Fixed stale heartbeat diagnostics, branch limits, escaped project paths and local time handling. 128 original golden expectations and 25 original corpus files pass on macOS. The 30 historical test filenames each map to a Rust target with at least one actual test. The suites consolidate cases, so their test counts are different.
2. **Host, installation and updates.** Fixed snapshot target isolation, rollback on failed undo, probe cleanup, directory handles, shell quoting, legacy detection and the delegation deadline. The five installation review findings were independently rechecked. An unpacked arm64 macOS build passed with an empty PATH and a temporary home containing spaces. This exercised legacy migration, actual status line execution, diagnostics, schema, preview, report, set, undo, missing-cache fallback and restoring backed-up settings. No user profile was changed.
3. **Delivery.** Reviewed the verification and maintenance programs, terminal artifacts, offline CI and packaging. Restored the original installed-command P95 rule, isolated Git setup from caller settings, checked actual guest imports and Cargo targets, and constrained replay paths. Corrected the maintained process's timeout invocation and spend handling. Added checks for stale manifests and changed binaries. Installation and release version 0.24.0 is a local candidate. No remote release was made.

### Whole-branch recheck

The final review found that a failed historical ledger read could authorize a replacement. With isolated copies the pre-fix release changed truncated, structurally invalid and oversized ledgers. It also lost one session baseline when another writer held the file lock for 240 ms. After `13b596d` the same four binary-level regression cases passed. Only a successful read or confirmed absence allows an update. A busy ledger retries for up to 500 ms. When the file is unavailable the status line omits the affected totals.

Rendering and replay now use the named timezone at the reset instant. `4f0ebf0` also covers POSIX colon-prefixed names and recorded offsets for unknown zones. The original 25 corpus cases remain byte-identical. Three added cases exercise these timezone rules. Release assembly requires five complete targets in each of the marketplace and patch bundles. Tests use synthetic inputs for all five targets, and the real single-target macOS package was accepted for local use and rejected as a full release.

The verified source at `4f0ebf0` passed formatting, strict Clippy, `cargo run --frozen -p tools -- verify` (102 tests, zero failed, zero ignored), both cross-target host checks, the release archive checksum and isolated installation smoke tests. The cost regression tests exercised a real release executable. The maintainer harness was exercised with a positive budget and fake GitHub and model services, substituting a test launcher for the privileged account setup.

### Operational limits

- On a cold 13.8 MB session the previous implementation could exhaust the guest instruction budget. The regression now checks that the model and context remain visible until all 1,800 compactions are counted. Each refresh normally scans at most 4 MiB or 12,000 records. A single record may extend to 8 MiB. Larger lines are skipped incrementally. Transcript-derived fields can appear after several refreshes. Read-only `preview --last` cannot persist partial scans.
- Older incompatible cursors are rebuilt from the transcript. File identity, size and sampled prefix and tail bytes detect rotation and common rewrites. An in-place edit confined to the unsampled middle can be missed.
- Windows x86_64 and Linux x86_64 host code and tests were type-checked for their targets. Runtime evidence here is from macOS arm64 only. The pinned Claude Code Linux archive was downloaded, checked and unpacked. The real Linux tmux session, PNG capture, isolated Linux maintainer account, native Windows process and filesystem behavior and five-target release assembly still require the matching runners. The platform jobs use frozen Cargo and no persisted checkout credentials. Only Linux jobs use a network namespace.
- Maintenance tests use local fake services and temporary repositories. No live issue, model, token, publication or owner approval was used. The macOS results do not establish the Linux interactive latency verdict. Live jj behavior was not measured.
