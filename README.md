# Utahime (歌姫)

A fast, low-memory desktop music player for local files, written in Rust with a CPU-rendered
interface on `winit`.

Utahime is offline by design: no network calls, no telemetry, no online catalogs, and no streaming
services. It plays local audio, shows sidecar lyrics, remembers favourites and playlists, and tints
its theme from the current cover.

## Status

Phase 2 is complete: playback, library browsing, playlists, favourites, sidecar lyrics, and
cover-based day/night themes. Phase 3 (animation and notifications) is next.

**No releases have been published.** Tags, binaries, and crates are frozen until the owner
explicitly approves a release. See `docs/release-process.md`.

## Build and run

```sh
cargo build --release
./target/release/utahime
```

Requires stable Rust (MSRV 1.89). On Linux, audio output loads `libasound.so.2` at runtime; when it
is unavailable, the player falls back to a silent output so the interface still runs.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

Read `AGENTS.md` and `docs/principles.md` before changing architecture. Decisions are recorded in
`docs/decisions/`.

## License

Dual-licensed under either the [MIT License](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.
