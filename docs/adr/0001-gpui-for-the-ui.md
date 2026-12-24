# GPUI for the UI

The app is a native Rust desktop client, tested on Windows and kept buildable for macOS and Linux. We chose GPUI over Anomaly's Rune because we trust GPUI more to hold up as the app grows: large shipped apps already run on it, including on Windows.

## Considered Options

- **Rune**: agents can render and drive the app without a screen, which suits how this app gets built. Rejected because it is pre-release and still had many open Windows bugs in December 2026.
- **Forking Rusty Jira**, an existing GPUI client for Jira: rejected in favour of our own design.
