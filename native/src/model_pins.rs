//! Shared immutable model manifest for native installers.
pub struct Asset {
    pub name: &'static str,
    pub bytes: u64,
    pub hash: &'static str,
    pub url: &'static str,
}
macro_rules! asset {
    ($name:literal,$size:literal,$sha:literal,$base:literal) => {
        Asset {
            name: $name,
            bytes: $size,
            hash: $sha,
            url: concat!($base, $name),
        }
    };
}
pub const KOKORO: &[Asset] = &[
    asset!(
        "kokoro-v1.0.onnx",
        325532387,
        "7d5df8ecf7d4b1878015a32686053fd0eebe2bc377234608764cc0ef3636a6c5",
        "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/"
    ),
    asset!(
        "voices-v1.0.bin",
        28214398,
        "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
        "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/"
    ),
];
pub const PIPER:&[Asset]=&[
    asset!("en_GB-jarvis-high.onnx",63516687,"6cc4ace257f80b04e222ee669f7cd8285e3edbee3c31d40ae7a75f2b8a2a970a","https://huggingface.co/vishalrao8/piper-jarvis-high/resolve/cfef54cd400ee23f06a7992decc1c597d8d007ae/"),
    asset!("en_GB-jarvis-high.onnx.json",4860,"8a9d54e6f67a4ee433bf35025d5ad50197ca459fcb4ec3a5b8f140492884dce0","https://huggingface.co/vishalrao8/piper-jarvis-high/resolve/cfef54cd400ee23f06a7992decc1c597d8d007ae/"),
];
pub struct Voice {
    pub id: &'static str,
    pub label: &'static str,
    pub assets: &'static [Asset],
}
pub const VOICES: [Voice; 2] = [
    Voice {
        id: "kokoro",
        label: "Kokoro",
        assets: KOKORO,
    },
    Voice {
        id: "piper",
        label: "Piper",
        assets: PIPER,
    },
];
