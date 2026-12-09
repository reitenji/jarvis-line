"""Render both installed models without a user config, interpreter or audio device."""
import argparse
import array
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import time
import wave


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("cli", type=Path)
    for arg in ("kokoro-model", "kokoro-voices", "piper-model"):
        p.add_argument("--" + arg, type=Path, required=True)
    args = p.parse_args()
    configs = {
        "piper": {"piper_model_path": str(args.piper_model.resolve()), "piper_length_scale": 1.25},
        "kokoro": {"model_path": str(args.kokoro_model.resolve()), "voices_path": str(args.kokoro_voices.resolve()),
                   "voice": "bm_george:70,bm_lewis:30", "speed": 1.08, "lang": "en-gb"},
    }
    cli = args.cli.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="jarvis-voice-test-") as tmp:
        home = Path(tmp)
        env = {"HOME": tmp, "PATH": "", "TMPDIR": tmp}
        config = home / "Library/Application Support/Jarvis Line/config.json"
        config.parent.mkdir(parents=True)
        for engine, options in configs.items():
            config.write_text(json.dumps({"tts": engine, "volume": 0.35, "fallback_tts": None, **options}))
            config.chmod(0o600)
            output = home / (engine + ".wav")
            start = time.monotonic()
            subprocess.run([str(cli), "tts", "render", "--output", str(output), "--text",
                            "Both engines are ready for a local voice test."], env=env, check=True, timeout=90)
            elapsed = time.monotonic() - start
            with wave.open(os.fspath(output)) as w:
                assert w.getsampwidth() == 2 and w.getnchannels() == 1
                audio = array.array("h", w.readframes(w.getnframes()))
                duration = len(audio) / w.getframerate()
            rms = math.sqrt(sum(x * x for x in audio) / max(1, len(audio))) / 32768
            assert 0.5 < duration < 20 and 0.001 < rms < 0.8, (engine, duration, rms)
            with output.open("rb") as feed:
                subprocess.run([str(cli.with_name("jarvis-play")), "--validate"],
                               stdin=feed, env=env, check=True, timeout=10)
            print(f"{engine}_native_audio_ok: {duration:.2f}s audio, {elapsed:.2f}s elapsed, rms {rms:.4f}", flush=True)


if __name__ == "__main__":
    main()
