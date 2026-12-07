# Security policy

## Supported versions

Utahime has not published a release yet. During development, only the latest commit on the default
branch is considered current. There are no supported older versions.

## Reporting a vulnerability

Do not open a public issue for a security problem.

Report it privately through GitHub Security Advisories:

<https://github.com/alaricsenpai/utahime/security/advisories/new>

If that is unavailable, email **ckagenou96@gmail.com** with:

- a description of the issue and its impact,
- the affected version or commit,
- reproduction steps or a proof of concept,
- any suggested fix.

You should receive an acknowledgement within seven days. This is a volunteer project, so the
timeline for a fix depends on severity and available time.

## Scope

Utahime parses untrusted local files, so these areas are in scope:

- LRC and plain-text lyric parsing, including encoding fallback,
- audio decoding through Symphonia and tag/cover parsing through Lofty,
- cover image decoding and color extraction,
- SQLite index handling and path handling during folder scans,
- dependency and supply-chain issues.

Out of scope: vulnerabilities that require an already-compromised machine or a malicious local
user with the same privileges as the player.

## Handling secrets

Signing keys, certificates, and credentials are never committed. They live only in CI secrets.
If a secret is exposed, revoke and rotate it first, then report it privately.
