# Contributing to Utahime

Utahime is a local-only desktop music player written in Rust. Contributions are welcome, but the
project has a few hard rules that are not negotiable.

## Ground rules

- Read `AGENTS.md` and `docs/principles.md` before changing architecture.
- Rust only. No Electron, Tauri, WebView, or browser engine.
- Offline and local. No network calls, telemetry, online catalogs, or streaming services.
- Never copy GPL-3.0 code from Winc, and never copy assets, icons, strings, or designs from Lark
  Player.
- Do not add dependencies without checking the license, maintenance status, and size, and adding a
  record in `docs/decisions/`.
- Keep the UI thread free of file I/O, scanning, decoding, and blocking calls.

## Licensing of contributions

Utahime is dual-licensed under **MIT OR Apache-2.0**, at the user's option. By submitting a
contribution you agree that it is your original work and that it is licensed to the project under
the same terms, without any additional conditions. There is no separate CLA.

Sign off every commit to certify the Developer Certificate of Origin:

```sh
git commit -s -m "Describe the change"
```

The sign-off adds `Signed-off-by: Your Name <you@example.com>` to the commit message.

## Before you open a pull request

Run the same checks as CI:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

Install the security tools if you do not have them:

```sh
cargo install cargo-deny --locked
cargo install cargo-audit --locked
```

Performance-sensitive changes should include a benchmark or a before/after measurement in the pull
request description.

## Tests and fixtures

- Tests must not touch the network or require a sound device.
- Use the fake sink for audio output.
- Commit only audio, lyrics, and cover fixtures that the project has the right to redistribute.
  Original or properly licensed files only.

## Commits

- Prefer small, reviewable commits with a one-line imperative subject.
- Keep a commit to one logical change.
- Do not commit generated build output, signing keys, certificates, or credentials.
