# Claude Remote Control

Monitor and control Claude Code sessions running in the official Claude Desktop app on Windows from your phone or a web browser over a private network (Tailscale recommended).

This is an independent open-source project. It is not affiliated with, endorsed by, or supported by Anthropic.

## Screenshots

Captured from the real web dashboard and Flutter Android app using synthetic demo data.

| Web dashboard (dark) | Web conversation (light) |
|---|---|
| ![Web dashboard](docs/images/web-dashboard-dark.png) | ![Web conversation](docs/images/web-session-light.png) |
| **Web question / approval (dark)** | **Web dashboard (light)** |
| ![Web question](docs/images/web-question-dark.png) | ![Web dashboard light](docs/images/web-dashboard-light.png) |
| **Mobile dashboard (dark)** | **Mobile conversation (dark)** |
| ![Mobile dashboard](docs/images/mobile-dashboard-dark.png) | ![Mobile conversation](docs/images/mobile-session-dark.png) |
| **Mobile approvals (dark)** | **Mobile question (dark)** |
| ![Mobile approvals](docs/images/mobile-approvals-dark.png) | ![Mobile question](docs/images/mobile-question-dark.png) |

## Features

- **Remote approvals:** approve or reject Claude Code `PermissionRequest` prompts from the web dashboard or Android app, with explicit high-risk command confirmation. Interactive hooks never auto-approve on failure or timeout.
- **Questions and plans:** answer `AskUserQuestion` prompts and approve, revise, or reject `ExitPlanMode` plans remotely.
- **Live sessions:** dashboard with stats, pending-approval callout, search, state filters, collapsible folder groups, and Collapse all / Expand all.
- **Conversation view:** Desktop-like timeline with user/assistant Markdown bubbles, compact expandable activity bundles (thinking + tool steps), tool inputs/results, inline media/documents, prompt delivery states, retry/resend controls, and load-older history.
- **Prompt submission:** send prompts and attachments to a tracked Claude Desktop session through Windows UI Automation (`crc-uia`). Sessions can be created and archived remotely.
- **Notifications (optional):** privacy-safe alerts through a self-hosted ntfy server; per-session mute/reminders and quiet hours.
- **Private by design:** local listener is loopback-only; remote listener requires paired devices and must bind a private interface such as Tailscale. No public exposure.

## Requirements

- Windows 10/11 (x64) workstation with Claude Desktop installed.
- Tested Claude Desktop versions: `19.28495.1.0`, `19.39161.4.0`. Other versions fail closed; run `crc-uia self-check` for diagnostics.
- Tailscale (or an equivalent private VPN) reachable from the phone/browser.
- Web dashboard: any modern browser.
- Android app (optional): build it yourself from source — see [Android app](#android-app). **The Android app is not distributed on Google Play and no prebuilt APK is attached to releases.**
- Rust stable (source builds only); Flutter stable + Android SDK (Android builds only).

## Download

Get the latest pre-release from [GitHub Releases](https://github.com/mihais01/claude-remote-control/releases).

The Windows release zip contains:

```text
crc-backend.exe
crc-hook.exe
crc-uia.exe
config/default.toml
config/example.toml
README.md
LICENSE
```

`SHA256SUMS.txt` is attached to the release for verification:

```powershell
Get-FileHash .\crc-windows-x64-v0.1.0.zip -Algorithm SHA256
# Compare with the value in SHA256SUMS.txt
```

## Quick start (Windows)

1. **Extract** the release zip to a folder (keep the three `.exe` files together; `crc-uia.exe` is found next to `crc-backend.exe` by default).
2. **Configure** — copy `config/example.toml` to `%APPDATA%\claude-remote-control\config.toml` and replace the placeholder bindings:

   ```toml
   bind_local = "127.0.0.1:8787"
   bind_remote = "100.x.y.z:8787"   # your workstation's Tailscale IP; never a public interface
   ```

   Leave out `bind_remote` for local-only use. See [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for all options and environment overrides.
3. **Start the backend:**

   ```powershell
   .\crc-backend.exe
   ```

   It reads `%APPDATA%\claude-remote-control\config.toml` automatically. Open `http://127.0.0.1:8787/` on the workstation to confirm it is live.
4. **Enable hooks for a project** (manual in v0.1.0). Add a project-scoped `.claude/settings.json` in the project folder you open in Claude Desktop. Replace `<PATH>` with the absolute path to `crc-hook.exe`, back up any existing file, and restart Claude Desktop / start a new session:

   ```json
   {
     "hooks": {
       "SessionStart": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "UserPromptSubmit": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "PreToolUse": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "PostToolUse": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "PostToolUseFailure": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "PermissionRequest": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "Notification": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "Stop": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "StopFailure": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "TaskCompleted": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "SubagentStart": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "SubagentStop": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }],
       "SessionEnd": [{ "matcher": "", "hooks": [{ "type": "command", "command": "<PATH>\\crc-hook.exe" }] }]
     }
   }
   ```

   - Project-scoped hooks (recommended) apply only to that project. Global hooks in `%USERPROFILE%\.claude\settings.json` apply to every project — back up and merge carefully if you choose global scope.
   - In JSON, backslashes in the command path must be doubled, for example `"C:\\Tools\\claude-remote-control\\crc-hook.exe"`.
   - Hooks are loopback-only and load at session start; restart Claude Desktop or start a new session after editing settings.
   - Custom `bind_local` port: set `CRC_BACKEND_URL=http://127.0.0.1:<port>` for the hook process (for example in the project settings `env` or a wrapper script).
   - Rollback: remove the hook entries (or restore your backup) and restart Claude Desktop.
5. **Pair a device:** click **Create pairing code** on the local dashboard `http://127.0.0.1:8787/`, then on the phone/browser open `http://<workstation-tailscale-ip>:8787/` and enter the single-use code.
6. **Use it:** open a Claude Code session in Claude Desktop and work from the web dashboard or Android app. Run `crc-uia self-check` before relying on remote prompt submission.

## Android app

The Android companion app is open source and built from this repository. It is **not** on Google Play, and prebuilt APKs are not published in GitHub Releases.

Prerequisites: Flutter `3.47.x` stable, Android SDK (API 24+ target), JDK 17+.

```powershell
cd mobile
flutter pub get
flutter analyze
flutter test
flutter build apk --release
```

APK output: `mobile/build/app/outputs/flutter-apk/app-release.apk`.

From the repository root you can also run:

```powershell
pwsh -File scripts/build-android.ps1            # analyze + test + release APK
pwsh -File scripts/build-android.ps1 -Install   # also adb install when a phone is connected
```

To sign with your own release keystore, run `pwsh -File scripts/setup-android-signing.ps1` once (keystore stays outside the repo; never commit keys), or build with the default debug signing for personal use. Install the APK on the phone (`adb install -r ...` or copy it and allow installation from your file manager). Full details: [docs/ANDROID.md](docs/ANDROID.md).

The app connects over your private network (Tailscale recommended), stores its device token in Android Keystore-backed storage, supports multiple workstation profiles, and links to the web dashboard API. Push notifications require an optional self-hosted ntfy server; see [docs/NOTIFICATIONS.md](docs/NOTIFICATIONS.md).

## Build from source (all platforms)

```powershell
cargo build --release --workspace
```

Binaries: `target\release\crc-backend.exe`, `crc-hook.exe`, `crc-uia.exe`.

Development/test commands:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pwsh -File scripts/demo.ps1              # local synthetic demo + pairing code
cd mobile; flutter pub get; flutter analyze; flutter test; cd ..
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup.

## Security and limitations

- **Private network only:** bind the remote listener to a Tailscale/WireGuard address; never port-forward or expose it publicly. The local listener is loopback-only.
- **Windows + Claude Desktop required** for UI automation (`crc-uia`). Locked, minimized, hidden, or unsupported Desktop versions fail closed; non-empty local drafts are preserved.
- **No automatic approval:** on timeout/expiry/backend loss, hooks fall back locally or leave prompts `DELIVERY_UNCERTAIN`; they never auto-approve or auto-resend.
- **No Windows installer/updater yet:** v0.1.0 is configured manually as above. Hook installation scope UI and installer/updater are planned for later.
- **State at rest is not encrypted:** the local SQLite database contains session metadata, prompts, interaction history, and hashed device tokens. Protect it with OS account permissions.
- **Attachments:** uploads are stored plaintext under the backend data directory with a 7-day TTL and are passed to Claude Code as local file paths; they are not attached through Desktop UI automation.
- See [SECURITY.md](SECURITY.md), [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md), and [docs/FEASIBILITY.md](docs/FEASIBILITY.md) for the full threat model, tested versions, and known limitations.

## Documentation

- [API and OpenAPI contract](docs/API.md) · [docs/openapi.yaml](docs/openapi.yaml)
- [Architecture](docs/ARCHITECTURE.md) · [Configuration](docs/CONFIGURATION.md) · [Android app](docs/ANDROID.md)
- [Notifications](docs/NOTIFICATIONS.md) · [Dependencies](docs/DEPENDENCIES.md) · [Implementation status](docs/IMPLEMENTATION_STATUS.md)

## License

MIT. See [LICENSE](LICENSE).
