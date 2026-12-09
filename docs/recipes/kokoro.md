# Kokoro Setup

Kokoro is an optional local TTS engine. The native macOS, Linux and Windows
packages include the inference library. To install just the model, then
verify it before switching away from your current voice:

```sh
jarvis-line kokoro download --accept-license
jarvis-line kokoro verify
jarvis-line kokoro status
jarvis-line tts use kokoro
jarvis-line tts test
```

Before accepting the download, review the upstream
[model release and license](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0).
The CLI checks the pinned file sizes and SHA-256 digests. If a managed file
fails verification, review the source before retrying the download with
`--force`. The [configuration guide](../CONFIGURATION.md) lists the managed
model directory for each platform.

To use a trusted compatible model pair you already have, select it explicitly:

```sh
jarvis-line kokoro configure --model-path /absolute/path/kokoro-v1.0.onnx --voices-path /absolute/path/voices-v1.0.bin
```

`kokoro status` checks readiness; `kokoro verify` specifically checks the
official pair. To test synthesis without an audio device, render to a new file
with `jarvis-line tts render --output test.wav`. To switch back to the platform
voice, run `jarvis-line tts use system`.
