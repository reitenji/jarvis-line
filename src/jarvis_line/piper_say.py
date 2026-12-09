"""One utterance in the optional Piper venv. stdin is text, never shell input."""
import json
import sys
import wave
from array import array
from pathlib import Path


def render(model: Path, volume: float, output: str | None, text: str, *, length_scale: float = 1.25) -> int:
    import numpy as np
    import onnxruntime as ort
    from piper_tts import PiperConfig, PiperVoice, SynthesisConfig

    options = ort.SessionOptions()
    options.intra_op_num_threads = 2
    options.inter_op_num_threads = 1
    options.enable_cpu_mem_arena = False
    voice = PiperVoice(
        config=PiperConfig.from_dict(json.loads(Path(str(model) + ".json").read_text(encoding="utf-8"))),
        session=ort.InferenceSession(str(model), sess_options=options, providers=["CPUExecutionProvider"]),
    )
    rate = voice.config.sample_rate

    def chunks():
        pause = np.zeros(round(rate * 0.15), dtype=np.float32)
        for index, chunk in enumerate(voice.synthesize(text, SynthesisConfig(length_scale=length_scale))):
            data = chunk.audio_float_array
            if not data.size:
                continue
            rms = max(float(np.sqrt(np.mean(data**2))), 1e-6)
            peak = max(float(np.max(np.abs(data))), 1e-6)
            if index:
                yield pause
            yield data * (volume * min(0.08 / rms, 0.85 / peak))

    if output:
        with wave.open(output, "wb") as wav:
            wav.setparams((1, 2, rate, 0, "NONE", "not compressed"))
            for data in chunks():
                wav.writeframesraw((data * 32767).astype("<i2").tobytes())
        return 0

    try:
        import sounddevice as sd
    except (ImportError, OSError):
        return 2

    return play_chunks(chunks(), rate, sd)


def play_chunks(chunks, rate, device) -> int:
    # Piper generates whole sentences. Never leave CoreAudio waiting for the next one.
    pcm = array("f")
    for data in chunks:
        if len(pcm) + len(data) > rate * 60:  # At 22.05 kHz mono float32 this is about 5 MiB.
            raise ValueError("Spoken status exceeds the one-minute audio limit")
        pcm.frombytes(memoryview(data).cast("B"))
    if not pcm:
        return 0
    try:
        device.play(pcm, rate, blocking=False, latency="high")
    except Exception:
        return 2
    try:
        device.wait(ignore_errors=False)
        return 0
    except Exception:
        return 3  # The device started; never replay possibly audible samples.


if __name__ == "__main__":
    try:
        code = render(Path(sys.argv[1]), float(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else None,
                      sys.stdin.read(1000))
    except Exception:
        code = 4
    sys.exit(code)
