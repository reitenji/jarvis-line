"""Exercise the actual extracted archive, using only native child processes."""
import argparse
import array
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import wave


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--verify-models", action="store_true",
                        help="download both pinned voice models with license acceptance and verify PCM")
    args = parser.parse_args()
    windows = os.name == "nt"
    # Windows known folders come from the user token, not USERPROFILE overrides.
    if windows and not (os.environ.get("GITHUB_ACTIONS") == "true"
                        and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"):
        parser.error("Windows integration requires a disposable GitHub-hosted Windows runner.")
    with tempfile.TemporaryDirectory(prefix="jarvis-portable-") as temp:
        temp = Path(temp)
        extract, home = temp / "unpacked", temp / "user"
        # The archive is our own build product, never a downloaded user attachment.
        shutil.unpack_archive(args.archive, extract)
        cli, = extract.glob("*/bin/" + ("jarvis-line.exe" if windows else "jarvis-line"))
        assert not any(p.suffix.lower() in {".py", ".pyc", ".whl"} or p.name.lower().startswith(
            ("python.exe", "python3", "libpython")) for p in extract.rglob("*"))
        home.mkdir(mode=0o700)
        # Windows expands known-folder registry values using the signed-in profile.
        # Keep that disposable account's real profile, but never its executable PATH.
        profile_keys = {"USERPROFILE", "LOCALAPPDATA", "APPDATA", "HOMEDRIVE", "HOMEPATH",
                        "PROGRAMDATA", "ALLUSERSPROFILE"} if windows else set()
        env = {k: v for k, v in os.environ.items() if k.upper() in
               profile_keys | {"SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT"}}
        account = Path(env["USERPROFILE"]) if windows else home
        instruction = account / ".codex" / "AGENTS.md"
        original = instruction.read_bytes() if instruction.exists() else None
        env.update(HOME=str(account), CODEX_HOME=str(account / ".codex"), PATH="",
                   TEMP=str(temp), TMP=str(temp), TMPDIR=str(temp))
        def run(*args, payload=None):
            result = subprocess.run([str(cli), *args], env=env, cwd=home, capture_output=True,
                                    input=json.dumps(payload) if payload is not None else None,
                                    text=True, timeout=30)
            assert result.returncode == 0, (args, result.stderr, result.stdout)
            return result.stdout
        assert run("--version").startswith("jarvis-line ")
        assert "English" in run("instructions", "print", "--language", "English")
        if args.verify_models:
            for engine, install, rate in (("piper", "install", 22050), ("kokoro", "download", 24000)):
                # Installs only into the temporary home or disposable Windows account.
                subprocess.run([str(cli), engine, install, "--accept-license"], env=env,
                               cwd=home, check=True, timeout=700)
                run(engine, "verify")
                run("tts", "use", engine)
                run("config", "patch", payload={"fallback_tts": None})
                assert json.loads(run("config", "get", "tts")) == engine
                out = home / (engine + ".wav")
                run("tts", "render", "--output", str(out), "--text", "This voice is ready.")
                with wave.open(str(out)) as wav:
                    assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (1, 2, rate)
                    samples = array.array("h", wav.readframes(wav.getnframes()))
                    assert rate // 4 < len(samples) < rate * 15 and max(map(abs, samples)) > 300
                print(engine + "_native_render_ok", flush=True)
        sink = home / "spoken.txt"
        fixture = temp / ("sink.exe" if windows else "sink")
        subprocess.run(["rustc", str(Path(__file__).parent / "test-fixtures/voice-sink.rs"),
                        "-o", str(fixture)], check=True)
        command = [str(fixture), str(sink), "{text}"]
        run("config", "patch", payload={"tts":"command", "command":command, "fallback_tts":None,
            "final_chime_enabled":False, "speak_mode":"commentary_and_final", "warm_tts":False,
            "message_template":"{line}", "speech_enabled":True})
        assert json.loads(run("config", "get", "tts")) == "command"
        try:
            run("start")
            for n, phase in enumerate(("commentary", "final_answer"), 1):
                run("emit", "--stdin", payload={"version":1, "source":"smoke", "phase":phase,
                    "session_id":f"session-{n}", "line":f"Message {n}."})
            deadline = time.monotonic() + 20
            while (not sink.exists() or len(sink.read_text().splitlines()) < 2) and time.monotonic() < deadline:
                time.sleep(0.1)
            assert sink.exists(), "no delivery from packaged worker"
            assert sorted(s.strip() for s in sink.read_text().splitlines()) == ["Message 1.", "Message 2."]
        finally:
            run("stop")
        assert (instruction.read_bytes() if instruction.exists() else None) == original
        print("native_archive_two_session_delivery_ok")


if __name__ == "__main__":
    main()
