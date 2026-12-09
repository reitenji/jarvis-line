import ctypes
import io
import shutil
import subprocess
import sysconfig
import wave
from pathlib import Path
from types import SimpleNamespace

import pytest

from jarvis_line import completion_chime as chime


@pytest.fixture(scope="module")
def native_library(tmp_path_factory):
    if chime.library is not None:
        lib = chime.library()
        if lib is not None:
            return lib
    rustc = shutil.which("rustc")
    if rustc is None:
        pytest.skip("no native library or Rust compiler available")
    source = Path(__file__).resolve().parents[1] / "native" / "src" / "chime.rs"
    suffix = sysconfig.get_config_var("SHLIB_SUFFIX") or ".dll"
    lib_path = tmp_path_factory.mktemp("native-chime") / f"chime{suffix}"
    subprocess.run(
        [rustc, "--edition=2021", "--crate-type=cdylib", source, "-o", lib_path],
        check=True,
    )
    return ctypes.CDLL(str(lib_path))


@pytest.fixture(autouse=True)
def clear_chime_cache():
    chime._wav_bytes.cache_clear()
    yield
    chime._wav_bytes.cache_clear()


@pytest.mark.parametrize("volume", [0.0, 0.001, 0.375, 1.0])
def test_native_wav_matches_python(native_library, monkeypatch, volume):
    reference = chime._python_wav_bytes(volume)
    monkeypatch.setattr(chime, "library", lambda: native_library)
    monkeypatch.setattr(chime, "_python_wav_bytes", lambda _: pytest.fail("unexpected fallback"))
    payload = chime.wav_bytes(volume)
    with wave.open(io.BytesIO(payload), "rb") as wav:
        assert wav.getparams()[:5] == (1, 2, 24_000, 8640, "NONE")
    assert payload == reference


@pytest.mark.parametrize("loader", [None, lambda: None, lambda: object()])
def test_fallback_without_native_chime(monkeypatch, loader):
    monkeypatch.setattr(chime, "library", loader)
    assert chime.wav_bytes(0.375) == chime._python_wav_bytes(0.375)


def test_short_native_write_is_not_returned_as_a_wav(monkeypatch):
    def short_write(volume, buffer, capacity):
        buffer[0] = 0xff
        return capacity - 1

    monkeypatch.setattr(chime, "library", lambda: SimpleNamespace(jarvis_line_chime_wav=short_write))
    assert chime.wav_bytes(0.5) == chime._python_wav_bytes(0.5)
