# Implementation Plan

The project is delivered in reviewable steps. Each step ends with a runnable demo or verification evidence, and work pauses for review before the next step.

## Step 1 — Live event pipeline demo (done)

Deliverables:

- `crc-hook`: fast, non-blocking hook payload relay (stdin JSON → loopback HTTP).
- `crc-backend` demo: in-memory session registry, hook ingestion restricted to loopback, REST read endpoints, SSE event stream, read-only dashboard.
- `scripts/demo.ps1`: one-command synthetic demo with two concurrent real Claude Code print-mode sessions and phone-accessible dashboard over Tailscale.
- Unit + integration tests for hook flow, session state, SSE snapshot, ingest isolation.

Verification:

- Real hook events observed from Claude Code 2.1.332.
- `cargo test --workspace` passes (3 unit + 6 integration tests).
- `cargo clippy --workspace --all-targets -- -D warnings` clean.
- Dashboard reachable on loopback and Tailscale address; remote listener rejects hook ingestion (404).
- Desktop and phone-width screenshots checked (kept outside repository).

Intentionally deferred: persistence, authentication, blocking interactions, prompt injection, Desktop UI automation, Android app, notifications, installer.

## Step 2 — Feasibility gates and public repository foundation (done)

- Phase 0 foundation: Gitleaks config + pinned checksum-verified installer, local-environment privacy scan, Conventional Commit validator, repository-owned Git hooks, tooling self-tests, community docs, threat model, ADRs, GitHub templates/Dependabot/CI/security workflows.
- Feasibility probes:
  - `PermissionRequest` allow/deny protocol and payload schema verified empirically (CLI 2.1.332).
  - Official hooks reference reviewed; Desktop runtime 2.1.347 protocol strings confirmed.
  - Synthetic transcript JSONL schema characterized.
  - Claude Desktop UI Automation RawView exposes Chromium accessibility tree; ControlView too shallow. Session list/composer selector mapping still pending.
- Updated `docs/FEASIBILITY.md`, ADR 0001, ADR 0002, initial `docs/THREAT_MODEL.md`.

Still open feasibility gates (tracked in Step 3): interactive Desktop hook round trips (`PermissionRequest`, `AskUserQuestion`, `ExitPlanMode`), Desktop session ↔ hook `session_id` correlation, composer/session-list UIA selectors, minimized/locked-screen behavior.

## Step 3 — Minimal end-to-end remote interaction slice (done)

- Pairing and authentication: loopback-only single-use pairing challenges, authenticated remote listener (Bearer token + HttpOnly cookie, SHA-256 token hash), device listing/revocation, SSE termination on revocation.
- Permission interactions: blocking `PermissionRequest` hook relay (`crc-hook` `?wait=1`), backend pending interactions with expiry/duplicate/cross-session checks, dashboard approve-once/reject-with-explanation, exact allow/deny hook JSON, no-auto-approve fallbacks.
- Prompt submission: `POST /api/v1/sessions/{id}/prompts` with delivery states, `client_request_id` idempotency, hook confirmation, timeout-to-uncertain, and `crc-uia` Windows UI Automation helper with active-session title/project verification, draft protection, and Send invocation.
- Dashboard updated with pairing screen, pending permission cards, composer/drafts, prompt states, pairing code panel and device revocation.
- Tests: 12 backend Step 3 tests, 1 automation adapter test, 7 hook relay integration tests, existing suites; live probes: real Claude CLI permission approve/reject loop through paired remote API, live `crc-uia` prompt into a Claude Desktop session with transcript verification.

Limitations (documented in `docs/FEASIBILITY.md`): state in memory; prompt submission only targets the active Desktop session with title+project matching (no session-ID ↔ UI mapping); combined Desktop hooks + UIA confirmation in the same session not exercised live; `AskUserQuestion`/`ExitPlanMode` still pending interactive Desktop validation; minimized/locked behavior untested; Flutter app pending.

## Step 4 — Production backend (done)

- SQLite persistence (SQLx + embedded migration runner) for devices, pairing challenges, sessions, events, interactions, prompts, audit log, hook dedupe keys; WAL mode; crash-recovery rules (pending interactions expire, non-terminal prompts become uncertain, active sessions disconnect, recovery events/audit).
- Explicit session state transition graph, persisted hook idempotency dedupe, audit log + endpoint, pairing rate limiting per IP and global (429 + Retry-After).
- Config precedence defaults < TOML file < env < CLI (`--config`), OS-convention config/data/log directories, daily rolling tracing logs with stdout, graceful shutdown.
- OpenAPI 3.0 specification (`docs/openapi.yaml`), API/architecture/configuration docs, contract tests, WebSocket `/api/v1/ws` and durable SSE resume cursors beyond the in-memory ring.
- Tests: persistence/recovery across restart, dedupe, rate limit, audit, WebSocket auth/snapshot/events/resume/revocation, 505-event durable backlog, OpenAPI contract, config precedence/templates. Live demo smoke with persistent backend passed.

Remaining backend limitations (tracked in `docs/IMPLEMENTATION_STATUS.md`): loopback HTTP hook ingest (authenticated named pipe planned), no encryption at rest, no pairing rate-limit persistence across restarts, active-session-only prompt submission, interactive Desktop hook validation pending.

## Step 5 — Android application (Flutter) (done)

- Flutter app in `mobile/`: pairing/onboarding, dashboard with filters/stats/pending callout, approvals tab, permission detail with high-risk confirmation and expiry countdown, question form (single/multi/custom), session view (latest exchange with Markdown/syntax highlighting, prompt delivery history, retry/resend confirmation, activity events), composer with per-session drafts, settings (diagnostics, paired-device revocation, multi-workstation profiles, theme, local notification preferences), offline/reconnect behavior.
- Services: `ApiClient` REST/error mapping; `WebSocketRealtimeClient` with snapshot/event/ping/pong/revoked, cursor resume, backoff reconnect; `SecureCredentialStore` (flutter_secure_storage) + `PreferencesStore` (shared_preferences); `AppController` state management with multi-workstation support.
- Tests: 32 Flutter tests (models/URL/high-risk, API client, controller state/reconnect/revocation/multi-workstation, widget flows, syntax highlighting) and `flutter analyze` clean.
- Release build: `scripts/setup-android-signing.ps1` (keystore outside repo), `scripts/build-android.ps1`; signed release APK built (`mobile/build/app/outputs/flutter-apk/app-release.apk`, v0.1.0, minSdk 24). CI adds Flutter analyze/test + Android debug build job.

Limitations: full transcript history endpoint pending; question submission depends on pending backend `AskUserQuestion` support; interrupt/close controls hidden (unsupported server operations); notifications preferences stored locally only; on-device install not performed in this environment (no authorized device attached during build).

## Step 6 — Notifications (done)

- Backend notification engine (`crates/backend/src/notifications.rs`, migration `0002_notifications.sql`): provider trait with self-hosted ntfy (Bearer token or Basic auth, private topic, transport errors strip URL/topic), no-op provider; persisted deduped outbox with `PENDING`/`SENT`/`FAILED`/`SUPPRESSED`, retries/backoff, restart resumption, and failure audit; triggers for permission requests/reminders, interaction expiry, completed turns/tasks, session failure/disconnect; priorities 1–5, privacy-safe default content (no prompt/response/tool input/command/path), optional project name, quiet hours with urgent bypass, per-session mute/reminder prefs, reminder timers cancelled on resolution/expiry/mute.
- APIs + OpenAPI: `GET /api/v1/notifications`, `GET/PUT /api/v1/notifications/settings`, `POST /api/v1/notifications/test`, `PUT /api/v1/sessions/{id}/notifications`; config/env for ntfy URL/topic/credentials and notification defaults; templates updated.
- Deep links: `claude-remote-control://session/<id>?interaction=<id>` built by backend and parsed by the Flutter app (`app_links`, Android intent filter); navigation only, requires paired auth and current server state.
- Mobile: notification settings synced to backend with provider status and Send test; per-session notification sheet (mute, reminders); deep-link navigation to session/permission; 38 Flutter tests.
- Verification: 54 Rust tests (6 Step 6 integration + notification unit tests), 38 Flutter tests, `flutter analyze` clean; live local authenticated ntfy v2.38.4 probes confirmed privacy-safe payloads, priority/tags/click/actions, SENT outbox, and 403 unauthenticated rejection. Physical-device test on a OnePlus Open (Android 17 / API 37) over Tailscale with the official ntfy Android client v1.25.2 (temporary install) verified pairing/live session, settings sync, background and screen-off (`mWakefulness=Asleep`) notification delivery to shade/lock screen, deep-link click-through to pending permissions, blocking-hook approve JSON, reject with explanation, prompt fail-closed UI, and unpair. This test also caught that ntfy only parses JSON at the server root with `topic`; provider fixed and retested. Requires an ntfy-compatible client on the phone (or UnifiedPush distributor); other Android versions/OEMs untested; offline workstations cannot send alerts.
- Docs: `docs/NOTIFICATIONS.md`, ADR 0005, API/configuration/architecture/threat model/Android/feasibility/security/README/changelog updated.

## Step 7 — Windows integration hardening and security hardening (done)

- **UIA/Desktop session hardening** (`crates/windows-automation`, `crates/backend/src/automation.rs`, `prompts.rs`): session title resolution from `<session-id>/custom-title.json` or session-filtered transcript `custom-title` rows (hook title fallback active-only); unique Claude Desktop process/window/main-app-document scoping; unique header/folder/composer/Send validation; non-active sidebar lookup/selection (`select-session`, `submit-prompt --select`) with collapse expansion, post-selection verification, and pre-write/pre-Send revalidation; fail-closed read errors/drafts/ambiguity; locked (`Default` input desktop) and minimized/offscreen refusal; version-aware supported-version policy (`19.28495.1.0`, `19.39161.4.0`) with `self-check`/`inspect` diagnostics; named-mutex + backend mutex serialization; transcript path forwarded and refreshed.
- **Interactive questions/plans:** `PreToolUse` interception for exact `AskUserQuestion`/`ExitPlanMode` in `crc-hook`; backend `question`/`plan` interactions with states, exact PreToolUse JSON (`updatedInput` echo/answers, deny reason), strict answer validation (string/array normalization, exact keys, bounds), plan approve/reject, no `updatedPermissions`, strict relay response validation, invalid-question fallback, and cancellation on session advance/stop/end. Protocol shapes verified headlessly against bundled runtime 2.1.347/CLI 2.1.332; interactive Desktop UI validation pending.
- **Security review fixes:** persistent device revocation across restart + update-only last_seen + audited revoke; atomic pairing rate-limit serialization, zero-config semantics, consumed-code fail-closed; loopback/wildcard config validation; same-origin middleware for browser requests; hook field caps/validation; privacy-safe tool-name sanitization; strict hook decision validation + bounded chunked parser; prompt confirmation persistence and closed-session recheck; automation nonzero-exit/timeout handling; exponential notification backoff.
- **Dependency policy + CI:** `deny.toml` (cargo-deny 0.22.3: permissive license allow-list, rustls-only TLS bans, crates.io-only sources, unmaintained/vulnerability checks); Security workflow cargo-deny job; Rust CI `--locked`; `docs/DEPENDENCIES.md`.
- **Tests/verification:** 111 Rust tests (11 Step 7 backend integration tests + unit/adversarial tests; automation serialization/args/nonzero-exit/timeout; relay strict validation; UIA pure logic; 6 title unit + 8 session-title integration tests; 2 conversation unit + 6 conversation integration tests; 3 attachment/media integration tests; prompt-composer whitespace/readback regression tests; 2 dashboard branding-asset tests), 77 Flutter tests (incl. Claude Desktop theme token tests, session-name display/live refresh, conversation bubbles/activity bundles/tool cards/prompt merge/pagination/live polling, dashboard search, inline question form and plan approval, attachment/media parsing/API/controller/timeline/widget flows), `cargo deny check` pass in prior validation/CI, live read-only `crc-uia self-check`/`inspect`/`resolve-session` against Desktop 19.28495.1.0 (active + non-active mapping unique; no UI switch/typing/lock/minimize executed on user's active session), headless question/plan runtime probe. Live minimized/background/locked and non-active switching probes remain NOT_TESTED; residual security items tracked in status/threat model.
- **Docs:** ADR 0006, `docs/DEPENDENCIES.md`, API/architecture/configuration/threat model/feasibility/Android/security/README/changelog/AGENTS updated.

### Post-Step 7 follow-ups implemented

- **Desktop session-name parity:** resolver + background sync + mobile primary labels/inline live refresh; 111 Rust/77 Flutter current totals include title tests.
- **Desktop conversation view (TODO item 2):** bounded read-only transcript endpoint (`GET /api/v1/sessions/{id}/conversation`) with grouping/filtering/cursors/bounds; mobile conversation timeline with user/assistant bubbles, collapsible tool cards, inline prompt delivery state/retry, load-older pagination, visible-session delta polling + realtime wake-ups, metadata info sheet, and Activity/Latest exchange/Prompt delivery removal. Near-real-time only (no token streaming/interrupt controls); thinking is shown in activity bundles, and embedded transcript images/text/PDF content are served via the authenticated media endpoint (PDF attachment rows with only external `filePath` stay metadata-only).
- **Session search:** mobile dashboard search field (title/project/directory/session ID, combined with filters, clear button, empty state) and client-side search in local web dashboard.
- **Interactive phone question/plan widgets:** mobile conversation refreshes on `QuestionRequested`/`PlanApprovalRequested`, renders pending `AskUserQuestion` as an inline `QuestionForm`, readable question/plan cards, and a Markdown plan approval screen (`Approve plan`/`Reject plan`); backend ignores duplicate PermissionRequest hooks for AskUserQuestion/ExitPlanMode returning 204; live-verified mock 3-question answer and plan approval from the phone.
- **Conversation activity bundles:** backend includes bounded thinking blocks (no signatures); mobile groups each turn's thinking, sequenced tool calls, scripts, and outputs into one expandable activity card by default; `Settings → Conversation → Bundle thinking & tool steps` persisted and default on.
- **Phone attachments and transcript media:** raw upload/download endpoints (`POST/GET /api/v1/sessions/{id}/attachments`) under `<data_dir>/uploads` with 25 MiB/file, 5 IDs/prompt, 7-day cleanup, sanitized filenames, auth/session scoping, sidecar containment, and raster-only inline serving; transcript media endpoint (`GET /api/v1/sessions/{id}/media/{media_id}`) serves embedded images/text/PDF via opaque line-range/hash/session-bound IDs (sidechain/tampered/foreign rejected, 10 MiB cap); prompt `attachment_ids` append a local-path manifest to final prompt text and persist attachment metadata (`0003_attachments.sql`), with attachment-only prompt default. Mobile adds system Photos/Files picker staging (no storage permissions), upload-then-submit, inline transcript/tool-result/prompt images with zoom viewer, and document tiles with text preview/system save. Multiline attachment prompts tolerate Desktop composer CRLF/whitespace normalization in UIA readback, backend hook confirmation, and mobile merge (`prompt text verification failed after setting composer value` fix). Limitations: no Desktop attachment UI automation (Claude Code reads local paths with its normal permission rules), external-PDF metadata only, no workspace file browser/camera/open-share, uploads plaintext 7-day TTL.
- **Mobile text selection/copy persistence:** cached `CrcTheme` instances, skipped no-op empty conversation delta notifications, cached Markdown text styles, and keyed reverse-list items with `findChildIndexCallback`; long-press selection/toolbar survives polling/rebuilds/new-node shifts; 3 regression tests added; APK rebuilt/installed.
- **Mobile external link opening:** Markdown links + GFM autolinks open externally via dependency-free Android `ACTION_VIEW` channel with http/https/mailto allowlist, control/length checks, snackbars for rejected/failed links; unit + widget tests; APK rebuilt/installed.
- **Official application icon:** clay prompt-tile master in `assets/branding/` with mobile legacy/adaptive/monochrome launcher resources, backend public favicon/SVG/PWA/manifest routes on both listeners (`nosniff`/cache), and dashboard head/header branding; 2 backend asset tests; APK built/installed and backend live-checked.
- **Dashboard folder grouping:** mobile dashboard groups filtered sessions under collapsible folder/project headers with counts and recency ordering; search/filter prune empty groups; widget test added; APK rebuilt/installed.

## Step 8 — Installation, CI/CD and open-source release

- **Done for v0.1.0 pre-release:** release workflow (Windows binaries zip + SHA256SUMS), versioning (`0.1.0`), CHANGELOG, rewritten README with real web + mobile screenshots, Android build-from-source documentation (no Play Store/APK release asset), security/contributor docs, public pre-release publication.
- **Still pending:** Windows installer/updater/uninstaller, startup registration, hook installation/merge/rollback installer, doctor/diagnostic export, dependency notices artifact, clean-machine and real-environment E2E validation.
- **Hook install scope choice (required UX):** installer and local web dashboard must explicitly ask/select between **global hooks** (user-level `~/.claude/settings.json`, applies to all sessions/projects) and **project/session-only hooks** (chosen project's `.claude/settings.json` or session-scoped config, least blast radius; default recommendation). Show current effective scope, never silently install global hooks, back up user settings before merge, preserve unrelated settings/hooks, and make rollback/uninstall remove only entries owned by this project. Dashboard should display active scope and allow switching/removing; after changes, prompt user to start a new session/restart Claude Desktop because hooks load at session start. v0.1.0 documents manual project-scoped hook setup instead.
