# Claude HUD

Keep the default status line local and fast, with one line per category. New displays are opt-in. See [architecture](ARCHITECTURE.md) for the trust boundary, [contributing](CONTRIBUTING.md) for build and review commands, and [the maintainer playbook](maintainer/PLAYBOOK.md) for allowed operations.

- Implement display and parsing in `crates/logic`. The guest has no direct system or network access. The host handles approved operations through `crates/protocol`.
- Add the failing regression before changing behavior. Keep existing corpus fixtures and golden output intact. Use temporary configuration roots and fake services.
- `cargo test --frozen -p logic --test data` checks parsing. `cargo test --frozen -p host --test security --test install` exercises host boundaries. `cargo run --frozen -p tools -- verify` runs workspace verification.
- The installed commands are `doctor`, `schema`, `preview`, `report`, `set`, `set --undo` and `install`. See [the skill](skills/hud/SKILL.md) for approval rules. Never run installation tests against a real user profile.
- Use the manual release workflow for distribution artifacts. Keep access to service tokens separate from PR builds and fixture replay.
