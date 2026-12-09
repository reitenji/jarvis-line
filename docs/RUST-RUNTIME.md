# Native runtime

The app ships a Rust CLI, watcher, and audio worker. The Codex hooks, setup,
configuration, queue, diagnostics, and Piper and Kokoro inference do not need
Python, pip, or Homebrew on the user's Mac. The Swift app uses the same CLI as
Terminal:

```sh
"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line" --help
```

**Runtime vs. repository:** Installing the DMG does not install Python. The
source tree still contains a separate Python CLI (`src/jarvis_line`), its wheel
configuration, and Python tests and packaging tools used by CI. Those files
are not the implementation launched by the Mac app.

## Speech and settings

One watcher tracks session files by cursor. It saves a receipt alongside the
queued line so that a watcher restart can resume without skipping that line or
queuing it again. One worker owns playback across sessions. The two local
voices run with the bundled CPU ONNX Runtime and eSpeak
NG; the model files are installed separately through Setup Assistant. At most
one model is kept warm. The normal playback path passes audio in memory to
AVFoundation on macOS, the Windows audio API, or a supported Linux player.
Explicit file mode or a playback fallback can still create a temporary file.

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

```sh
cargo test --locked --manifest-path native/Cargo.toml
JARVIS_TEST_NATIVE_CLI="$PWD/native/target/debug/jarvis-line" swift test --package-path apps/macos/JarvisLine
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

On Windows and Linux, `python scripts/package-native-cli.py` builds the
archive. The packager uses Python on the build host; archive users do not.
The CI job unpacks the artifact, exercises two independent sessions and runs
the pinned-model synthesis check. Windows uses a disposable runner account
because its known folders cannot be redirected by setting `USERPROFILE`.

For the opt-in network release check, review the [Kokoro release](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0)
and [pinned Piper model](https://huggingface.co/vishalrao8/piper-jarvis-high/tree/cfef54cd400ee23f06a7992decc1c597d8d007ae), then run:

```sh
python3 -IB scripts/verify-macos-voice-install.py "apps/macos/JarvisLine/dist/Jarvis Line.app" --accept-licenses
```

This downloads 417 MB into disposable homes, checks all four SHA-256 pins,
and renders non-silent audio without playback. With the selected model pair
broken, rendering must fail without producing a WAV even with System configured
as fallback. The test also selects and renders compatible external model pairs;
an external file need not match the release digest, but `piper verify` and
`kokoro verify` always mean **official** verification.
