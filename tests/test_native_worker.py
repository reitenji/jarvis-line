import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import uuid

import pytest

from jarvis_line import audio_worker as worker, cli, managed_voice, watcher


KEY = "__audio_worker__"
ROOT = Path(__file__).resolve().parents[1]


@pytest.mark.parametrize(("backend", "warm", "venv", "marked", "native"), [
    ("system", True, True, True, True), ("macos", True, False, True, True),
    ("command", False, False, True, True), ("piper", True, True, True, True),
    ("kokoro", False, False, True, True), ("kokoro", False, True, True, False),
    ("kokoro", True, False, True, False), ("system", False, False, False, False),
])
def test_watcher_chooses_only_eligible_native_worker(tmp_path, monkeypatch, backend, warm, venv, marked, native):
    prefix = tmp_path / "runtime"
    (prefix / "bin").mkdir(parents=True)
    exe = prefix / "bin/jarvis-line"
    exe.touch(mode=0o700)
    (prefix / ".jarvis-line-bundled").touch()
    if marked:
        (prefix / ".jarvis-line-native-audio-worker").touch()
    python = tmp_path / "kokoro"
    if venv:
        python.touch()
    monkeypatch.setattr(watcher.sys, "platform", "darwin")
    monkeypatch.setattr(watcher.sys, "prefix", str(prefix))
    monkeypatch.setattr(watcher, "KOKORO_PY", python)
    monkeypatch.setattr(watcher.managed_voice, "uses_managed_kokoro", lambda _: False)
    monkeypatch.setattr(watcher, "runtime_config", lambda: {"tts": backend, "warm_tts": warm})
    monkeypatch.setattr(watcher, "reap_child_processes", lambda: None)
    calls = []
    monkeypatch.setattr(watcher, "_launch_instance", lambda key, mode, cmd, healthy: calls.append(cmd))
    watcher.launch_audio_worker()
    interpreter = python if backend == "kokoro" and venv else prefix / "bin/python3"
    assert calls == ([[str(exe), "audio-worker"]] if native else
                     [[str(interpreter), "-I", "-B", str(watcher.WORKER_PATH)]])


@pytest.fixture
def idle(tmp_path):
    if sys.platform != "darwin":
        pytest.skip("bundled macOS worker")
    binary = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "native/target")) / "debug/jarvis-line"
    if not binary.is_file():
        if os.environ.get("JARVIS_TEST_REQUIRE_NATIVE") == "1":
            pytest.fail("build the native binary before testing the idle worker")
        pytest.skip("native binary not built")
    prefix = tmp_path / "Moved App.app/Contents/Resources/runtime"
    bin_dir = prefix / "bin"
    bin_dir.mkdir(parents=True)
    exe = bin_dir / "jarvis-line"
    shutil.copy2(binary, exe)
    home = tmp_path / "home"
    hooks = home / ".codex/hooks"
    hooks.mkdir(parents=True)
    (bin_dir / "python3").symlink_to(sys.executable)
    site = prefix / "lib/python3.11/site-packages"
    site.mkdir(parents=True)
    (site / "jarvis_line").symlink_to(Path(worker.__file__).parent, target_is_directory=True)
    state, queue, lock = (hooks / p for p in (".jarvis_line_state.json", "jarvis_line_audio_queue.json",
                                              ".jarvis_line.lock"))
    token = uuid.uuid4().hex
    procs = []

    def launch(settings=None, jobs=(), legacy=False, publish_delay=0, speaker_stub=False, **changes):
        config = {"tts": "command", "command": ["/usr/bin/false"], "warm_tts": False,
                  "final_chime_enabled": False, "speak_mode": "both", "fallback_tts": None,
                  "audio_worker_idle_exit_seconds": 3, "audio_worker_max_rss_mb": 0, **(settings or {})}
        worker.save_json_unlocked(hooks / "jarvis_line_config.json", config)
        worker.save_json_unlocked(queue, {"jobs": list(jobs), "last_session_key": "first", "other": 41})
        with worker.file_lock(lock):
            driver = exe
            if speaker_stub:
                driver = exe.rename(bin_dir / "worker-fixture")
                exe.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$HOME/voice.args"\n/bin/cat > "$HOME/voice.stdin"\n')
                exe.chmod(0o700)
            command = ([str(bin_dir / "python3"), "-I", "-B", str(site / "jarvis_line/audio_worker.py")]
                       if legacy else [str(driver), "audio-worker"])
            proc = subprocess.Popen(command, env={
                **os.environ, "HOME": str(home), worker.INSTANCE_ENV: token,
            }, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            procs.append(proc)
            if publish_delay:
                time.sleep(publish_delay)
                assert proc.poll() is None
            record = {**worker.instance_record(proc.pid, "audio", token), "heartbeat_ts_ms": 0, **changes}
            worker.save_json_unlocked(state, {KEY: record, "untouched": {"sample": 1}})
        return proc

    yield launch, state, queue, lock, bin_dir
    for proc in procs:
        if proc.poll() is None:
            proc.kill()
        proc.communicate(timeout=2)


def wait_until(predicate, timeout=3):
    end = time.monotonic() + timeout
    while not predicate():
        assert time.monotonic() < end, "worker did not reach the expected state"
        time.sleep(0.01)


@pytest.mark.parametrize("reason", ["idle", "rss"])
def test_idle_worker_releases_only_its_slot_and_never_rewrites_queue(idle, reason):
    launch, state, queue, _, _ = idle
    settings = ({"audio_worker_idle_exit_seconds": 0.3} if reason == "idle" else
                {"audio_worker_idle_exit_seconds": 0, "audio_worker_max_rss_mb": 0.001})
    proc = launch(settings)
    original = queue.stat()
    assert proc.wait(timeout=2) == 0, proc.stderr.read()
    assert json.loads(state.read_text()) == {"untouched": {"sample": 1}}
    assert (queue.stat().st_ino, queue.stat().st_mtime_ns) == (original.st_ino, original.st_mtime_ns)


@pytest.mark.parametrize("action", ["stop", "retire", "replace"])
def test_published_worker_checks_ownership_before_handoff(idle, action):
    launch, state, queue, lock, _ = idle
    proc = launch()
    wait_until(lambda: json.loads(state.read_text())[KEY]["heartbeat_ts_ms"] > 0)
    with worker.file_lock(lock):
        saved = json.loads(state.read_text())
        if action == "replace":
            saved[KEY]["instance"] = "another instance"
        elif action == "stop":
            saved["__runtime__"] = {"stopped": True}
        else:
            saved[KEY]["retiring"] = True
        worker.save_json_unlocked(state, saved)
        worker.save_json_unlocked(queue, {"jobs": [{"message_id": "still pending"}]})
    assert proc.wait(timeout=2) == 0
    if action != "replace":
        saved.pop(KEY)
    assert json.loads(state.read_text()) == saved
    assert json.loads(queue.read_text()) == {"jobs": [{"message_id": "still pending"}]}


def test_active_drain_does_not_need_a_python_executable(idle):
    launch, state, queue, _, bin_dir = idle
    (bin_dir / "python3").unlink()
    job = {"message_id": "pending", "jarvis_line": "sample", "phase": "final",
           "enqueued_ts_ms": int(time.time() * 1000)}
    proc = launch({"command": ["/usr/bin/true"], "audio_worker_idle_exit_seconds": 0.05}, jobs=[job, job])
    assert proc.wait(timeout=2) == 0
    assert KEY not in json.loads(state.read_text())
    assert json.loads(queue.read_text())["jobs"] == []
    events = list(map(json.loads, (state.parent / "jarvis_line_trace.jsonl").read_text().splitlines()))
    assert [e["message_id"] for e in events if e["event"] == "completed"] == ["pending"]


def test_delayed_publication_never_adopts_another_nonce(idle):
    launch, state, queue, _, _ = idle
    proc = launch(jobs=[{"message_id": "pending"}], publish_delay=0.2, instance="other")
    assert proc.wait(timeout=1) == 0
    assert json.loads(state.read_text())[KEY]["instance"] == "other"
    assert json.loads(queue.read_text())["jobs"] == [{"message_id": "pending"}]


def test_lost_lock_deadline_leaves_published_state_and_jobs_untouched(idle):
    launch, state, queue, lock, _ = idle
    proc = launch({"audio_worker_idle_exit_seconds": 0})
    wait_until(lambda: json.loads(state.read_text())[KEY]["heartbeat_ts_ms"] > 0)
    with worker.file_lock(lock):
        worker.save_json_unlocked(queue, {"jobs": [{"message_id": "locked job"}]})
        before = state.read_bytes(), queue.read_bytes()
        assert proc.wait(timeout=6) != 0
        assert (state.read_bytes(), queue.read_bytes()) == before


def test_stop_between_claim_and_audio_lock_preserves_next_job(idle):
    launch, state, queue, lock, _ = idle
    now = int(time.time() * 1000)
    jobs = [{"message_id": name, "phase": "final", "jarvis_line": name, "enqueued_ts_ms": now}
            for name in ("one", "two")]
    marker = state.parent / "played"
    with worker.file_lock(state.parent / ".jarvis_line_audio.lock"):
        proc = launch({"command": ["/usr/bin/touch", str(marker)]}, jobs)
        wait_until(lambda: len(json.loads(queue.read_text())["jobs"]) == 1)
        with worker.file_lock(lock):
            saved = json.loads(state.read_text())
            saved["__runtime__"] = {"stopped": True}
            worker.save_json_unlocked(state, saved)
    assert proc.wait(timeout=2) == 0, proc.stderr.read()
    assert json.loads(queue.read_text())["jobs"] == jobs[1:]
    assert not marker.exists()
    saved = json.loads(state.read_text())
    assert not cli._pending_runtime(saved) and KEY not in saved


def test_uninstall_waits_for_native_worker_retirement(idle, monkeypatch):
    launch, state, _, lock, bin_dir = idle
    proc = launch({"audio_worker_idle_exit_seconds": 0})
    wait_until(lambda: json.loads(state.read_text())[KEY]["heartbeat_ts_ms"] > 0)
    monkeypatch.setenv("HOME", str(state.parents[2]))
    monkeypatch.setattr(sys, "prefix", str(bin_dir.parent))
    monkeypatch.setattr(cli, "STATE_PATH", state)
    monkeypatch.setattr(cli, "RUNTIME_LOCK_PATH", lock)
    # Only the retirement handshake, never uninstall or remove an installation.
    managed_voice._retire_runtime(cli)
    assert KEY not in json.loads(state.read_text())
    assert proc.wait(timeout=1) == 0


def test_job_at_idle_exit_is_drained_once_with_fairness_and_cancellation(idle):
    launch, state, queue, lock, _ = idle
    proc = launch({"audio_worker_idle_exit_seconds": 0.25, "attention_enabled": True,
                   "command": ["/usr/bin/true"]})
    wait_until(lambda: json.loads(state.read_text())[KEY]["heartbeat_ts_ms"] > 0)
    with worker.file_lock(lock):
        # The idle deadline expires while the enqueuer owns the publication lock.
        time.sleep(0.30)
        now = int(time.time() * 1000)
        def job(session, name, phase="final", **extra):
            return dict(session_key=session, message_id=name, jarvis_line=name, phase=phase,
                        enqueued_ts_ms=now, **extra)
        jobs = [job("first", "first"), job("second", "second"), job("third", "last", "commentary"),
                job("first", "cancelled", "attention", attention_type="input_required", correlation_token="a"),
                job("first", "expired", expires_ts_ms=now - 1)]
        cancel = worker.attention_cancellation_key("first", "input_required", "a")
        worker.save_json_unlocked(queue, dict(jobs=jobs, last_session_key="first", other=41,
                                               attention_cancellations={cancel: now}))
    assert proc.wait(timeout=4) == 0, proc.stderr.read()
    events = list(map(json.loads, (state.parent / "jarvis_line_trace.jsonl").read_text().splitlines()))
    assert [e["pid"] for e in events if e["event"] == "worker_started"] == [proc.pid]
    assert [e["message_id"] for e in events if e["event"] == "completed"] == ["second", "first", "last"]
    assert [e["message_id"] for e in events if e["event"] == "cancelled"] == ["cancelled"]
    final = json.loads(queue.read_text())
    assert (final["jobs"], final["last_session_key"], final["other"]) == ([], "third", 41)
    assert KEY not in json.loads(state.read_text())


def test_idle_heartbeat_and_cpu_with_disabled_timeout(idle):
    launch, state, _, lock, _ = idle
    proc = launch({"audio_worker_idle_exit_seconds": 0})
    def heartbeat():
        return json.loads(state.read_text())[KEY]["heartbeat_ts_ms"]
    wait_until(lambda: heartbeat() > 0)
    first = heartbeat()
    wait_until(lambda: heartbeat() > first, timeout=7)
    with worker.file_lock(lock):
        saved = json.loads(state.read_text())
        saved[KEY]["retiring"] = True
        worker.save_json_unlocked(state, saved)
    wait_until(lambda: KEY not in json.loads(state.read_text()))
    _, status, usage = os.wait4(proc.pid, 0)
    proc.returncode = os.waitstatus_to_exitcode(status)
    cpu = usage.ru_utime + usage.ru_stime
    print(f"idle CPU: {cpu:.3f}s across two heartbeats")
    assert proc.returncode == 0 and cpu < 0.5


@pytest.mark.parametrize("legacy", [True, False], ids=["python", "native"])
def test_idle_to_first_job_latency(idle, legacy):
    launch, state, queue, lock, _ = idle
    proc = launch({"audio_worker_idle_exit_seconds": 0.25, "command": ["/usr/bin/true"]}, legacy=legacy)
    wait_until(lambda: json.loads(state.read_text())[KEY]["heartbeat_ts_ms"] > 0)
    with worker.file_lock(lock):
        now = int(time.time() * 1000)
        worker.save_json_unlocked(queue, {"jobs": [{"phase": "final", "message_id": "sample",
                                                  "jarvis_line": "sample", "enqueued_ts_ms": now}]})
    assert proc.wait(timeout=4) == 0, proc.stderr.read()
    events = list(map(json.loads, (state.parent / "jarvis_line_trace.jsonl").read_text().splitlines()))
    spoke, = [e for e in events if e["event"] == "speaking"]
    latency = spoke["ts_ms"] - now
    print(f"{'python' if legacy else 'native'} idle to speaking: {latency}ms")
    # A broad CI guard; the paired local timings are the evidence for rollout.
    assert 0 <= latency < 750
