# Claude Remote Control

Monitor and control Claude Code sessions running in the official Claude Desktop app on Windows from an Android phone, over a private network.

> **Status: Step 7 complete (Windows integration and security hardening).** The repository contains the SQLite-persisted Rust backend (device pairing, permission/question/plan hook interactions, prompt submission via `crc-uia`, audit, rate limiting, OpenAPI, resumable SSE/WebSocket, self-hosted ntfy notifications) and a Flutter Android app with pairing, dashboard, approvals, question UI, session view, prompt delivery/drafts, notification sync/test delivery, deep links, secure credential storage, and a signed release APK build. Step 7 adds transcript-metadata session mapping, non-active session selection, version-aware UIA self-checks, locked/minimized refusal, serialized UI operations, strict hook/answer validation, origin/loopback/pairing/revocation hardening, `cargo-deny` policy, and adversarial tests. Installer/startup, interactive Desktop dialog validation, and release automation are planned in later steps. The mobile session screen now includes a Desktop-like conversation timeline backed by the bounded read-only `GET /api/v1/sessions/{id}/conversation` transcript endpoint (user/assistant bubbles, collapsible tool cards, inline prompt delivery state, load-older pagination, near-real-time polling; Activity/raw events removed), plus phone attachments/media: Photos/Files picker uploads (referenced by local paths in the prompt), inline transcript/tool-result/prompt images with zoom viewer, and document tiles with text preview/save. See [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md), [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md), [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md), [docs/ANDROID.md](docs/ANDROID.md), and [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md).

This is an independent open-source project. It is not affiliated with, endorsed by, or supported by Anthropic.

## What works now (Step 7)

```text
Claude Code hooks ──► crc-hook ──► local-only ingest ──► crc-backend ──► SSE / REST
        (blocking PermissionRequest / AskUserQuestion / ExitPlanMode waits)
                                                              ├──► paired device dashboard (phone/PC)
                                                              └──► crc-uia (Windows UI Automation)
                                                                     ├─ session mapping + self-check + lock
                                                                     └─► Claude Desktop session (active or unique non-active)
```

- **Device pairing and auth:** pairing challenges are generated only on the loopback listener, are single-use and short-lived, and complete on the remote listener with a device name. Devices receive a bearer token plus an HttpOnly `SameSite=Strict` cookie; only a SHA-256 token hash is stored server-side. Devices can be listed and revoked locally (or self-revoked); revocation is persisted (survives restart), audited, invalidates tokens, and closes active SSE/WS streams. Listener config enforces loopback `bind_local`, rejects wildcard `bind_remote`, and rejects cross-origin browser requests; pairing completions are serialized for accurate rate limiting.
- **Remote permission, question, and plan interactions:** `PermissionRequest` blocks on the backend and returns only exact `decision.behavior: "allow"` or `deny` with message. `PreToolUse` hooks for `AskUserQuestion`/`ExitPlanMode` block and return exact `PreToolUse` JSON with original `tool_input` echoed plus normalized answers or plan approval; `updatedPermissions` is never emitted. Answers are validated against stored question keys; incompatible actions/answers/messages are rejected. Duplicate, expired, wrong-session, and stale (session advanced/stopped/ended) decisions are rejected. Backend loss, timeout, expiry, or unexpected/invalid hook responses make `crc-hook` exit silently so Claude Code falls back locally — never auto-approve.
- **Remote prompt submission:** paired devices submit prompts to a tracked session with delivery states (`QUEUED`, `SENDING`, `SUBMITTED`, `CONFIRMED`, `FAILED`, `DELIVERY_UNCERTAIN`), `client_request_id` idempotency, persisted hook confirmation, and no automatic resend on uncertain delivery. `crc-uia` resolves session titles from Desktop transcript metadata, requires a unique Claude Desktop process/window/main app document and unique controls, optionally selects a unique non-active sidebar session under the matching project, revalidates before writing and before Send, refuses locked/minimized/hidden desktops, unsupported Desktop versions, ambiguous controls, read errors, and non-empty local drafts, sets the composer through UI Automation `ValuePattern`, invokes Send, and verifies the composer cleared. Mutating UIA calls are serialized in the helper and backend; timeouts kill the helper and nonzero-exit `"submitted"` output is rejected.
- **Phone attachments and media:** paired devices upload raw files (max 25 MiB, 5 per prompt) to session-scoped storage under `<data_dir>/uploads` with 7-day cleanup; prompt submission appends absolute workstation paths to the prompt text so Claude Code reads them with its normal file tools and permission rules (no Desktop attachment UI automation). Transcript-embedded images and text/PDF documents are served through an auth-protected media endpoint with opaque session/line-hash-bound ids; safe raster images are inline, all other types are `application/octet-stream` attachments with `nosniff`, CSP sandbox, and `no-store`. External-filePath PDF attachments are metadata-only; uploads are plaintext; no arbitrary workspace file browsing.
- **Live dashboard:** responsive dark/light web UI used by both the local workstation and paired remote devices, matching the Flutter session UX with Claude Desktop CDS light/dark tokens: stats/pending callout, project-picker New session, search/filter chips, collapsible folder groups, session cards opening a full conversation timeline (transcript polling + older pagination, markdown, compact activity bundles, tool/thinking/media/document rendering, inline questions/plans, prompt delivery/retry), attachment uploads and drafts, session info/notifications/archive sheets, pairing/device management, pending permission cards, and live event feed.
- **Persistence and recovery:** SQLite via SQLx with embedded migrations. Devices, pairing challenges, sessions, events, interactions, prompts, audit entries, and hook dedupe keys survive restart. On startup: pending interactions become `EXPIRED`, unsettled prompts become `DELIVERY_UNCERTAIN` (never auto-resent), and active sessions become `DISCONNECTED` until new hook activity; recovery events and audit entries are written.
- **Configuration and operations:** defaults < TOML config file (`--config` / `CRC_CONFIG_PATH` / OS config dir) < environment overrides; OS-convention data/log directories (`%LOCALAPPDATA%\claude-remote-control\{data,logs}` on Windows); daily rolling tracing logs; graceful shutdown; configurable event retention pruning; `/api/v1/health` reports database status and uptime.
- **Event cursors:** SSE (`/api/v1/events`) and WebSocket (`/api/v1/ws`) resume with `?since=<seq>` / `Last-Event-ID` from durable SQLite history beyond the in-memory ring; WebSocket supports ping/pong and closes on device revocation.
- **Security/ops controls:** pairing attempts are rate limited per IP and globally (429 + `Retry-After`) with serialized concurrent completions; audit log records pairing, device revocation, interaction, and prompt actions (`GET /api/v1/audit`); hook field validation enforces length/character caps; hook payload dedupe using strong identifiers (`prompt_id`/`tool_use_id`) is persisted; session state transitions are checked against an explicit graph; strict hook decision validation rejects extra/escalating fields.
- **Notifications (Step 6):** self-hosted ntfy provider abstraction (Bearer token or Basic auth; private/authenticated topics) with persisted outbox, retries, and restart resumption. Triggers include permission requests (with optional urgent reminders), interaction expiry, completed turns/tasks, and failed/disconnected sessions. Privacy-safe text is the default (no prompts, responses, tool input, commands, or project paths; untrusted tool names are sanitized); quiet hours suppress non-urgent alerts while urgent permission reminders can bypass; per-session mute/reminders preferences sync from the app. Notifications link to `claude-remote-control://session/<id>?interaction=<id>`, which carries no authority. Configure via `ntfy_url` + `ntfy_topic` and verify with Settings → Send test. See [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md).
- **UIA hardening (Step 7):** `crc-uia self-check`/`inspect`/`resolve-session` report Desktop version/compatibility, selector presence, lock/minimized state, and mapping diagnostics; mutations support only the tested Desktop selector/version set (`19.28495.1.0`, `19.39161.4.0`), require resolved custom-title metadata for non-active selection, and fail closed on ambiguity or identity mismatch. Live read-only probes verified mapping on Claude Desktop 19.28495.1.0; live non-active switching, minimized, and locked-screen probes remain pending. See [ADR 0006](docs/decisions/0006-step7-uia-and-security-hardening.md).

## Android app (Step 5)

See [docs/ANDROID.md](docs/ANDROID.md) for features, requirements (Android 7.0+), signing, installation, and limitations.

```powershell
pwsh -File scripts/setup-android-signing.ps1   # one-time local keystore outside the repo
pwsh -File scripts/build-android.ps1            # analyze, test, build release APK
pwsh -File scripts/build-android.ps1 -Install   # + adb install -r when a device is connected
```

The app pairs with the workstation URL and single-use pairing code, stores device tokens in Android Keystore-backed secure storage, resumes WebSocket cursors after reconnect, keeps approvals/drafts during outages, shows prompt delivery states (`QUEUED`…`CONFIRMED`/`FAILED`/`DELIVERY_UNCERTAIN`), syncs notification preferences, sends a test notification, handles deep links into sessions and pending permissions, and mirrors Claude Desktop's light/dark theme tokens (white/`#fafafa`/`#191919` light; `#191919`/`#1f1f1f`/`#303030`/`#252525` dark), verified with real phone screenshots. Push alerts are delivered through a self-hosted ntfy server to an ntfy-compatible receiving client; background and screen-off delivery plus notification tap-through were verified on a OnePlus Open (Android 17) with the official ntfy Android client (see [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md)).

## Demo (Windows, PowerShell 7)

```powershell
pwsh -File scripts/demo.ps1
```

The script builds the workspace, starts `crc-backend` on loopback and Tailscale, creates a synthetic project under `%TEMP%\crc-demo\crc-permission-demo` with project-scoped hooks, prints a single-use pairing code, and runs a harmless Claude Code session that requests permission to run a Bash command.

- Open the dashboard on the PC (`http://127.0.0.1:8787/`) or pair your phone at the printed Tailscale URL with the printed code.
- Approve or reject the pending permission from the dashboard. Approving creates `permission-demo.txt`; rejecting leaves it absent and reports the rejection message to Claude.
- For an automated smoke run: `pwsh -File scripts/demo.ps1 -AutoDecision approve` or `reject`.
- Use `-LoopbackOnly` or `-SkipClaude` as needed.

Stop the backend with the command the script prints.

### Remote prompt submission demo

Prompt submission requires a Claude Desktop Code session tracked by the backend through project hooks. `crc-uia` prefers a matching active session and can select a unique non-active sidebar session when its custom-title metadata and project folder match (metadata missing/duplicate titles fail closed). Hook installation is still project-scoped/manual (the installer arrives in a later step). Run `crc-uia self-check` before relying on remote prompt delivery. For example, configure hooks for a project you open in Claude Desktop, start a session there, then submit a prompt from the paired dashboard or API:

```powershell
# with the backend running and paired token in $env:CRC_TOKEN
Invoke-RestMethod -Method Post -Uri 'http://127.0.0.1:8787/api/v1/sessions/<session-id>/prompts' `
  -ContentType 'application/json' `
  -Body (@{ prompt = 'Reply with exactly: remote-ok. Do not use tools.'; client_request_id = 'demo-1' } | ConvertTo-Json)
```

`crc-uia inspect` prints the active Claude Desktop session title, project folder, and composer state for diagnostics.

See [docs/API.md](docs/API.md) and [docs/openapi.yaml](docs/openapi.yaml) for the REST/SSE/WebSocket contract, and [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for config keys, environment variables, and OS directory layout. Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Security boundary

- **Local listener** (`127.0.0.1`, loopback-only config enforced): hook ingestion (loopback peer and field validation), local dashboard/API, pairing challenge creation, device administration. No remote network exposure. Browser requests carrying `Origin` must match `Host`.
- **Remote listener** (Tailscale address, authenticated): public dashboard shell, `/api/v1/health`, `/api/v1/pair/complete`; every session, interaction, prompt, notification, device, and SSE/WS endpoint requires a valid device bearer token or cookie. Hook ingestion is not exposed; wildcard `bind_remote` is rejected; browser requests carrying `Origin` must match `Host`.
- **Notification provider (ntfy):** only privacy-safe metadata is sent by default; provider credentials never leave the workstation config/env; notification links/actions carry no authority and cannot approve, reject, or submit prompts. Use an authenticated private ntfy topic over HTTPS or your private network; never expose the ntfy topic publicly without auth.
- **UI Automation helper:** fails closed on locked/minimized/hidden desktops, unsupported Desktop versions, ambiguous/identity-mismatched controls, read errors, and drafts; never bypasses Windows lock-screen or protected-desktop boundaries.
- State is persisted in a local SQLite database under the OS data directory (unencrypted at rest; protect via OS account/permissions) and logs under the OS log directory. Do not port-forward or expose the remote listener beyond loopback/Tailscale. Dependency policy: [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md). See [SECURITY.md](SECURITY.md) and [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md).

## Verified protocol findings

- `PermissionRequest` allow/deny responses verified against Claude Code; Step 3 additionally verified the full blocking loop: a real Claude Code session paused on `crc-hook`, was approved/rejected through the authenticated remote API, and executed or skipped the command accordingly.
- Windows UI Automation `RawView` exposes Claude Desktop's Chromium/Electron accessibility tree with semantic roles/names. `crc-uia` was verified against a live Claude Desktop session (Step 3): it submitted a prompt into the active session, the assistant response appeared in the transcript, wrong-title/wrong-project targets were refused, and a non-empty local composer draft was preserved and refused. Step 7 read-only probes against Desktop 19.28495.1.0 confirmed `self-check`, `inspect`, and unique `resolve-session` mapping for active and non-active sessions; live selection/locked/minimized probes remain pending.
- Question answering (`AskUserQuestion`) and plan approval (`ExitPlanMode`) PreToolUse response shapes were verified headlessly against bundled Claude Code 2.1.347 and CLI 2.1.332 (temporary synthetic project + fake loopback API); interactive Desktop dialog validation remains pending.
- Details, versions, and unknowns: [docs/FEASIBILITY.md](docs/FEASIBILITY.md) and [docs/decisions/](docs/decisions/).

## Repository layout

```text
crates/backend/             Rust backend: hooks, interactions, auth/pairing, prompts, SQLite store, config, SSE/WS, dashboard
crates/claude-hooks/        crc-hook: fast hook relay + blocking PermissionRequest/AskUserQuestion/ExitPlanMode decision relay
crates/windows-automation/  crc-uia: Windows UI Automation mapping, self-check, selection, submit/inspect helper
mobile/                     Flutter Android application, tests, Android build/signing config
deny.toml                   cargo-deny dependency license/advisory/ban/source policy
scripts/                    Demo, Android build/signing, security/privacy checks, hooks installer, Gitleaks installer, tooling tests
.githooks/                  Repository-owned pre-commit, commit-msg, pre-push hooks
config/                     Default and example TOML configuration templates
docs/                       Feasibility, plan, status, threat model, decisions, API, architecture, config, notifications, dependencies
.github/                    CI/security workflows, issue and PR templates, Dependabot
```

## Development

```powershell
pwsh -File scripts/install-git-hooks.ps1
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check advisories bans licenses sources
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
cd mobile; flutter pub get; flutter analyze; flutter test; cd ..
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines and [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for the roadmap.

## License

MIT. See [LICENSE](LICENSE).
