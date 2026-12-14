# Native runtime

The [shared desktop](../apps/desktop/README.md) uses Rust and GPUI on Windows and macOS. Its bundled Rust CLI handles the watcher, audio worker, Codex and Claude Code hooks, setup, queue, diagnostics and local Piper and Kokoro speech. Neither desktop requires Python or a package manager for playback. On Mac, you can run the same CLI from Terminal.

```sh
"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line" --help
```

Windows and Linux archives include the runtime and shared libraries. The older SwiftUI and Win32 interface sources are retained for reference. The release packages build the shared UI from `apps/desktop`.

## Speech and settings

One watcher tracks session files by cursor. It saves a receipt alongside the
queued line so that a watcher restart can resume without skipping that line or
queuing it again. One worker owns playback across sessions. The two local
voices run with the bundled CPU ONNX Runtime and eSpeak
NG. Install model files through Setup Assistant or Voice Library. A live watcher
requests one silent warm-up for the selected local voice. The worker caches at
most one model. Browsing does not start inference; previews and compatibility
checks use a separate short-lived process. An RSS exit does not trigger repeated
warm-ups of the same model. The normal playback path passes audio in memory to
AVFoundation on macOS, the Windows audio API, or a supported Linux player.
Explicit file mode or a playback fallback can still create a temporary file.

### Worker memory and restarts

The worker checks resident memory between jobs. Above the configured threshold
(512 MiB by default), it finishes the current line and exits without claiming
the next one. If work remains, it launches a replacement under the runtime
lock. The watcher also checks for pending work on each heartbeat. A fresh worker
can take one job even when its starting footprint exceeds the threshold.
This is a soft limit, not a cap during synthesis.

The queue records a bounded 90-second history of hashed session/message ID
pairs in the same write that removes each claimed job. A late duplicate cannot
replay that job during a planned handoff while the receipt is valid. Normal
expiry, cancellation and queue limits still apply. If a process is forcibly
killed during playback, the interrupted line is not retried: the runtime cannot
know how much the listener heard.

The scheduled macOS soak runs 500 silent Piper renders in one process. It
checks peak RSS against 512 MiB and fails if median RSS in the final 100 renders
exceeds the median of renders 101–200 by more than 64 MiB.

### Voice settings

- **Piper:** the guided English voice uses a length scale of `1.25` unless
  overridden. The worker uses the sample rate in the voice's model metadata.
- **Kokoro:** the guided English blend is `bm_george:70,bm_lewis:30`. Compatible
  models and voices can be selected through configuration. See the
  [voice contract](../native/src/voices/README.md).
- Existing settings and externally configured models are not deleted. Known
  unmodified legacy Piper scripts are recognized without executing Python.
  A user-supplied custom command still needs whatever that command requires.
- Windows and Linux ship the native CLI as an archive: keep the binaries,
  shared libraries and dictionaries together. Older pip installations are
  separate and are not converted or removed automatically.

## Verify a build

On an Apple silicon Mac with Xcode and PowerShell, run these commands from the repository root.

```sh
cargo build --locked --manifest-path native/Cargo.toml
cargo test --locked --manifest-path apps/desktop/Cargo.toml --features gpui_platform/runtime_shaders
bash scripts/verify-macos-artifacts.sh
```

The artifact check mounts the DMG read-only, checks its signatures and the
absence of Python in the runtime, and runs setup, two-session delivery and
clean uninstall against temporary homes. To include real speech synthesis, set
`JARVIS_TEST_PIPER_MODEL` to a Piper ONNX file (with its adjacent JSON),
`JARVIS_TEST_KOKORO_MODEL` to the Kokoro ONNX, and `JARVIS_TEST_KOKORO_VOICES`
to its voices file. The test renders with an empty PATH, checks non-silent PCM
and asks the native player to decode it without playing it. This does not test
the user's speakers or install an app into Applications.

On a supported Windows or Linux build host, create the complete portable
archive from the repository root:

```sh
cargo run --locked --manifest-path tools/package/Cargo.toml -- package
```

Verify the resulting archive with
`cargo run --locked --manifest-path tools/verify/Cargo.toml -- portable-cli <archive>`.
On Windows, use a disposable GitHub-hosted runner: known folders follow the
account, not a temporary home variable.

For the optional macOS release check, review the [Kokoro release](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0)
and [pinned Piper model](https://huggingface.co/vishalrao8/piper-jarvis-high/tree/cfef54cd400ee23f06a7992decc1c597d8d007ae).
After building the app, the following command downloads and verifies both
official model pairs in disposable homes:

```sh
cargo run --locked --manifest-path tools/verify/Cargo.toml -- macos-voice-install "apps/macos/JarvisLine/dist/Jarvis Line.app" --accept-licenses
```
