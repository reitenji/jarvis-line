"""Run the packaged watcher against two disposable chats with a silent TTS sink."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def verify(cli: Path, home: Path):
    env = {"HOME": str(home), "PATH": os.defpath, "TMPDIR": str(home)}
    def run(*args):
        return subprocess.run([str(cli), *args], env=env, capture_output=True,
                              timeout=20, check=True)
    def until(predicate, failure):
        deadline = time.monotonic() + 20
        while not predicate():
            if time.monotonic() >= deadline:
                raise AssertionError(failure)
            time.sleep(0.1)
    sessions = home / ".codex/sessions"
    sessions.mkdir(parents=True)
    files = [sessions / f"rollout-00000000-0000-4000-8000-{i:012}.jsonl" for i in (1, 2)]
    for file in files:
        file.touch()
    support = home / "Library/Application Support/Jarvis Line"
    support.mkdir(parents=True)
    sink = home / "spoken.txt"
    script = 'printf "%s\\n" "$2" >> "$1"'
    (support / "config.json").write_text(json.dumps({
        "tts": "command", "command": ["/bin/sh", "-c", script, "sink", str(sink), "{text}"],
        "fallback_tts": None, "warm_tts": False, "final_chime_enabled": False,
        "speak_mode": "commentary_and_final", "audio_worker_idle_exit_seconds": 2,
    }))
    hooks = home / ".codex/hooks"
    def state():
        path = hooks / ".jarvis_line_state.json"
        return json.loads(path.read_text()) if path.is_file() else {}
    try:
        run("start")
        log = hooks / "jarvis_line_watcher.log"
        until(lambda: log.exists() and log.read_text().count("watch-add ") >= 2,
              "watcher did not attach to both chats")
        for file, phase, text in zip(files, ["commentary", "final_answer"], ["First status.", "Second status."]):
            record = {"type": "response_item", "payload": {"type": "message", "role": "assistant",
                      "phase": phase, "content": [{"type": "output_text", "text": "Jarvis line: " + text}]}}
            with file.open("a") as out:
                out.write(json.dumps(record) + "\n")
        until(lambda: sink.exists() and len(sink.read_text().splitlines()) >= 2,
              "expected two deliveries to the silent sink")
        until(lambda: "__audio_worker__" not in state(), "audio worker did not exit after draining")
        assert sorted(sink.read_text().splitlines()) == ["First status.", "Second status."]
    finally:
        run("stop")
        until(lambda: not {"__watcher__", "__audio_worker__"}.intersection(state()),
              "temporary runtime did not stop")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="jarvis-native-sessions-") as home:
        verify(Path(sys.argv[1]).resolve(), Path(home))
    print("macos_two_session_delivery_ok")
