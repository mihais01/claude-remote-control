# Security Policy

Claude Remote Control is a privileged remote-control system for Claude Code sessions running in Claude Desktop. It can indirectly trigger code execution on a workstation, so security reports are taken seriously.

## Supported versions

The project is in pre-release development; the latest tagged pre-release (`v0.1.0`) and `main` receive security fixes. Older pre-release snapshots are not supported.

## Reporting a vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Use GitHub's private vulnerability reporting on the repository (Security tab → Report a vulnerability). If private reporting is unavailable, contact the maintainer privately through the repository's maintainer profile and request a secure channel before sending details.

Please include:

- Affected version/commit and component (backend, hooks, mobile, installer, scripts).
- Environment (Windows version, Claude Desktop version, network setup) without real credentials, tokens, or private hostnames.
- Reproduction steps or a proof of concept using synthetic data.
- Impact assessment and any suggested mitigation.

Do not include live API keys, tokens, private keys, personal email addresses, private IP addresses, or real conversation transcripts. Rotate any credential that may have been exposed before reporting.

## What to expect

- Acknowledgment within a reasonable best-effort timeframe for a volunteer project.
- Triage, validation, and coordination on a fix and disclosure timeline.
- Credit in the advisory if desired.

## Known security limitations (current pre-release state)

- State is persisted in a local SQLite database under the OS data directory and is **not encrypted at rest**; protect it with OS account/profile permissions. It contains device token hashes, session metadata, prompts, interactions, and audit entries. Do not expose the remote listener beyond loopback/Tailscale; no port forwarding or Tailscale Funnel.
- Remote APIs require a paired device token (Bearer header or HttpOnly cookie). Failed pairing attempts are rate limited per IP and globally (attempt counters reset on backend restart); pairing completions are serialized so concurrent bursts cannot bypass limits. Browser requests carrying `Origin` must match `Host` on both listeners; native clients without `Origin` are unaffected. The cookie has no `Secure` flag because the private transport is HTTP over Tailscale.
- Hook ingestion still uses loopback HTTP plus a loopback peer address check and field validation (length/character caps); the local listener configuration rejects non-loopback `bind_local` and `bind_remote` rejects wildcard addresses. Authenticated local IPC (restricted named pipe) is planned before production use.
- Remote permission approval returns only `decision.behavior: "allow"` or `deny` with message; persistent permission changes (`updatedPermissions`) are deliberately not offered. `AskUserQuestion` and `ExitPlanMode` PreToolUse interactions are implemented in the backend/hook relay and validated headlessly against the bundled Claude Code runtime; interactive Desktop dialog validation remains pending. Remote approvals never auto-approve on timeout, expiry, backend failure, or invalid hook output.
- `crc-uia` resolves session titles from transcript metadata, requires a unique Claude Desktop process/window/main app document, supports unique non-active sidebar selection with post-selection verification, serializes mutating operations, refuses unsupported Desktop versions, locked/minimized/hidden desktops, ambiguous controls, mismatched targets, read failures, and non-empty local drafts. Live minimized/locked/non-active-switch probes have not been executed; Windows security boundaries must never be bypassed.
- Dependency policy: `cargo audit` and `cargo deny` (license allow-list, rustls-only TLS bans, crates.io-only sources) run in CI; details in [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md).
- The Android app stores device tokens only in Android Keystore-backed secure storage (`flutter_secure_storage`); drafts and non-sensitive preferences use `shared_preferences`. APK signing credentials must remain outside the repository (`mobile/android/key.properties` is gitignored). Release builds permit cleartext HTTP/WS because the recommended transport is Tailscale/WireGuard; do not use untrusted networks without a VPN.
- Notifications carry no authority: a notification deep link or action only opens the app to the referenced session/interaction, where normal paired-device authentication and current server state apply. Notifications are sent through a self-hosted ntfy provider over a private/authenticated topic; privacy-safe content is the default (no prompts, responses, tool input, commands, or project paths), and ntfy credentials stay on the workstation. Background and screen-off delivery over Tailscale plus notification click-through were validated on a physical Android 17 device with the official ntfy client (temporary test install); other Android versions/OEMs and UnifiedPush distributors remain untested. Feasibility findings and limitations are tracked in [docs/FEASIBILITY.md](docs/FEASIBILITY.md).

## Security design and threat model

- [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) — assets, trust boundaries, threats, and mitigations.
- [docs/decisions/](docs/decisions/) — architectural decisions affecting security.

## Repository security controls

- Gitleaks secret scanning with repository rules in `.gitleaks.toml` (default rules + private IP, user path, personal email, Tailscale hostname detection).
- Local-environment privacy scan in `scripts/security-check.ps1` that detects values from the developer machine without storing them.
- Repository-owned Git hooks (`scripts/install-git-hooks.ps1`) for pre-commit, commit-msg, and pre-push checks.
- GitHub Actions CI/security workflows.
- Dependency auditing (`cargo audit`) and `cargo deny` license/ban/source checks run in CI.
- No real environment data, conversation transcripts, or credentials are accepted in commits, fixtures, issues, or pull requests.
