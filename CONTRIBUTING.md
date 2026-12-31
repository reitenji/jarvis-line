# Contributing to Jarvis Line

Thanks for helping make Jarvis Line more reliable across agents, TTS engines, and operating systems.

## Choose the Right Channel

- Ask setup and usage questions in [Q&A Discussions](https://github.com/reitenji/jarvis-line/discussions/categories/q-a).
- Propose early feature ideas in [Ideas Discussions](https://github.com/reitenji/jarvis-line/discussions/categories/ideas).
- Report reproducible defects with the [bug report form](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml).
- Report documentation problems with the [documentation form](https://github.com/reitenji/jarvis-line/issues/new?template=documentation.yml).
- Report vulnerabilities privately through [GitHub Security Advisories](https://github.com/reitenji/jarvis-line/security/advisories/new).

## Development Setup

Fork the repository, then create a focused branch from the upstream `develop` branch:

```bash
git clone https://github.com/YOUR-USERNAME/jarvis-line.git
cd jarvis-line
git remote add upstream https://github.com/reitenji/jarvis-line.git
git fetch upstream
git switch -c feature/short-description upstream/develop
cargo build --locked --manifest-path native/Cargo.toml
```

Use `feature/*` for features and `fix/*` for bug fixes. Do not target `main` directly. Maintainers promote reviewed changes from `develop` to `main` for releases.

## Verification

From the repository root, use stable Rust and Cargo to run the runtime and tooling tests:

```bash
cargo test --locked --manifest-path native/Cargo.toml
cargo test --locked --manifest-path tools/package/Cargo.toml
cargo test --locked --manifest-path tools/verify/Cargo.toml
cargo test --locked --manifest-path tools/checks/Cargo.toml
```

For queue or worker changes on macOS/Linux, run the longer native soak:

```bash
cargo test --locked --manifest-path native/Cargo.toml --test worker_soak extended_multi_session -- --ignored --exact
```

For [shared desktop](apps/desktop/README.md#development) changes on Windows or Mac, format and test the Rust and GPUI application.

```sh
cargo fmt --manifest-path apps/desktop/Cargo.toml --check
cargo test --locked --manifest-path apps/desktop/Cargo.toml
```

On Apple silicon, add `--features gpui_platform/runtime_shaders` to the test command. Use Xcode and PowerShell to verify the bundle with `bash scripts/verify-macos-artifacts.sh`. The old Win32 interface is legacy source. Changes to current desktop controls belong in `apps/desktop`.

See the [runtime notes](docs/RUST-RUNTIME.md) for native CLI integration and optional real-model checks.

Explain in the pull request which platform-specific checks you could not run.

## Bug Reports and Privacy

Generate a small redacted report before opening a bug:

```bash
jarvis-line support-report --output ./jarvis-line-issue.md
```

Review the Markdown and paste only the useful sections into the issue form. Never upload ZIP support bundles, raw private logs, credentials, model files, or unrelated session content.

Read [PRIVACY.md](PRIVACY.md) before sharing diagnostics or configuring an
API-backed custom TTS command.

## Pull Requests

Keep each pull request focused on one behavior or documentation goal. Include:

- a clear problem statement and summary
- tests or reproducible verification evidence
- documentation for user-facing changes
- a link to the relevant issue or discussion when one exists

By participating, you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Releasing one platform

Set the target’s stable version in `native/versions.txt`. Match the Mac version in Info.plist and increment its build number, or match the Windows version in apps/windows/Cargo.toml and the legacy resources. Shared Cargo and plugin versions identify the source revision separately. Test the selected release with `cargo run --locked --manifest-path tools/checks/Cargo.toml -- version macos-v1.5.0` (substitute the target tag) and run `bash .github/release/test-release.sh`.

After review, tag the verified main commit with exactly one of `macos-vX.Y.Z`, `windows-vX.Y.Z` or `linux-vX.Y.Z`. Release Artifacts builds only that platform. It verifies uploaded assets before publishing the stable release. Keep the shared GitHub Latest pointer on v1.4.0 for legacy clients. New desktop clients select the highest stable version for their own platform from recent releases. Point download links directly at the platform tag. Never move a published tag or overwrite an existing asset.
