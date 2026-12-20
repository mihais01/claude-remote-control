# Contributing to Claude Remote Control

Thanks for helping improve Claude Remote Control. This project is an independent open-source effort and is not affiliated with Anthropic.

## Ground rules

- Be respectful and constructive. See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- Report security vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in public issues.
- Never commit secrets, personal data, machine-specific paths, private IP addresses, Tailscale hostnames, or real Claude transcripts/prompts. Use synthetic fixtures only.
- Keep pull requests focused. Do not mix unrelated refactors with behavior changes.

## Development setup

Prerequisites for building from source:

- Windows 10/11 (x64)
- Rust toolchain (stable, `rustup`)
- Git for Windows (provides Git Bash used by hooks)
- PowerShell 7 (`pwsh`)
- Optional for the Android app: Flutter stable `3.47.x`, Android SDK (API 24+), JDK 17+

One-time repository setup:

```powershell
pwsh -File scripts/install-git-hooks.ps1
```

This enables the repository-owned hooks in `.githooks/` and installs a pinned, checksum-verified Gitleaks binary to `%USERPROFILE%\.local\bin` if it is missing.

## Build and test

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pwsh -File scripts/test-tooling.ps1
pwsh -File scripts/security-check.ps1 -All -History
pwsh -File scripts/demo.ps1
```

`scripts/demo.ps1` starts a local backend and runs two synthetic Claude Code sessions; see the [README](README.md) for details.

Android app:

```powershell
cd mobile
flutter pub get
flutter analyze
flutter test
cd ..
pwsh -File scripts/setup-android-signing.ps1   # local keystore outside the repo
pwsh -File scripts/build-android.ps1            # release APK + SHA-256
```

Never commit Android signing keys, `key.properties`, or local.properties. Tests use synthetic fixtures/fake transports only.

## What the Git hooks check

- `pre-commit`: Gitleaks scan of staged changes + local-environment privacy scan.
- `commit-msg`: [Conventional Commits](https://www.conventionalcommits.org/) validation.
- `pre-push`: Gitleaks working tree + full history scan, plus commit identity policy.

If a check fails, inspect the reported file/commit locally. Matched values are intentionally not printed. Do not bypass hooks with `--no-verify`; fix the finding instead. If you discover secret material in history, stop and follow [SECURITY.md](SECURITY.md).

## Coding standards

- Rust: `rustfmt` defaults, Clippy clean with `-D warnings`, no `unsafe` unless required for Windows FFI and documented with a safety justification.
- Prefer the simplest design that satisfies the requirement. Avoid speculative abstractions and unnecessary dependencies.
- Treat Claude output, hook payloads, transcripts, and mobile input as untrusted data.
- Hook ingestion stays loopback/local-only. Non-blocking hooks must not delay Claude Code if the backend is unavailable. Interactive hooks must never auto-approve as a failure fallback.
- Update documentation and `docs/IMPLEMENTATION_STATUS.md` when behavior or known limitations change.
- Do not document unimplemented functionality as operational.

## Branching and commits

- Branch from `main` using descriptive names, e.g. `feat/session-registry`, `fix/pairing-expiry`.
- Commit in small, cohesive changes using Conventional Commits:

```text
<type>(<scope>): <concise description>
```

Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`.

Examples:

```text
feat(backend): persist session events in SQLite
fix(security): reject expired permission responses
docs(feasibility): record Desktop hook probe results
```

- Do not add AI attribution trailers or co-author lines.
- Use your GitHub noreply email for commits if you do not want a personal email published.

## Pull requests

- Describe motivation, behavior changes, and compatibility impact.
- List the commands/tests you ran and their results.
- Include screenshots only with synthetic demonstration data (no real prompts, paths, tokens, or private projects).
- Confirm the security checklist in the PR template.
- Keep generated artifacts, local logs, databases, and runtime configs out of the diff.

## Adding synthetic fixtures

Store sanitized or fully synthetic payloads under `tests/fixtures/`. Replace real session IDs, paths, repository names, and message content with obvious synthetic values (for example `C:\work\demo-project`, `00000000-0000-0000-0000-000000000001`). Never copy a real transcript.

## Architecture and decisions

- Architecture and step plan: [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md)
- Feasibility findings: [docs/FEASIBILITY.md](docs/FEASIBILITY.md)
- Architecture decisions: [docs/decisions/](docs/decisions/)
- Threat model: [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md)
- Agent instructions: [AGENTS.md](AGENTS.md)
