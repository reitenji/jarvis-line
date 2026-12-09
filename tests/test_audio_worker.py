import threading
import time
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import Mock

import pytest

from jarvis_line import audio_worker
from jarvis_line.queue_policy import attention_cancellation_key


pytestmark = pytest.mark.usefixtures("isolated_jarvis_runtime")


@pytest.mark.parametrize(("platform", "engine", "options"), [
    ("macos", "say", ["-v", "Daniel", "-r", "185"]),
    ("Darwin", "say", ["-v", "Sample", "-r", "2"]),
    ("Linux", "spd-say", ["-o", "Sample", "-r", "2"]),
    ("Linux", "espeak-ng", ["-v", "Sample", "-s", "2"]),
    ("Linux", "espeak", ["-v", "Sample", "-s", "2"]),
    ("Windows", "powershell", None),
])
def test_native_text_is_data(monkeypatch, platform, engine, options):
    run = Mock()
    monkeypatch.setattr(audio_worker.subprocess, "run", run)
    monkeypatch.setattr(audio_worker.platform, "system", lambda: platform)
    monkeypatch.setattr(audio_worker.shutil, "which", lambda name: engine if name == engine else None)
    line = "The sample is ready."
    speak = audio_worker.speak_macos if platform == "macos" else audio_worker.speak_system
    speak(line, {"system_voice": "Sample", "system_rate": 2})
    run.assert_called_once()
    argv, = run.call_args.args
    kwargs = run.call_args.kwargs
    if engine == "spd-say":
        assert argv == [engine, *options, "--", line]
    else:
        assert line not in " ".join(argv)
        assert kwargs["input"] == line and kwargs["text"] is True
        if options is not None:
            assert argv == [engine, *options, *(["--stdin"] if engine.startswith("espeak") else [])]
    assert kwargs["check"] is True and kwargs["timeout"] == 60


@pytest.mark.parametrize(("phase", "setting", "reason"), [
    ("final", {"speech_enabled": False}, "speech_disabled"),
    ("final", {"speak_mode": "off"}, "speak_mode"),
    ("", {"speak_mode": "off"}, "speak_mode"),
    ("commentary", {"speak_mode": "final_only"}, "speak_mode"),
    ("attention", {"attention_enabled": False}, "attention_disabled"),
    ("final", {"quiet_days": list(range(7))}, "quiet_day"),
])
def test_worker_skips_when_preferences_change_before_locked_playback(monkeypatch, phase, setting, reason):
    config = {"tts": "system", "fallback_tts": "command", "speak_mode": "both", "attention_enabled": True}
    jobs = iter([{"jarvis_line": "Sample ready.", "phase": phase}, None])
    events = []
    chime = Mock()
    backend = Mock(return_value=True)

    @contextmanager
    def audio_lock(_path):
        config.update(setting)
        yield

    monkeypatch.setattr(audio_worker, "file_lock", audio_lock)
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: dict(config))
    monkeypatch.setattr(audio_worker, "play_final_chime", chime)
    monkeypatch.setattr(audio_worker, "speak_with_backend", backend)
    monkeypatch.setattr(audio_worker.time, "time", lambda: 100.0)
    monkeypatch.setattr(audio_worker, "dequeue_audio_job", lambda _instance: next(jobs))
    monkeypatch.setattr(audio_worker, "attention_job_is_cancelled", lambda _job: False)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (True, 700.0, 512.0))
    monkeypatch.setattr(audio_worker, "prepare_worker_exit_if_queue_empty", lambda _instance: True)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "enter_instance", lambda *_args: "test")
    monkeypatch.setattr(audio_worker, "refresh_instance", lambda *_args: True)
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(audio_worker.diagnostics, "record_event", lambda event, **kw: events.append((event, kw.get("reason"))))

    assert audio_worker.run_worker() == 0
    chime.assert_not_called()
    backend.assert_not_called()
    assert events == [("worker_started", None), ("skipped", reason), ("worker_rss_exit", None)]


@pytest.mark.parametrize("mute_during", ["chime", "primary"])
def test_mute_blocks_next_backend_after_chime_or_primary_failure(monkeypatch, tmp_path, mute_during):
    config = {"tts": "system", "fallback_tts": "macos"}
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: dict(config))
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    def chime(_cfg):
        if mute_during == "chime":
            config["speech_enabled"] = False

    def primary(*_args):
        config["speech_enabled"] = False
        raise RuntimeError("sample unavailable")

    system = Mock(side_effect=primary)
    fallback = Mock()
    monkeypatch.setattr(audio_worker, "play_final_chime", chime)
    monkeypatch.setattr(audio_worker, "speak_system", system)
    monkeypatch.setattr(audio_worker, "speak_macos", fallback)

    with pytest.raises(audio_worker.PlaybackSkipped, match="^speech_disabled$"):
        audio_worker.speak_line("Sample ready.", phase="final")
    assert system.call_count == (mute_during == "primary")
    fallback.assert_not_called()


@pytest.mark.parametrize("stage", ["command_retry", "command_player", "kokoro_file", "kokoro_stream_fallback"])
def test_mute_blocks_later_engine_steps(monkeypatch, tmp_path, stage):
    cfg = {"tts": "command" if stage.startswith("command") else "kokoro",
           "temp_dir": str(tmp_path), "final_chime_enabled": False, "voice": "sample",
           "playback_mode": "stream" if stage == "kokoro_stream_fallback" else "tempfile",
           "command": ["sample-generator"], "player": ["sample-player"], "command_retries": 1,
           "command_mode": "file" if stage == "command_player" else "play"}
    steps = []

    def mute(name):
        steps.append(name)
        cfg["speech_enabled"] = False
        if stage in ("command_retry", "kokoro_stream_fallback"):
            raise RuntimeError("sample unavailable")

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: dict(cfg))
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(audio_worker.time, "sleep", lambda _: None)
    monkeypatch.setattr(audio_worker.subprocess, "run", lambda argv, **_: mute(argv[0]))
    monkeypatch.setattr(audio_worker, "ensure_speaker", lambda: {"engine": object(), "config": cfg, "voice_cache": {"sample": object()}})
    monkeypatch.setattr(audio_worker.ks, "synthesize_to_file", lambda *args: mute("file"))
    monkeypatch.setattr(audio_worker.ks, "play_stream", lambda *args: mute("stream"))
    monkeypatch.setattr(audio_worker.ks, "spawn_player", lambda *_: steps.append("player"))

    with pytest.raises(audio_worker.PlaybackSkipped, match="^speech_disabled$"):
        audio_worker.speak_line("Sample ready.", phase="final")
    assert steps == [{"command_retry": "sample-generator", "command_player": "sample-generator",
                      "kokoro_file": "file", "kokoro_stream_fallback": "stream"}[stage]]


def test_format_command_parts_replaces_placeholders():
    output_path = Path("out.wav")
    parts = audio_worker.format_command_parts(
        ["tts", "--text", "{text_json}", "--out", "{output}"],
        "hello",
        output_path,
    )

    assert parts == ["tts", "--text", '"hello"', "--out", str(output_path)]


def test_save_json_unlocked_uses_recognizable_temporary_name(tmp_path, monkeypatch):
    path = tmp_path / "jarvis_line_audio_queue.json"
    real_named_temporary_file = audio_worker.tempfile.NamedTemporaryFile
    calls = []

    def record_temporary_file(*args, **kwargs):
        calls.append(kwargs)
        return real_named_temporary_file(*args, **kwargs)

    monkeypatch.setattr(
        audio_worker.tempfile,
        "NamedTemporaryFile",
        record_temporary_file,
    )

    audio_worker.save_json_unlocked(path, {"jobs": []})

    assert calls == [
        {
            "encoding": "utf-8",
            "dir": path.parent,
            "prefix": ".jarvis_line_audio_queue.json.",
            "suffix": ".tmp",
            "delete": False,
        }
    ]


def test_try_file_lock_acquires_and_releases_fallback_lock(tmp_path, monkeypatch):
    lock_path = tmp_path / "runtime.lock"
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", None)

    with audio_worker.try_file_lock(lock_path) as acquired:
        assert acquired is True
        assert lock_path.with_name("runtime.lock.d").is_dir()

    assert not lock_path.with_name("runtime.lock.d").exists()


def test_try_file_lock_returns_immediately_when_fallback_lock_is_owned(tmp_path, monkeypatch):
    lock_path = tmp_path / "runtime.lock"
    lock_path.with_name("runtime.lock.d").mkdir()
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", None)

    with audio_worker.try_file_lock(lock_path) as acquired:
        assert acquired is False

    assert lock_path.with_name("runtime.lock.d").is_dir()


def test_try_file_lock_uses_windows_kernel_lock_without_directory(
    tmp_path, monkeypatch
):
    class FakeMSVCRT:
        LK_NBLCK = 1
        LK_UNLCK = 2

        def __init__(self):
            self.calls = []

        def locking(self, descriptor, mode, size):
            self.calls.append((descriptor, mode, size))

    lock_path = tmp_path / "runtime.lock"
    windows_lock = FakeMSVCRT()
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", windows_lock)

    with audio_worker.try_file_lock(lock_path) as acquired:
        assert acquired is True

    assert [call[1:] for call in windows_lock.calls] == [(1, 1), (2, 1)]
    assert lock_path.is_file()
    assert not lock_path.with_name("runtime.lock.d").exists()


def test_try_file_lock_reports_busy_windows_kernel_lock(tmp_path, monkeypatch):
    class BusyMSVCRT:
        LK_NBLCK = 1
        LK_UNLCK = 2

        @staticmethod
        def locking(_descriptor, mode, _size):
            if mode == BusyMSVCRT.LK_NBLCK:
                raise OSError("busy")

    lock_path = tmp_path / "runtime.lock"
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", BusyMSVCRT())

    with audio_worker.try_file_lock(lock_path) as acquired:
        assert acquired is False

    assert not lock_path.with_name("runtime.lock.d").exists()


def test_windows_file_lock_serializes_threads_before_kernel_polling(
    tmp_path, monkeypatch
):
    class ContendedMSVCRT:
        LK_NBLCK = 1
        LK_UNLCK = 2

        def __init__(self):
            self.guard = threading.Lock()
            self.held = False
            self.active_calls = 0
            self.max_active_calls = 0

        def locking(self, _descriptor, mode, _size):
            if mode == self.LK_UNLCK:
                with self.guard:
                    self.held = False
                return

            with self.guard:
                self.active_calls += 1
                self.max_active_calls = max(
                    self.max_active_calls,
                    self.active_calls,
                )
            time.sleep(0.01)
            with self.guard:
                busy = self.held
                if not busy:
                    self.held = True
                self.active_calls -= 1
            if busy:
                raise OSError("busy")

    lock_path = tmp_path / "runtime.lock"
    windows_lock = ContendedMSVCRT()
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", windows_lock)
    start = threading.Barrier(5)
    threads = []

    def worker():
        start.wait()
        with audio_worker.file_lock(lock_path):
            time.sleep(0.005)

    for _ in range(4):
        thread = threading.Thread(target=worker)
        threads.append(thread)
        thread.start()
    start.wait()
    for thread in threads:
        thread.join(timeout=5)

    assert all(not thread.is_alive() for thread in threads)
    assert windows_lock.max_active_calls == 1


def test_try_file_lock_reports_same_process_contention_before_kernel(
    tmp_path, monkeypatch
):
    lock_path = tmp_path / "runtime.lock"
    kernel_attempts = []
    monkeypatch.setattr(audio_worker, "fcntl", None)
    monkeypatch.setattr(audio_worker, "msvcrt", object())
    monkeypatch.setattr(
        audio_worker,
        "_try_windows_file_lock",
        lambda _file: kernel_attempts.append(True) or True,
    )
    monkeypatch.setattr(audio_worker, "_release_windows_file_lock", lambda _file: None)

    with audio_worker.file_lock(lock_path):
        kernel_attempts.clear()
        with audio_worker.try_file_lock(lock_path) as acquired:
            assert acquired is False

    assert kernel_attempts == []


def test_dequeue_drops_stale_jobs(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", tmp_path / "queue.json")
    monkeypatch.setattr(audio_worker, "LOCK_PATH", tmp_path / "lock")
    now_ms = int(audio_worker.time.time() * 1000)
    audio_worker.save_json_unlocked(
        tmp_path / "queue.json",
        {
            "jobs": [
                {"jarvis_line": "old", "enqueued_ts_ms": now_ms - 999_999},
                {"jarvis_line": "new", "enqueued_ts_ms": now_ms},
            ]
        },
    )

    assert audio_worker.dequeue_audio_job()["jarvis_line"] == "new"
    assert audio_worker.dequeue_audio_job() is None


def test_dequeue_drops_expired_attention_before_playback(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", tmp_path / "queue.json")
    monkeypatch.setattr(audio_worker, "LOCK_PATH", tmp_path / "lock")
    now_ms = int(audio_worker.time.time() * 1000)
    audio_worker.save_json_unlocked(
        tmp_path / "queue.json",
        {
            "jobs": [
                {
                    "message_id": "expired",
                    "session_key": "a",
                    "phase": "attention",
                    "attention_type": "input_required",
                    "jarvis_line": "old input",
                    "enqueued_ts_ms": now_ms - 100,
                    "expires_ts_ms": now_ms,
                },
                {
                    "message_id": "final",
                    "session_key": "b",
                    "phase": "final",
                    "jarvis_line": "current final",
                    "enqueued_ts_ms": now_ms,
                },
            ]
        },
    )

    assert audio_worker.dequeue_audio_job()["message_id"] == "final"
    assert audio_worker.dequeue_audio_job() is None


def test_dequeue_prefers_final_from_another_session(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", tmp_path / "queue.json")
    monkeypatch.setattr(audio_worker, "LOCK_PATH", tmp_path / "lock")
    now_ms = int(audio_worker.time.time() * 1000)
    audio_worker.save_json_unlocked(
        tmp_path / "queue.json",
        {
            "last_session_key": "a",
            "jobs": [
                {"message_id": "c1", "session_key": "a", "phase": "commentary", "jarvis_line": "commentary", "enqueued_ts_ms": now_ms},
                {"message_id": "f1", "session_key": "a", "phase": "final", "jarvis_line": "final a", "enqueued_ts_ms": now_ms + 1},
                {"message_id": "f2", "session_key": "b", "phase": "final", "jarvis_line": "final b", "enqueued_ts_ms": now_ms + 2},
            ],
        },
    )

    assert audio_worker.dequeue_audio_job()["message_id"] == "f2"
    queue = audio_worker.load_json(tmp_path / "queue.json", {})
    assert queue["last_session_key"] == "b"


def test_worker_skips_attention_cancelled_after_dequeue(monkeypatch):
    jobs = [
        {
            "message_id": "attention-1",
            "jarvis_line": "Your input is needed.",
            "phase": "attention",
            "attention_type": "input_required",
            "correlation_token": "token-1",
            "session_key": "codex:s1",
        },
        None,
    ]
    spoken = []
    events = []

    monkeypatch.setattr(
        audio_worker,
        "dequeue_audio_job",
        lambda _instance: jobs.pop(0) if jobs else None,
    )
    monkeypatch.setattr(audio_worker, "attention_job_is_cancelled", lambda _job: True)
    monkeypatch.setattr(
        audio_worker,
        "speak_line",
        lambda line, *_args, **_kwargs: spoken.append(line),
    )
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (True, 700.0, 512.0))
    monkeypatch.setattr(audio_worker, "worker_idle_exit_seconds", lambda: 0.01)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "prepare_worker_exit_if_queue_empty", lambda _instance: True)
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(
        audio_worker.diagnostics,
        "record_event",
        lambda event, **metadata: events.append((event, metadata)),
    )

    assert audio_worker.run_worker() == 0
    assert spoken == []
    assert "cancelled" in [event for event, _metadata in events]


def test_attention_job_is_cancelled_reads_private_tombstone(tmp_path, monkeypatch):
    queue_path = tmp_path / "queue.json"
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", queue_path)
    monkeypatch.setattr(audio_worker, "LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(audio_worker.time, "time", lambda: 100.0)
    key = attention_cancellation_key("codex:s1", "input_required", "token-1")
    audio_worker.save_json_unlocked(
        queue_path,
        {"jobs": [], "attention_cancellations": {key: 100_000}},
    )

    assert audio_worker.attention_job_is_cancelled(
        {
            "phase": "attention",
            "session_key": "codex:s1",
            "attention_type": "input_required",
            "correlation_token": "token-1",
        }
    ) is True


def test_speak_line_rechecks_cancellation_after_kokoro_setup(tmp_path, monkeypatch):
    config = {
        "tts": "kokoro",
        "voice": "test-voice",
        "playback_mode": "stream",
        "volume": 0.7,
        "lang": "en-gb",
        "speed": 1.0,
    }
    checks = []
    prepared = []
    played = []

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)
    monkeypatch.setattr(
        audio_worker,
        "ensure_speaker",
        lambda: prepared.append(True)
        or {
            "config": config,
            "engine": object(),
            "voice_cache": {"test-voice": object()},
        },
    )
    monkeypatch.setattr(
        audio_worker.ks,
        "play_stream",
        lambda *_args, **_kwargs: played.append(True),
    )
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    def cancelled():
        checks.append(True)
        return len(checks) >= 2

    assert audio_worker.speak_line("Your input is needed.", cancelled) is False
    assert prepared == [True]
    assert played == []
    assert len(checks) == 2


def test_speak_line_plays_chime_before_final_speech(tmp_path, monkeypatch):
    config = {"tts": "system", "final_chime_enabled": True}
    calls = []

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)
    monkeypatch.setattr(
        audio_worker,
        "play_final_chime",
        lambda _cfg: calls.append("chime"),
        raising=False,
    )
    monkeypatch.setattr(
        audio_worker,
        "speak_with_backend",
        lambda *_args, **_kwargs: calls.append("speech") or True,
    )
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    assert audio_worker.speak_line("Finished.", phase="final") is True
    assert calls == ["chime", "speech"]


def test_speak_line_omits_chime_for_non_final_phases(tmp_path, monkeypatch):
    config = {"tts": "system", "speak_mode": "both", "attention_enabled": True, "final_chime_enabled": True}

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    for phase in ("commentary", "attention"):
        calls = []
        monkeypatch.setattr(
            audio_worker,
            "play_final_chime",
            lambda _cfg: calls.append("chime"),
            raising=False,
        )
        monkeypatch.setattr(
            audio_worker,
            "speak_with_backend",
            lambda *_args, **_kwargs: calls.append("speech") or True,
        )

        assert audio_worker.speak_line("Status.", phase=phase) is True
        assert calls == ["speech"]


def test_speak_line_respects_disabled_final_chime(tmp_path, monkeypatch):
    config = {"tts": "system", "final_chime_enabled": False}
    calls = []

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)
    monkeypatch.setattr(
        audio_worker,
        "play_final_chime",
        lambda _cfg: calls.append("chime"),
        raising=False,
    )
    monkeypatch.setattr(
        audio_worker,
        "speak_with_backend",
        lambda *_args, **_kwargs: calls.append("speech") or True,
    )
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    assert audio_worker.speak_line("Finished.", phase="final") is True
    assert calls == ["speech"]


def test_speak_line_continues_when_final_chime_fails(tmp_path, monkeypatch):
    config = {"tts": "system", "final_chime_enabled": True}
    calls = []
    logs = []

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)

    def fail_chime(_cfg):
        calls.append("chime")
        raise RuntimeError("unavailable")

    monkeypatch.setattr(audio_worker, "play_final_chime", fail_chime, raising=False)
    monkeypatch.setattr(
        audio_worker,
        "speak_with_backend",
        lambda *_args, **_kwargs: calls.append("speech") or True,
    )
    monkeypatch.setattr(audio_worker, "append_log", logs.append)

    assert audio_worker.speak_line("Finished.", phase="final") is True
    assert calls == ["chime", "speech"]
    assert any("final-chime-error reason=RuntimeError" in line for line in logs)


def test_speak_line_plays_final_chime_once_when_falling_back(tmp_path, monkeypatch):
    config = {
        "tts": "primary",
        "fallback_tts": "system",
        "final_chime_enabled": True,
    }
    calls = []

    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: config)
    monkeypatch.setattr(
        audio_worker,
        "play_final_chime",
        lambda _cfg: calls.append("chime"),
    )

    def speak_with_backend(_line, cfg, backend, _should_cancel):
        calls.append(backend)
        assert cfg["tts"] == backend
        if backend == "primary":
            raise RuntimeError("primary unavailable")
        return True

    monkeypatch.setattr(audio_worker, "speak_with_backend", speak_with_backend)
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)

    assert audio_worker.speak_line("Finished.", phase="final") is True
    assert calls == ["chime", "primary", "system"]


def test_play_final_chime_removes_temporary_wave(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: {})
    real_named_temporary_file = audio_worker.tempfile.NamedTemporaryFile
    played = []
    generated_volumes = []

    def temporary_file(*args, **kwargs):
        kwargs["dir"] = tmp_path
        return real_named_temporary_file(*args, **kwargs)

    monkeypatch.setattr(audio_worker.tempfile, "NamedTemporaryFile", temporary_file)
    monkeypatch.setattr(
        audio_worker.completion_chime,
        "wav_bytes",
        lambda volume: generated_volumes.append(volume) or b"RIFF-test",
    )
    monkeypatch.setattr(
        audio_worker.ks,
        "spawn_player",
        lambda path, volume: played.append((path.read_bytes(), volume)) or True,
    )

    audio_worker.play_final_chime({"final_chime_volume": 0.6})

    assert generated_volumes == [0.6]
    assert played == [(b"RIFF-test", 1.0)]
    assert list(tmp_path.iterdir()) == []


@pytest.mark.parametrize("disable", ["speech_enabled", "final_chime_enabled"])
def test_preferences_changed_while_preparing_chime_block_player(monkeypatch, tmp_path, disable):
    cfg = {"tts": "system"}
    player, speech = Mock(), Mock()
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.tempfile, "tempdir", str(tmp_path))
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: dict(cfg))
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(audio_worker.completion_chime, "wav_bytes", lambda _: cfg.update({disable: False}) or b"sample")
    monkeypatch.setattr(audio_worker.ks, "spawn_player", player)
    monkeypatch.setattr(audio_worker, "speak_system", speech)
    if disable == "speech_enabled":
        with pytest.raises(audio_worker.PlaybackSkipped):
            audio_worker.speak_line("Sample ready.", phase="final")
        speech.assert_not_called()
    else:
        assert audio_worker.speak_line("Sample ready.", phase="final") is True
        speech.assert_called_once()
    player.assert_not_called()
    assert not list(tmp_path.glob("*.wav"))


def test_play_final_chime_reports_player_failure_and_removes_wave(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: {})
    real_named_temporary_file = audio_worker.tempfile.NamedTemporaryFile

    def temporary_file(*args, **kwargs):
        kwargs["dir"] = tmp_path
        return real_named_temporary_file(*args, **kwargs)

    monkeypatch.setattr(audio_worker.tempfile, "NamedTemporaryFile", temporary_file)
    monkeypatch.setattr(audio_worker.ks, "spawn_player", lambda _path, _volume: False)

    with pytest.raises(RuntimeError, match="final chime playback failed"):
        audio_worker.play_final_chime({})

    assert list(tmp_path.iterdir()) == []


def test_worker_idle_exit_seconds_uses_config():
    assert audio_worker.worker_idle_exit_seconds({"audio_worker_idle_exit_seconds": 12}) == 12
    assert audio_worker.worker_idle_exit_seconds({"audio_worker_idle_exit_seconds": 0}) == 0


def test_rss_limit_exceeded(monkeypatch):
    monkeypatch.setattr(audio_worker, "current_rss_mb", lambda: 900)

    exceeded, rss_mb, limit_mb = audio_worker.rss_limit_exceeded({"audio_worker_max_rss_mb": 768})

    assert exceeded is True
    assert rss_mb == 900
    assert limit_mb == 768


def test_worker_exits_when_warmup_already_exceeds_rss_limit(monkeypatch):
    logs = []
    events = []

    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "dequeue_audio_job", lambda _instance: None)
    monkeypatch.setattr(audio_worker, "prepare_worker_exit_if_queue_empty", lambda _instance: True)
    monkeypatch.setattr(
        audio_worker,
        "rss_limit_exceeded",
        lambda: (True, 700.0, 512.0),
    )
    monkeypatch.setattr(audio_worker, "append_log", logs.append)
    monkeypatch.setattr(
        audio_worker.diagnostics,
        "record_event",
        lambda event, **metadata: events.append((event, metadata)),
    )
    monkeypatch.setattr(
        audio_worker.time,
        "sleep",
        lambda _seconds: pytest.fail("worker must exit without idling"),
    )

    assert audio_worker.run_worker() == 0
    assert any("worker-rss-drained-exit" in line for line in logs)
    assert [event for event, _metadata in events] == [
        "worker_started",
        "worker_rss_exit",
    ]


def test_worker_drains_job_enqueued_during_rss_exit(tmp_path, monkeypatch):
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", tmp_path / "queue.json")
    monkeypatch.setattr(audio_worker, "STATE_PATH", tmp_path / "state.json")
    monkeypatch.setattr(audio_worker, "LOCK_PATH", tmp_path / "runtime.lock")
    audio_worker.save_json_unlocked(audio_worker.QUEUE_PATH, {"jobs": []})
    real_dequeue = audio_worker.dequeue_audio_job
    first_dequeue = True

    def dequeue_with_racing_enqueue(instance):
        nonlocal first_dequeue
        job = real_dequeue(instance)
        if first_dequeue:
            first_dequeue = False

            def enqueue(queue):
                queue["jobs"] = [
                    {
                        "message_id": "raced",
                        "session_key": "session-b",
                        "phase": "final",
                        "jarvis_line": "Queued during exit.",
                        "enqueued_ts_ms": int(time.time() * 1000),
                    }
                ]

            audio_worker.update_json(audio_worker.QUEUE_PATH, {"jobs": []}, enqueue)
        return job

    spoken = []
    monkeypatch.setattr(audio_worker, "dequeue_audio_job", dequeue_with_racing_enqueue)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(
        audio_worker,
        "rss_limit_exceeded",
        lambda: (True, 700.0, 512.0),
    )
    monkeypatch.setattr(
        audio_worker,
        "speak_line",
        lambda line, *_args, **_kwargs: spoken.append(line) or True,
    )
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(audio_worker.diagnostics, "record_event", lambda *_args, **_kwargs: None)

    assert audio_worker.run_worker() == 0
    assert spoken == ["Queued during exit."]
    assert audio_worker.load_json(audio_worker.QUEUE_PATH, {})["jobs"] == []
    state = audio_worker.load_json(audio_worker.STATE_PATH, {})
    assert "__audio_worker__" not in state


def test_worker_drains_pending_jobs_before_rss_exit(monkeypatch):
    jobs = [
        {"jarvis_line": "one", "phase": "commentary", "session_key": "a"},
        {"jarvis_line": "two", "phase": "final", "session_key": "b"},
        None,
    ]
    spoken = []
    logs = []

    monkeypatch.setattr(audio_worker, "dequeue_audio_job", lambda _instance: jobs.pop(0))
    monkeypatch.setattr(
        audio_worker,
        "speak_line",
        lambda line, *_args, phase="", **_kwargs: spoken.append((line, phase)),
    )
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (True, 700.0, 512.0))
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "prepare_worker_exit_if_queue_empty", lambda _instance: True)
    monkeypatch.setattr(audio_worker, "append_log", logs.append)

    assert audio_worker.run_worker() == 0
    assert spoken == [("one", "commentary"), ("two", "final")]
    assert any("worker-rss-drained-exit" in line for line in logs)


def test_worker_trace_records_speaking_completion_and_memory_exit(monkeypatch, tmp_path):
    jobs = [
        {
            "message_id": "abc",
            "jarvis_line": "secret line",
            "phase": "final",
            "session_key": "/private/session.jsonl",
        },
        None,
    ]
    events = []

    monkeypatch.setattr(audio_worker, "dequeue_audio_job", lambda _instance: jobs.pop(0))
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "audio.lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: {"tts": "system", "final_chime_enabled": False})
    monkeypatch.setattr(audio_worker, "speak_system", lambda *_args: None)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (True, 700.0, 512.0))
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "enter_instance", lambda *_args: "test")
    monkeypatch.setattr(audio_worker, "refresh_instance", lambda *_args: True)
    monkeypatch.setattr(audio_worker, "prepare_worker_exit_if_queue_empty", lambda _instance: True)
    monkeypatch.setattr(audio_worker, "append_log", lambda _line: None)
    monkeypatch.setattr(
        audio_worker.diagnostics,
        "record_event",
        lambda event, **metadata: events.append((event, metadata)),
    )

    assert audio_worker.run_worker() == 0

    assert [event for event, _metadata in events] == [
        "worker_started",
        "speaking",
        "completed",
        "worker_rss_exit",
    ]
    assert all("line" not in metadata for _event, metadata in events)
