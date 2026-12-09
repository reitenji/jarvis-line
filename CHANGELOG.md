# Changelog

## 0.1.0 - 2026-12-09

- The macOS app and portable CLIs now run Piper and Kokoro without installing Python.
- The watcher resumes across sessions and restarts without re-queuing delivered lines.
- The release includes an Apple silicon DMG and its SHA-256 checksum. Windows x64 and Linux x64/ARM64 remain preview build targets.
- Replace the installed app in Applications to keep existing voice settings and models. Custom speech commands still need their own dependencies.
