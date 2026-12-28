# Releases, updates and What's new: plan

Built in one thread, not by the swarm. Design: [releases and updates](../specs/2026-12-28-releases-and-updates-design.md).

**Global constraints:** no new dependency when one in `Cargo.lock` does it (`ring` for Ed25519). Words from GLOSSARY.md. Nothing is published without the owner. `unsafe` is forbidden.

**Review focus:** an update that can't be installed over and over at each start; a feed that is signed but older; two connections that both keep a copy of the old layout; signing out leaves no copy behind; a program in a folder that can't be written.

- [x] **1. Core, `crates/core/src/update.rs`.** `Updates::{check, download, pending, install}`. `latest.json` is `{"signed": "<json>", "signature": "<base64>"}`, so text and signature can't be of two releases. Tests against `tiny_http`: wrong signature, changed file, older and equal version, cut-off download, too large, no connection, tried once.
- [x] **2. Copy before a new layout.** `store::keep_old`, for both local copies. Signing out deletes it. Tests in `store.rs` and `wiki/store/tests.rs`.
- [x] **3. What's new, `crates/core/src/whats_new.rs`.** Reads `WHATS_NEW.md`. A test reads the real file, and that the version of `Cargo.toml` or "Next" is in it.
- [x] **4. App, `crates/app/src/updates.rs`.** Looks and downloads in the background, "Restart to update" in the sidebar, the dialog, the settings, the menu, the palette. Installs in `main` before anything is opened.
- [x] **5. Packages, `packaging/`.** App bundle and dmg, Inno Setup, AppImage.
- [x] **6. `scripts/release.sh` and `.github/workflows/release.yml`.** With `workflow_dispatch` as a rehearsal that publishes nothing.
- [ ] **7. Try it:** two real builds on Windows and Linux with a draft and an unsent edit, and in the workflow on a Mac.
- [x] **8. Documents:** README, GLOSSARY, swarm.md, DESIGN.md.
