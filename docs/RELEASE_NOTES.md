# Claude Remote Control v0.1.0 (pre-release)

Remote control for Claude Code sessions running in Claude Desktop on Windows, from a web browser or a self-built Flutter Android app over a private network such as Tailscale.

## Highlights

- Web dashboard and Android app sessions UX parity: folder-grouped sessions, search/filters, Collapse all / Expand all, full conversation timeline, compact activity bundles, inline questions/plans, prompt delivery/retry, attachments, drafts, info/notifications/archive sheets.
- Remote session create and archive, remote approvals, and remote prompt submission.
- Optional self-hosted ntfy notifications with privacy-safe content.
- Claude Desktop UIA support for tested versions `19.28495.1.0` and `19.39161.4.0`.

## Assets

- `crc-windows-x64-v0.1.0.zip` — Windows x64 binaries (`crc-backend.exe`, `crc-hook.exe`, `crc-uia.exe`) plus config templates, README, and LICENSE.
- `SHA256SUMS.txt` — SHA-256 checksum for the zip.
- Source code archives (automatic GitHub archives).

**Android app:** not distributed on Google Play, and no APK is attached to this release. Build and install the Flutter app yourself from source — see the repository README (`Android app` section) and `docs/ANDROID.md`.

## Requirements and setup

- Windows 10/11 x64 with Claude Desktop installed.
- Tailscale (or equivalent private VPN); never expose the remote listener publicly.
- Follow the README quick start for configuration, manual project-scoped hooks, pairing, and optional Android build.
- Run `crc-uia self-check` before relying on remote prompt submission.

## Known limitations

- No Windows installer/updater yet; hooks are configured manually (project-scoped recommended).
- Supported Claude Desktop UIA versions are only `19.28495.1.0` and `19.39161.4.0`.
- State is stored unencrypted in the local SQLite database; protect it with OS account permissions.
- Not affiliated with, endorsed by, or supported by Anthropic.

See `SECURITY.md`, `docs/THREAT_MODEL.md`, and `docs/FEASIBILITY.md` in the repository for security details and known limitations.
