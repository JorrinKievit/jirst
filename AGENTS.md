# Jirst

Native Jira client in Rust and GPUI. `jirst-core` (`crates/core`) holds everything without a screen, `jirst` (`crates/app`) is the app.

- Use the words in [GLOSSARY.md](GLOSSARY.md), in code and on screen.
- Decisions that stand: [docs/adr](docs/adr). To change one, write a new ADR that replaces it.
- Working on a block, planning one, or keeping the swarm going: follow [docs/swarm.md](docs/swarm.md).
- Skills in `.agents/skills`: `jirst-screens` for anything on screen, `jirst-windows-app` to try it, `atlassian-api` for Jira, Confluence and sync, `jirst-checks` before you call code finished.
- WSL: `scripts/cargo.sh <cargo arguments>` instead of plain `cargo`. It starts each worktree with compiled dependencies.
  `scripts/quiet.sh test -p jirst -- timeline::` does the same and prints only what fails.
- Windows: `scripts/win.sh <cargo arguments>` builds and runs there from WSL.
- Releases and updates: `scripts/release.sh`, only when the owner asks. Something that people notice gets a line in [WHATS_NEW.md](WHATS_NEW.md).
- Try the Windows app: `scripts/app.sh` opens it, clicks, types and takes screenshots without taking focus.
- Jira test site: `scripts/test-jira.sh <method> <path> [json]`.
