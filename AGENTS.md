# Jirst

Native Jira client in Rust and GPUI. `jirst-core` holds everything without a screen, `jirst` is the app.

- Use the words in [GLOSSARY.md](GLOSSARY.md), in code and on screen.
- Decisions that stand: [docs/adr](docs/adr). To change one, write a new ADR that replaces it.
- Working on a block, planning one, or keeping the swarm going: follow [docs/swarm.md](docs/swarm.md).
- Building, changing or reviewing anything on screen: follow [docs/ui.md](docs/ui.md).
- WSL: `scripts/cargo.sh <cargo arguments>` instead of plain `cargo`. It starts each worktree with compiled dependencies.
- Windows: `scripts/win.sh <cargo arguments>` builds and runs there from WSL.
- Try the Windows app: `scripts/drive.sh` types, clicks and takes screenshots without taking focus.
- Jira test site: `scripts/test-jira.sh <method> <path> [json]`.
