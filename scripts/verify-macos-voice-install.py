"""Opt-in network test: install both licensed voices with a signed macOS bundle.

python3 -IB scripts/verify-macos-voice-install.py "path/to/Jarvis Line.app" --accept-licenses
Downloads 417 MB; uses temporary homes, no hooks, service startup or audio playback.
"""
import argparse
import array
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import wave
import zipfile


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def exercise(cli, home, engine, specs, verify_asset):
    env = {"HOME": str(home), "TMPDIR": str(home), "PATH": "", "CODEX_HOME": str(home / ".codex")}
    def run(*args, data=None, failure=False):
        r = subprocess.run([cli, *args], cwd=home, env=env, text=True, capture_output=True,
                           input=json.dumps(data) if data is not None else "", timeout=700)
        require(r.returncode > 0 if failure else r.returncode == 0,
                f"{args}: exit {r.returncode}: {r.stderr} {r.stdout}")
        return r

    def status():
        return json.loads(run("setup", "inspect", "--json").stdout)

    def render(label, rate):
        path = home / (label + ".wav")
        run("tts", "render", "--output", path, "--text", "This voice is ready for a local test.")
        with wave.open(os.fspath(path)) as wav:
            require((wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (1, 2, rate),
                    f"{label}: unexpected WAV format")
            samples = array.array("h", wav.readframes(wav.getnframes()))
        duration = len(samples) / rate
        rms = math.sqrt(sum(x*x for x in samples) / max(1, len(samples))) / 32768
        require(0.4 < duration < 20 and 0.001 < rms < 0.8, f"{label}: invalid audio")
        return dict(hz=rate, frames=len(samples), rms=round(rms, 5))

    before = status()
    require(before["needs_setup"] and not before["environment"][engine + "_ready"], "not a clean home")
    plan = dict(version=1, language="English", tts=engine, speak_mode="final_only",
                agent_target="agents", instruction_scope="global", start_runtime=False,
                test_voice=False, **{"install_" + engine: True, "accept_" + engine + "_license": True})
    start = time.monotonic()
    applied = json.loads(run("setup", "apply", "--stdin", "--json", data=plan).stdout)
    require(applied["ok"], f"{engine}: guided installation failed")
    elapsed = round(time.monotonic() - start, 2)
    root = home / "Library/Application Support/Jarvis Line/Voices" / engine.title() / "models"
    model, sidecar = [root / spec.name for spec in specs]
    for spec in specs:
        ok, reason = verify_asset(root / spec.name, spec)
        require(ok, f"{spec.name}: {reason}")
    run(engine, "verify")
    run("tts", "use", engine)
    require(status()["current"]["tts"] == engine, "unexpected selected backend")
    rate = 24000 if engine == "kokoro" else json.loads(sidecar.read_bytes())["audio"]["sample_rate"]
    report = dict(engine=engine, bytes=sum(s.size for s in specs), install_seconds=elapsed,
                  managed=render("managed", rate))

    # Missing assets must not let a different engine make the requested render succeed.
    run("config", "patch", data={"fallback_tts": "system"})
    hidden = sidecar.with_suffix(".held")
    sidecar.rename(hidden)
    output = home / "missing.wav"
    r = run("tts", "render", "--output", output, "--text", "Negative control.", failure=True)
    require(not output.exists() and "No such file" in r.stderr, "missing-model control failed")
    hidden.rename(sidecar)
    report["missing_model"] = dict(exit=r.returncode, wav_created=False, configured_fallback="system")

    # Construct a compatible but noncanonical pair without touching any user's files.
    external = home / ".jarvis-line/tts" / (engine + "-models")
    external.mkdir(parents=True)
    alt = external / sidecar.name
    shutil.copyfile(model, external / model.name)
    if engine == "kokoro":
        with zipfile.ZipFile(sidecar) as src, zipfile.ZipFile(alt, "w") as dst:
            for name in ("bm_george.npy", "bm_lewis.npy"):
                dst.writestr(name, src.read(name))
    else:
        alt.write_bytes(sidecar.read_bytes() + b"\n")
    require(alt.stat().st_size != sidecar.stat().st_size, "fixture matches official size")

    # Even this renderable sidecar is forbidden at the managed location.
    sidecar.rename(hidden)
    shutil.copyfile(alt, sidecar)
    require("mismatch" in run(engine, "status", failure=True).stderr, "managed status bypassed pin")
    require("mismatch" in run("tts", "use", engine, failure=True).stderr, "managed select bypassed pin")
    shutil.copyfile(hidden, sidecar)
    with sidecar.open("r+b") as f:
        byte = f.read(1)[0]
        f.seek(0)
        f.write(bytes([byte ^ 1]))
    require("SHA-256 mismatch" in run("tts", "use", engine, failure=True).stderr,
            "same-size tampered managed asset was accepted")
    report["managed_sha256_tamper_rejected"] = True
    hidden.replace(sidecar)
    if engine == "kokoro":
        run("kokoro", "configure", "--model-path", external / model.name, "--voices-path", alt)
    else:
        run("config", "patch", data={"piper_model_path": str(external / model.name)})
    run("tts", "use", engine)
    run(engine, "status")
    require(status()["environment"][engine + "_ready"], "configured external pair not ready")
    require("mismatch" in run(engine, "verify", failure=True).stderr, "external pair called official")
    report["external"] = dict(sidecar_bytes=alt.stat().st_size, **render("external", rate))
    external.rename(home / "unavailable")
    run(engine, "status", failure=True)
    run("tts", "use", engine, failure=True)
    require(not status()["environment"][engine + "_ready"], "fell back to managed pair")
    report["missing_external_rejected_with_managed_installed"] = True
    require(not any(home.rglob("pyvenv.cfg")), "unexpected interpreter environment")
    print(json.dumps(report, sort_keys=True), flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("app", type=Path)
    p.add_argument("--accept-licenses", action="store_true",
                   help="accept the Kokoro and Piper model terms for this temporary test")
    args = p.parse_args()
    if not args.accept_licenses or sys.platform != "darwin":
        p.error("requires macOS and explicit --accept-licenses")
    app = args.app.resolve(strict=True)
    runtime = app / "Contents/Resources/runtime"
    cli = runtime / "bin/jarvis-line"
    require((runtime / ".jarvis-line-bundled").is_file() and os.access(cli, os.X_OK), "not a bundled CLI")
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", app], check=True)
    # Use the independent reference manifests, not the native verifier's answer.
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
    from jarvis_line import kokoro_assets, piper_backend
    for engine, specs in (("piper", piper_backend.ASSETS), ("kokoro", kokoro_assets.OFFICIAL_ASSETS.values())):
        with tempfile.TemporaryDirectory(prefix=f"voice-install-{engine}-") as tmp:
            exercise(cli, Path(tmp).resolve(), engine, list(specs), kokoro_assets.verify_asset)


if __name__ == "__main__":
    main()
