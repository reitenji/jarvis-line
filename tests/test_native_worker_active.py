import json
import os
from pathlib import Path
import subprocess
import time
import wave

import pytest

from jarvis_line import audio_worker as worker
from test_native_worker import idle, wait_until


def job(text="sample", **changes):
    return {"phase": "final", "message_id": "test", "session_key": "session", "jarvis_line": text,
            "enqueued_ts_ms": int(time.time() * 1000), **changes}


def events(state):
    return list(map(json.loads, (state.parent / "jarvis_line_trace.jsonl").read_text().splitlines()))


@pytest.mark.parametrize(("tts", "opts", "voice", "rate"), [
    ("system", {}, "", ""), ("system", {"system_voice": "Bad News", "system_rate": 181.9}, "Bad News", "181"),
    ("macos", {}, "Daniel", "185"), ("macos", {"macos_voice": "Karen", "macos_rate": 160}, "Karen", "160"),
])
def test_system_profiles_use_only_native_literal_stdin(idle, tts, opts, voice, rate):
    launch, state, _, _, bin_dir = idle
    (bin_dir / "python3").unlink()
    line = "-- literal 'sample'\nwith {output}"
    proc = launch({"tts": tts, **opts, "audio_worker_idle_exit_seconds": 0.1}, [job(line)], speaker_stub=True)
    assert proc.wait(timeout=3) == 0
    home = state.parents[2]
    assert (home / "voice.args").read_text().splitlines() == ["native-speech-test", "--stdin", voice, rate]
    assert (home / "voice.stdin").read_bytes() == line.encode()
    assert [e["event"] for e in events(state)].count("completed") == 1


@pytest.mark.parametrize("keep", [False, True])
def test_file_command_keeps_argv_env_cwd_and_generated_file_policy(idle, keep):
    launch, state, _, _, _ = idle
    cwd = state.parent
    text = 'spaced "sample" {output} {text_json}\n$(not-a-command)'
    proc = launch({"command_mode": "file", "command_env": {"LABEL": "one two"}, "command_cwd": str(cwd),
                   "command": ["/bin/sh", "-c", 'printf "%s" "$1" > "$3"; printf "%s" "$2" > args; printf "%s" "$LABEL" > env', "_",
                               "{text}", "{text_json}", "{output}"],
                   "player": ["/bin/cp", "{output}", "played"], "temp_dir": str(cwd / "waves"),
                   "delete_after_play": not keep, "audio_worker_idle_exit_seconds": 0.05}, [job(text)])
    assert proc.wait(timeout=3) == 0
    assert (cwd / "played").read_text() == text
    assert json.loads((cwd / "args").read_text()) == text
    assert (cwd / "env").read_text() == "one two"
    assert len(list((cwd / "waves").iterdir())) == int(keep)
    assert all(text not in json.dumps(row) for row in events(state))


@pytest.mark.parametrize("change", ["mute", "cancel", "expire"])
def test_no_play_after_preference_or_cancellation_during_generation(idle, change):
    launch, state, queue, lock, _ = idle
    hooks = state.parent
    values = {"attention_type": "input_required", "correlation_token": "token", "phase": "attention"}
    if change == "expire":
        values["expires_ts_ms"] = int(time.time() * 1000) + 450
    proc = launch({"command_mode": "file", "attention_enabled": True, "command_retries": 1,
                   "command": ["/bin/sh", "-c", 'touch "$1"; /bin/sleep 1', "_", str(hooks / "generating")],
                   "player": ["/usr/bin/touch", str(hooks / "played")], "audio_worker_idle_exit_seconds": 0.05},
                  [job(**values)])
    wait_until(lambda: (hooks / "generating").is_file())
    if change == "mute":
        config = hooks / "jarvis_line_config.json"
        worker.save_json_unlocked(config, {**json.loads(config.read_text()), "speech_enabled": False})
    elif change == "cancel":
        with worker.file_lock(lock):
            q = json.loads(queue.read_text())
            key = worker.attention_cancellation_key("session", "input_required", "token")
            q["attention_cancellations"] = {key: int(time.time() * 1000)}
            worker.save_json_unlocked(queue, q)
    assert proc.wait(timeout=3) == 0
    assert not (hooks / "played").exists()
    assert {"mute": "skipped", "cancel": "cancelled", "expire": "expired"}[change] in [e["event"] for e in events(state)]


def test_timeout_kills_descendants_and_never_replays_play_command(idle):
    launch, state, _, _, _ = idle
    hooks = state.parent
    proc = launch({"command_retries": 5, "command_timeout_seconds": 0.12, "fallback_tts": "invalid",
                   "command": ["/bin/sh", "-c", 'echo once >> "$1"; (/bin/sleep 0.5; touch "$2") & wait', "_",
                               str(hooks / "attempts"), str(hooks / "late")], "audio_worker_idle_exit_seconds": 0.05},
                  [job()])
    assert proc.wait(timeout=3) == 0
    time.sleep(0.55)
    assert not (hooks / "late").exists()
    assert (hooks / "attempts").read_text().splitlines() == ["once"]
    assert [e["reason"] for e in events(state) if e["event"] == "failed"] == ["command_timeout"]


def test_final_chime_uses_recording_live_helper_before_speech(idle):
    launch, state, _, _, bin_dir = idle
    home = state.parents[2]
    helper = bin_dir / "jarvis-play"
    helper.write_text('#!/bin/sh\n[ "$#" = 0 ] || exit 3\n/bin/cat > "$HOME/chime.wav"\n')
    helper.chmod(0o700)
    proc = launch({"tts": "command", "command": ["/bin/test", "-s", str(home / "chime.wav")],
                   "final_chime_enabled": True, "final_chime_volume": 0.25,
                   "audio_worker_idle_exit_seconds": 0.05}, [job()])
    assert proc.wait(timeout=3) == 0
    assert [e["event"] for e in events(state)].count("completed") == 1
    with wave.open(str(home / "chime.wav"), "rb") as sound:
        assert (sound.getnchannels(), sound.getsampwidth(), sound.getframerate(), sound.getnframes()) == (1, 2, 24_000, 8640)


@pytest.mark.parametrize("backend", ["piper", "kokoro"])
def test_local_model_streams_wav_without_python_or_tempfile(idle, backend):
    runtime = os.environ.get("VOICE_TEST_RUNTIME")
    model = os.environ.get("VOICE_TEST_PIPER_MODEL" if backend == "piper" else "VOICE_TEST_KOKORO_DIR")
    if not runtime or not model:
        pytest.skip("requires explicitly supplied native voice assets")
    launch, state, _, _, bin_dir = idle
    (bin_dir / "python3").unlink()
    for lib in ("libonnxruntime.dylib", "libespeak-ng.dylib"):
        (bin_dir.parent / "lib" / lib).symlink_to(Path(runtime) / "lib" / lib)
    (bin_dir.parent / "share").symlink_to(Path(runtime) / "share", target_is_directory=True)
    helper = bin_dir / "jarvis-play"
    helper.write_text('#!/bin/sh\n[ "$#" = 0 ] || exit 3\n/bin/cat > "$HOME/captured.wav"\n')
    helper.chmod(0o700)
    home = state.parents[2]
    opts = ({"piper_model_path": model} if backend == "piper" else
            {"model_path": str(Path(model) / "kokoro-v1.0.onnx"),
             "voices_path": str(Path(model) / "voices-v1.0.bin"), "playback_mode": "stream"})
    proc = launch({"tts": backend, **opts, "volume": 0.3, "fallback_playback_mode": "off",
                   "temp_dir": str(home / "waves"), "audio_worker_idle_exit_seconds": 0.1},
                  [job("The native voice check is complete.")])
    assert proc.wait(timeout=60) == 0, proc.stderr.read()
    assert [e["event"] for e in events(state)].count("completed") == 1
    with wave.open(str(home / "captured.wav"), "rb") as sound:
        assert (sound.getsampwidth(), sound.getnchannels()) == (2, 1)
        assert sound.getnframes() > sound.getframerate() // 4
        assert any(sound.readframes(sound.getnframes()))
    assert not (home / "waves").exists()


def test_rss_limit_changed_during_play_is_checked_at_completion(idle):
    launch, state, _, _, _ = idle
    hooks = state.parent
    config = hooks / "jarvis_line_config.json"
    proc = launch({"command": ["/bin/sh", "-c", 'touch "$1"; /bin/sleep 0.3', "_", str(hooks / "started")],
                   "audio_worker_idle_exit_seconds": 0}, [job()])
    wait_until(lambda: (hooks / "started").exists())
    worker.save_json_unlocked(config, {**json.loads(config.read_text()), "audio_worker_max_rss_mb": 0.001})
    assert proc.wait(timeout=2) == 0
    assert [e["event"] for e in events(state)][-2:] == ["completed", "worker_rss_exit"]


def test_cli_preview_uses_audio_lock_and_preferences_without_queue_or_chime(idle):
    _, state, queue, _, bin_dir = idle
    hooks = state.parent
    config = hooks / "jarvis_line_config.json"
    worker.save_json_unlocked(config, {"tts": "command", "command": ["/usr/bin/touch", str(hooks / "played")],
                                       "final_chime_enabled": True, "speak_mode": "both"})
    cmd = [str(bin_dir / "jarvis-line"), "tts", "test", "--text", "sample"]
    env = {**os.environ, "HOME": str(state.parents[2])}
    with worker.file_lock(hooks / ".jarvis_line_audio.lock"):
        with subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
            time.sleep(0.1)
            assert proc.poll() is None
            worker.save_json_unlocked(config, {**json.loads(config.read_text()), "speech_enabled": False})
            assert proc.wait(timeout=3) != 0
    assert not (hooks / "played").exists()
    cfg = json.loads(config.read_text())
    worker.save_json_unlocked(config, {**cfg, "speech_enabled": True})
    assert subprocess.run(cmd, env=env, capture_output=True, timeout=3).returncode == 0
    assert (hooks / "played").is_file()
    assert not queue.exists() and not (hooks / "jarvis_line_trace.jsonl").exists()
