# Third-Party Notices

The native app and CLI include separately licensed runtime components.
The optional voices are separate downloads, not embedded model weights.

## Shared desktop

Windows and Mac packages include the Rust desktop built with [GPUI](https://gpui.rs/). The packaged `licenses/desktop` directory contains the desktop lockfile, `metadata.json` with the resolved crate versions and license references, and `notices.zip` with upstream notices. On Mac this directory is under `Contents/Resources/runtime` inside the app.

## Native Runtime

The macOS build uses the [Microsoft ONNX Runtime](https://github.com/microsoft/onnxruntime)
native release and [eSpeak NG](https://github.com/espeak-ng/espeak-ng) 1.52.0.
The latter supplies phonemes and dictionaries to both neural models. Build
inputs are pinned by SHA-256 per architecture. ONNX Runtime's MIT license and
third-party notices, eSpeak NG's GPLv3 license and corresponding source archive
are in `Contents/Resources/runtime/licenses`. The
[espeakng-loader](https://github.com/thewh1teagle/espeakng-loader) archive
supplies only native library/data files; its Python loader is not shipped.

The Linux and Windows archives use the equivalent platform libraries and
dictionaries. Their `licenses/voice-libs.json` identifies the exact binaries,
download sources and checksums, with additional notices alongside that file.

The native launcher and companion library also use Rust. In the same
`licenses` directory, `native/<crate>-<version>/` contains upstream notices
from the crates in `native/Cargo.lock`, including the Unicode license for
`unicode-ident`. Packaging verifies the cached crate archives against the
lockfile. `native/metadata.json` lists their versions, sources, checksums and
declared licenses; it covers the whole lockfile, not just crates linked on
one architecture.

`native/rust-std/` contains the available standard-library notices and
license texts from the build toolchain. The index also links to that exact
Rust revision's copyright and license records, including when a toolchain
omits local copies. Rust generally uses MIT or Apache-2.0, with exceptions
for individual components; see the [Rust licensing policy](https://rust-lang.org/policies/licenses/).
No license files are fetched when the app runs.

## Kokoro

- [`kokoro-onnx`](https://github.com/thewh1teagle/kokoro-onnx) is the MIT
  upstream reference; it is not a runtime dependency.
  The native tokenizer uses the same [v1 vocabulary](https://github.com/thewh1teagle/kokoro-onnx/blob/3596b26764286a7de9d90c363e988d50578918e5/src/kokoro_onnx/config.json).
- The pinned `kokoro-v1.0.onnx` and `voices-v1.0.bin` assets are obtained from
  the upstream [`model-files-v1.0` release](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0).
  The upstream project identifies the model as Apache-2.0 licensed.
- Jarvis Line does not bundle those model assets in its app or CLI archives.
  The download requires explicit license acceptance and verifies
  pinned file size and SHA-256 values before installation.

## Piper

The optional English voice is downloaded from
[vishalrao8/piper-jarvis-high](https://huggingface.co/vishalrao8/piper-jarvis-high).
The author lists MIT and describes the model as an independent fan project.
It is not an official character voice or an endorsement. The native CLI runs
the selected ONNX model directly using the libraries listed above. Review
the upstream model terms before downloading it.

## Other Optional Tools

System speech tools and optional custom TTS providers are described in
[docs/TTS.md](docs/TTS.md). Jarvis Line
does not grant rights to third-party services, voices, models, or content; users
must follow the license and usage terms of the components they choose.

Release automation uses the Apache-2.0 licensed
[`anchore/sbom-action`](https://github.com/anchore/sbom-action) and Syft to
generate an SPDX JSON bill of materials from the artifacts built at the release
tag. These tools are used in GitHub Actions and are not installed by Jarvis Line
at runtime.
