# Utahime (歌姫)

![Utahime](app-icon.png)

**A fast, low-memory music player for your local library.**

Utahime plays the music you already own. It indexes your folders, reads your tags and cover art,
and stays out of the way: no account, no catalog, no network. The interface is drawn entirely on
the CPU with [CPUI](https://cpui.io) on winit, so it starts instantly and runs on machines without
a GPU.

## Features

- **Local playback** of FLAC, ALAC, MP3, OGG, WAV and AAC, with gapless playback, crossfade,
  ReplayGain and shuffle/repeat.
- **A library that scales** to tens of thousands of tracks, browsable by song, artist, album,
  genre, folder and playlist.
- **Lyrics in sync**: sidecar `.lrc` files, embedded lyrics, word-level highlighting, and a
  smooth auto-scroll that follows the song.
- **Favourites and playlists**, including a pinned Liked Songs collection.
- **Cover-driven theming**: the palette follows the current artwork, with day and night variants
  and a readable contrast floor.
- **A 10-band equalizer** with presets, bass boost, reverb, stereo width, playback speed, preamp
  and a sleep timer.
- **Desktop integration**: OS media controls and media keys, notifications, and a compact
  mini player.
- **Tag editing** for metadata and embedded lyrics, plus cover replacement.

## Install (Linux, x86_64)

Download the file for your distribution from the
[releases page](https://github.com/Alaric-senpai/utahime/releases).

```sh
# Debian / Ubuntu
sudo apt install ./utahime_<version>_amd64.deb

# Fedora / RHEL / openSUSE
sudo dnf install ./utahime-<version>-1.x86_64.rpm

# Arch
sudo pacman -U utahime-<version>-1-x86_64.pkg.tar.zst

# Portable AppImage
chmod +x utahime-<version>-x86_64.AppImage
./utahime-<version>-x86_64.AppImage

# Portable tarball
tar -xzf utahime-<version>-linux-x86_64.tar.gz
./utahime-<version>-linux-x86_64/utahime
```

Arch users can also install the `utahime-bin` package from the AUR with the published
`PKGBUILD`.

## Build from source

You need stable Rust (1.89 or newer) and the CPUI system libraries: `libfontconfig1`,
`libxkbcommon`, Wayland or X11 development headers, and ALSA (`libasound2`) for audio.

```sh
cargo build --release
./target/release/utahime
```

Audio output loads `libasound.so.2` at runtime and falls back to a silent sink when ALSA is
unavailable, so the app still starts on machines without it.

## Verifying a release

Every release publishes `SHA256SUMS` covering all assets, a Sigstore signature of that file, a
build-provenance attestation for each asset, and a CycloneDX SBOM.

```sh
# Check the signature of the checksums (keyless, signed by this repository's workflow)
cosign verify-blob SHA256SUMS \
  --bundle SHA256SUMS.sigstore.json \
  --certificate-identity-regexp 'https://github.com/Alaric-senpai/utahime/.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

# Check the downloaded files against it
sha256sum -c SHA256SUMS

# Or check provenance with the GitHub CLI
gh attestation verify utahime_<version>_amd64.deb --repo Alaric-senpai/utahime
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

## License

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
