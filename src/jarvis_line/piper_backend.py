"""Optional English Piper voice: verified local assets and a one-shot venv process."""
import json
import math
import os
import shutil
import subprocess
import sys
from pathlib import Path
from time import monotonic

from jarvis_line import kokoro_assets, runtime, storage
from jarvis_line.config_contract import TTS_HOME


SOURCE = "https://huggingface.co/vishalrao8/piper-jarvis-high"
REVISION = "cfef54cd400ee23f06a7992decc1c597d8d007ae"
MODEL = "en_GB-jarvis-high.onnx"
PACKAGE = "piper-tts==1.9.0"
SOUNDDEVICE = "sounddevice==0.5.6"
SAY = Path(__file__).with_name("piper_say.py")
DISCLOSURE = (
    f"{SOURCE}/tree/{REVISION} (English; upstream model license: MIT; "
    f"independent non-commercial fan tribute). About 64 MB of model files, "
    f"plus {PACKAGE} (GPL-3.0-or-later) and dependencies from PyPI."
)
ASSETS = tuple(
    kokoro_assets.AssetSpec(name, f"{SOURCE}/resolve/{REVISION}/{name}", size, digest)
    for name, size, digest in (
        (MODEL, 63_516_687, "6cc4ace257f80b04e222ee669f7cd8285e3edbee3c31d40ae7a75f2b8a2a970a"),
        (MODEL + ".json", 4_860, "8a9d54e6f67a4ee433bf35025d5ad50197ca459fcb4ec3a5b8f140492884dce0"),
    )
)


def bundled_macos() -> bool:
    return sys.platform == "darwin" and runtime.bundled()


def uses_managed(config: dict, *, new_selection=False) -> bool:
    # An existing Piper configuration without an ownership flag predates app storage.
    if config.get("tts") == "piper" or "piper_managed" in config:
        return config.get("piper_managed") is True
    return new_selection


def paths(managed: bool) -> tuple[Path, Path]:
    if managed:
        from jarvis_line import managed_voice

        root = managed_voice.voice_path("piper")
        return root / "models", root / "venv"
    return TTS_HOME / "piper-models", TTS_HOME / "piper-venv"


def interpreter(venv: Path) -> Path:
    return venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")


def verify(models: Path) -> tuple[bool, str]:
    for spec in ASSETS:
        ok, detail = kokoro_assets.verify_asset(models / spec.name, spec)
        if not ok:
            return False, f"{spec.name}: {detail}"
    return True, "verified"


def _stamp(models: Path, venv: Path) -> list:
    files = [models / spec.name for spec in ASSETS] + [interpreter(venv), venv / "pyvenv.cfg"]
    sites = [venv / "Lib/site-packages"] if os.name == "nt" else (venv / "lib").glob("python*/site-packages")
    site = next((d for d in sites if (d / "piper_tts").is_dir()), None)
    if site is None:
        raise ValueError("Piper dependencies missing")
    files.extend(site / module / "__init__.py" for module in ("piper_tts", "numpy", "onnxruntime"))
    if sys.platform == "darwin":
        files.append(site / "sounddevice.py")
    stats = [path.stat() for path in files]
    return [PACKAGE, SOUNDDEVICE, [[s.st_ino, s.st_size, s.st_ctime_ns] for s in stats]]


def ready(*, managed: bool) -> tuple[bool, str]:
    try:
        models, venv = paths(managed)
        receipt = venv / ".jarvis-piper-ready.json"
        if receipt.is_symlink() or not receipt.is_file() or receipt.stat().st_size > 4096:
            return False, "verified Piper installation missing or incomplete"
        stamp = json.loads(receipt.read_text(encoding="utf-8"))
        if stamp != _stamp(models, venv):
            return False, "Piper installation changed; verify and reinstall"
    except (OSError, ValueError):
        return False, "verified Piper installation missing or incomplete"
    players = {"darwin": ("afplay",), "win32": ("powershell", "pwsh"),
               "linux": ("paplay", "aplay", "ffplay")}
    if sys.platform != "darwin" and not any(shutil.which(name) for name in players.get(sys.platform, ())):
        return False, "local WAV player unavailable"
    return True, "ready"


def install(*, accept_license: bool, managed: bool) -> None:
    if accept_license is not True:
        raise ValueError("Piper installation requires explicit license acceptance")
    if managed:
        from jarvis_line import managed_voice

        managed_voice.prepare_voice("piper")
    models, venv = paths(managed)
    for spec in ASSETS:
        kokoro_assets.download_verified_asset(spec, models / spec.name)
    receipt = venv / ".jarvis-piper-ready.json"
    receipt.unlink(missing_ok=True)
    subprocess.run([*runtime.python_command(), "-m", "venv", str(venv)],
                   check=True, timeout=120, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Ignore custom indexes, mirrors and find-links from the user's pip config.
    env = {k: v for k, v in os.environ.items() if not k.startswith("PIP_")}
    env["PIP_CONFIG_FILE"] = os.devnull
    subprocess.run([str(interpreter(venv)), "-IB", "-m", "pip", "--isolated", "--require-virtualenv",
                    "--disable-pip-version-check", "install", "--index-url", "https://pypi.org/simple",
                    "--only-binary=:all:", "--no-cache-dir", "--no-input", PACKAGE,
                    *([SOUNDDEVICE] if sys.platform == "darwin" else [])],
                   check=True, env=env, timeout=900, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    imports = "import piper_tts, onnxruntime, numpy" + (", sounddevice" if sys.platform == "darwin" else "")
    subprocess.run([str(interpreter(venv)), "-IB", "-c", imports], check=True,
                   timeout=30, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    storage.atomic_json(receipt, _stamp(models, venv))


class PlaybackStarted(RuntimeError):
    """Output may have started; never replay this line on another backend."""


def synthesize(text: str, output: Path | None, volume: float, *, managed: bool, cancel=None) -> bool:
    """Return False only if a live output device failed before writing any audio."""
    models, venv = paths(managed)
    ok, detail = ready(managed=managed)
    if not ok:
        raise ValueError(detail)
    if not math.isfinite(volume) or not 0 <= volume <= 1:
        raise ValueError("Piper volume must be between zero and one")
    args = [str(interpreter(venv)), "-IB", "-X", "utf8", str(SAY), str(models / MODEL), str(volume)]
    if output is not None:
        args.append(str(output))
    deadline = monotonic() + 60
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as child:
        data = text[:1000].encode("utf-8")
        try:
            while True:
                try:
                    child.communicate(input=data, timeout=0.25)
                    break
                except subprocess.TimeoutExpired:
                    data = None
                    if monotonic() >= deadline or (cancel and cancel()):
                        raise PlaybackStarted("Piper cancelled or timed out; not replaying")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        if child.returncode == 0:
            return True
        if child.returncode == 2 and output is None:
            return False
        if child.returncode == 4 or output is not None:
            raise RuntimeError("Piper synthesis failed")
        raise PlaybackStarted("Piper playback interrupted; not replaying")
