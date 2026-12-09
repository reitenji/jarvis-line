"""Exercise the real watcher and worker without reading the user's sessions or using audio."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def test_two_sessions_deliver_to_silent_backend_and_stop(tmp_path):
    hooks = tmp_path / ".codex" / "hooks"
    sessions = tmp_path / ".codex" / "sessions"
    hooks.mkdir(parents=True)
    sessions.mkdir()
    lines = tmp_path / "spoken.txt"
    recorder = "import sys;from pathlib import Path\nwith Path(sys.argv[1]).open('a') as f: print(sys.argv[2], file=f)"
    (hooks / "jarvis_line_config.json").write_text(json.dumps({
        "tts": "command", "fallback_tts": None, "warm_tts": False, "final_chime_enabled": False,
        "command": [sys.executable, "-c", recorder, str(lines), "{text}"],
        "speak_mode": "commentary_and_final", "cleanup_enabled": False, "audio_worker_idle_exit_seconds": 2,
    }))
    for name, phase, line in (("first", "commentary", "First project."), ("second", "final_answer", "Second project.")):
        payload = {"role": "assistant", "type": "message", "phase": phase,
                   "content": f"Internal context only.\nJarvis line: {line}"}
        (sessions / f"{name}.jsonl").write_text(json.dumps({"type": "response_item", "payload": payload}) + "\n")
    env = {**os.environ, "HOME": str(tmp_path), "USERPROFILE": str(tmp_path),
           "CODEX_HOME": str(hooks.parent), "PYTHONPATH": str(Path(__file__).resolve().parents[1] / "src")}
    env.pop("CODEX_THREAD_ID", None)
    watcher = subprocess.Popen([sys.executable, "-m", "jarvis_line.watcher", "--watch-sessions", "--read-existing"],
                               cwd=tmp_path, env=env)
    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and watcher.poll() is None:
            spoken = lines.read_text().splitlines() if lines.exists() else []
            if len(spoken) >= 2:
                break
            time.sleep(0.05)
        assert sorted(lines.read_text().splitlines()) == ["First project.", "Second project."]
        assert "Internal context only." not in (hooks / "jarvis_line_latest_messages.json").read_text()
        stop = subprocess.run([sys.executable, "-m", "jarvis_line.cli", "stop"], cwd=tmp_path, env=env,
                              capture_output=True, text=True, timeout=15)
        assert stop.returncode == 0, stop.stdout + stop.stderr
        assert watcher.wait(timeout=10) == 0
        assert sorted(lines.read_text().splitlines()) == ["First project.", "Second project."]
    finally:
        if watcher.poll() is None:
            watcher.kill()
            watcher.wait(timeout=5)
