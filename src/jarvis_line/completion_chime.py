from __future__ import annotations

import ctypes
import io
import math
import struct
import wave
from functools import lru_cache

try:
    from jarvis_line.native_core import library
except ModuleNotFoundError as exc:
    if exc.name != "jarvis_line.native_core":
        raise
    library = None  # Standalone installs may not include the native loader.


SAMPLE_RATE = 24_000
_DURATION_SECONDS = 0.36
_MASTER_AMPLITUDE = 0.12
_FRAME_COUNT = int(SAMPLE_RATE * _DURATION_SECONDS)
_WAV_SIZE = 44 + 2 * _FRAME_COUNT


def _tone(time_seconds: float, start: float, duration: float, frequency: float) -> float:
    local_time = time_seconds - start
    if local_time < 0 or local_time >= duration:
        return 0.0
    attack = min(1.0, local_time / 0.012)
    release = min(1.0, (duration - local_time) / 0.065)
    decay = math.exp(-2.4 * local_time / duration)
    return math.sin(2.0 * math.pi * frequency * local_time) * attack * release * decay


def _normalized_volume(value: object) -> float:
    if isinstance(value, bool):
        return 1.0
    try:
        volume = float(value)
    except (TypeError, ValueError):
        return 1.0
    if not math.isfinite(volume):
        return 1.0
    return round(max(0.0, min(volume, 1.0)), 3)


def wav_bytes(volume: float = 1.0) -> bytes:
    return _wav_bytes(_normalized_volume(volume))


@lru_cache(maxsize=32)
def _wav_bytes(volume: float) -> bytes:
    lib = library() if library is not None else None
    render = getattr(lib, "jarvis_line_chime_wav", None)
    if render is not None:
        render.argtypes = (ctypes.c_double, ctypes.POINTER(ctypes.c_uint8), ctypes.c_size_t)
        render.restype = ctypes.c_size_t
        buffer = (ctypes.c_uint8 * _WAV_SIZE)()
        if render(volume, buffer, len(buffer)) == len(buffer):
            return bytes(buffer)
    return _python_wav_bytes(volume)


def _python_wav_bytes(volume: float) -> bytes:
    frames = bytearray()
    for index in range(_FRAME_COUNT):
        time_seconds = index / SAMPLE_RATE
        signal = (
            0.72 * _tone(time_seconds, 0.0, 0.22, 523.25)
            + 0.72 * _tone(time_seconds, 0.095, 0.235, 659.25)
        )
        sample = max(-1.0, min(1.0, signal * _MASTER_AMPLITUDE * volume))
        frames.extend(struct.pack("<h", round(sample * 32767)))

    output = io.BytesIO()
    with wave.open(output, "wb") as audio:
        audio.setnchannels(1)
        audio.setsampwidth(2)
        audio.setframerate(SAMPLE_RATE)
        audio.writeframes(frames)
    return output.getvalue()
