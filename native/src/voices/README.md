# Native voice runtime

`synthesize_wav(cfg, text)` returns a complete mono PCM16 WAV, with volume
already applied, without creating files or starting a player. It caps output at
60 seconds. `synthesize(cfg, text, out)` writes those same bytes atomically.
Warm-up can discard the memory result: renders share at most one ONNX session,
invalidate it on model replacement, and release it after `warm_tts: false`.

Assistant playback and previews use the same level control for Piper, Kokoro
and macOS system voices. With Boost Off, 100% matches the previous Strong
setting at full volume. The slider applies linear gain from silence to that
reference, so 50% is about 6 dB quieter. Normal and Strong multiply the gain by
1.2 and 1.45 respectively. Peak limiting reduces the audible difference on
loud passages. Manual exports without an assistant boost setting retain
their original volume scale. Chimes use their own control.

On macOS, Piper playback adds 750 ms of silence to the same audio stream when
there has been no successful Piper playback in the last four seconds. This
gives sleeping audio outputs time to wake without keeping them awake between
notifications. It does not alter exported WAVs, voice speed, or volume.

Place the launcher in `runtime/bin/` and the **complete** eSpeak NG 1.52
dictionary tree in `runtime/share/espeak-ng-data/`, including `phondata`,
`phontab`, `phonindex`, dictionaries, language files and voices. The CPU
ONNX Runtime is 1.23.2 (API 23). No user-side Python, pip or model conversion.

| Platform | Required in `runtime/lib/` | Managed `Voices/` directory |
| --- | --- | --- |
| macOS | `libonnxruntime.dylib`, `libespeak-ng.dylib` | `~/Library/Application Support/Jarvis Line/Voices` |
| Linux x86_64/aarch64 | `libonnxruntime.so`, `libonnxruntime_providers_shared.so`, `libespeak-ng.so` | `$XDG_DATA_HOME/jarvis-line/Voices` or `~/.local/share/jarvis-line/Voices` |
| Windows x64 | `onnxruntime.dll`, `onnxruntime_providers_shared.dll`, `libespeak-ng.dll`, `msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` | LocalAppData known folder + `Jarvis Line/Voices` |

The [macOS bundle script](../../../apps/macos/JarvisLine/scripts/bundle-voice-libs.sh)
and [portable packaging manifest](../../../scripts/bundle-portable-voice-libs.json)
own the inputs. For Linux and Windows, the loader embeds the library hashes
from that manifest and rejects changed or unexpected loadable files. Linux
loads the verified bytes via sealed memfds and `/proc/self/fd`; Windows keeps
the verified files open and restricts dependency lookup to their directory
and System32. The installed executable, OS loader and bundled dictionaries
are trusted; do not stage a writable or redirected dictionary tree.

| Backend | Model files | Configuration |
| --- | --- | --- |
| Piper | `en_GB-jarvis-high.onnx` and adjacent `.onnx.json` | `piper_model_path` or managed/legacy model directory; `piper_length_scale` defaults to 1.25. Sample rate and eSpeak voice come from the sidecar. |
| Kokoro | `kokoro-v1.0.onnx` and `voices-v1.0.bin` (stored NPZ of float32 styles) | `model_path`, `voices_path`, `voice` (default `bm_george:70,bm_lewis:30`), `lang` (default `en-gb`), `speed` (default 1.08). Output is 24 kHz. |

Both use `volume` in [0, 1]. Install managed pairs in
`Voices/{Piper,Kokoro}/models/`, **not** the executable or dictionary directory.
Renders hold a shared flock on the voice directory on Unix or an open handle
without delete sharing on Windows. Installers must replace the directory
transactionally. Explicit local model paths remain read-only. The compiled-in [v1 vocabulary](https://github.com/thewh1teagle/kokoro-onnx/blob/3596b26764286a7de9d90c363e988d50578918e5/src/kokoro_onnx/config.json)
is model metadata, not a separate installer download.

Run the offline real-model check with `VOICE_TEST_RUNTIME` pointing to the
staged runtime, `VOICE_TEST_KOKORO_DIR` to the model pair,
`VOICE_TEST_PIPER_MODEL` to the ONNX file, and `VOICE_TEST_OUTPUT` to a new
directory. The check writes WAV files without playback. By default it tests
both engines. Set `VOICE_TEST_ENGINE` to `piper` or `kokoro` to test just
that engine with its matching model files.

```sh
cargo test --locked --manifest-path native/Cargo.toml --lib voices::tests -- --include-ignored --nocapture
```
