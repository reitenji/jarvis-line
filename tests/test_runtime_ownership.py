import json
from types import SimpleNamespace

import pytest

from jarvis_line import audio_worker, cleanup, cli, events, watcher


pytestmark = pytest.mark.usefixtures("isolated_jarvis_runtime")


@pytest.fixture
def runtime(tmp_path, monkeypatch):
    for module in (audio_worker, cli, watcher):
        monkeypatch.setattr(module, "STATE_PATH", tmp_path / "state.json")
        attr = "RUNTIME_LOCK_PATH" if module is cli else "LOCK_PATH"
        monkeypatch.setattr(module, attr, tmp_path / "runtime.lock")
    monkeypatch.setattr(watcher, "runtime_config", lambda: {})
    monkeypatch.setattr(watcher, "append_log", lambda *_: None)
    monkeypatch.setattr(watcher, "record_active_thread_id", lambda: None)
    monkeypatch.setattr(watcher, "current_session_candidates", lambda: [tmp_path])
    monkeypatch.setattr(watcher, "reap_child_processes", lambda: None)
    monkeypatch.setattr(watcher.os, "kill", lambda *_: pytest.fail("unexpected signal"))
    monkeypatch.setattr(cleanup, "process_liveness", lambda _pid: False)
    monkeypatch.setattr(watcher.subprocess, "check_output", lambda *_a, **_k: pytest.fail("unexpected process scan"))
    monkeypatch.setattr(watcher.subprocess, "run", lambda *_a, **_k: pytest.fail("unexpected command"))
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: pytest.fail("unexpected warmup"))
    monkeypatch.setattr(audio_worker, "append_log", lambda *_: None)
    monkeypatch.setattr(audio_worker.diagnostics, "record_event", lambda *_a, **_k: None)
    return cli.STATE_PATH


@pytest.mark.parametrize("probe", [cli.pid_alive, watcher.pid_alive])
def test_windows_liveness_queries_without_signaling(probe, monkeypatch):
    calls = []
    monkeypatch.setattr(cleanup, "_IS_WINDOWS", True)
    monkeypatch.setattr(cleanup, "_windows_pid_alive", lambda pid: calls.append(pid) or True)
    monkeypatch.setattr(cleanup.os, "kill", lambda *_: pytest.fail("unexpected signal"))
    assert probe(324) is True
    assert calls == [324]
    for invalid in (0, -1, True, 2**64):
        assert probe(invalid) is False
    assert calls == [324]


def test_inconclusive_posix_status_is_not_proof_of_exit(monkeypatch):
    def deny(_pid, sig):
        assert sig == 0
        raise PermissionError

    def missing_status(*args, **kwargs):
        raise cleanup.subprocess.CalledProcessError(1, "ps", output="")

    monkeypatch.setattr(cleanup, "_IS_WINDOWS", False)
    monkeypatch.setattr(cleanup.os, "kill", deny)
    monkeypatch.setattr(cleanup.subprocess, "check_output", missing_status)
    assert cleanup.process_liveness(321) is None
    assert not cleanup._pid_is_dead(321)


@pytest.mark.parametrize("key,launch", [
    ("__watcher__", watcher.launch_watcher),
    ("__audio_worker__", watcher.launch_audio_worker),
])
def test_replacement_and_stop_revoke_only_the_owned_instance(runtime, monkeypatch, key, launch):
    runtime.write_text(json.dumps({key: {"pid": 125}, "untouched": 1}))
    launches = []

    def spawn(cmd, **kwargs):
        launches.append(kwargs["env"]["JARVIS_LINE_INSTANCE"])
        return SimpleNamespace(pid=321)

    monkeypatch.setattr(watcher.subprocess, "Popen", spawn)
    monkeypatch.setattr(watcher, "pid_alive", lambda _pid: True)
    if key == "__watcher__":
        monkeypatch.setattr(watcher, "launch_audio_worker", lambda: None)
    launch()
    state = json.loads(runtime.read_text())
    assert state[key]["pid"] == 321
    assert state[key]["instance"] == launches[0]
    launch()
    assert len(launches) == 1
    state[key]["heartbeat_ts_ms"] = 1
    runtime.write_text(json.dumps(state))
    launch()
    assert len(set(launches)) == 2

    monkeypatch.setattr(watcher.os, "getpid", lambda: 321)
    monkeypatch.setenv("JARVIS_LINE_INSTANCE", launches[0])
    run = watcher.watch_sessions if key == "__watcher__" else audio_worker.run_worker
    assert run() == 0
    assert json.loads(runtime.read_text())[key]["instance"] == launches[1]

    assert cli.runtime_stop(None) == 0
    state = json.loads(runtime.read_text())
    assert state["__runtime__"]["stopped"] is True and state["untouched"] == 1
    assert key not in state
    launch()
    assert len(launches) == 2
    monkeypatch.setenv("JARVIS_LINE_INSTANCE", launches[1])
    assert run() == 0


def test_stop_during_worker_idle_exits_before_next_dequeue(runtime, monkeypatch):
    monkeypatch.delenv("JARVIS_LINE_INSTANCE", raising=False)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (False, None, 0))
    monkeypatch.setattr(audio_worker, "worker_idle_exit_seconds", lambda: 0)
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(audio_worker, "QUEUE_PATH", runtime.with_name("queue.json"))
    def stop_and_queue(_):
        assert not json.loads(runtime.read_text()).get("__runtime__")
        assert cli.runtime_stop(None) == 0
        audio_worker.QUEUE_PATH.write_text(json.dumps({"jobs": [{"message_id": "later"}]}))
    monkeypatch.setattr(audio_worker.time, "sleep", stop_and_queue)
    assert audio_worker.run_worker() == 0
    assert json.loads(audio_worker.QUEUE_PATH.read_text())["jobs"] == [{"message_id": "later"}]
    assert "__audio_worker__" not in json.loads(runtime.read_text())


@pytest.mark.parametrize("identity", [{}, {"instance": "synthetic-worker"}])
def test_restart_refuses_unverified_legacy_or_unresponsive_worker(runtime, monkeypatch, capsys, identity):
    runtime.write_text(json.dumps({"__audio_worker__": {"pid": 321, **identity}}))
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(cli, "load_effective_config", lambda *_: {"tts": "system"})
    ticks = iter(range(100))
    monkeypatch.setattr(cli.time, "monotonic", lambda: next(ticks))
    monkeypatch.setattr(cli.time, "sleep", lambda _: None)

    assert cli.runtime_restart(SimpleNamespace(test=False)) != 0
    assert json.loads(runtime.read_text())["__runtime__"]["stopped"]
    text = capsys.readouterr().out.lower()
    assert "stop requested" in text and "stopped jarvis line runtime" not in text
    assert ("legacy" if not identity else "pending") in text


def test_restart_launches_after_cooperative_acknowledgement(runtime, monkeypatch):
    key = "__audio_worker__"
    monkeypatch.setattr(cli.os, "getpid", lambda: 321)
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(cli, "load_effective_config", lambda *_: {"tts": "system"})
    runtime.write_text(json.dumps({key: {"pid": 321, "instance": "old"}}))
    def finish(_):
        assert json.loads(runtime.read_text())["__runtime__"]["stopped"]
        audio_worker.release_instance(key, "old", runtime, audio_worker.LOCK_PATH)
    monkeypatch.setattr(cli.time, "sleep", finish)
    launched = []
    def launch(cmd, **_):
        state = json.loads(runtime.read_text())
        assert key not in state and not state["__runtime__"]["stopped"]
        launched.append(cmd)
        return SimpleNamespace(returncode=0, stderr="")
    monkeypatch.setattr(cli.subprocess, "run", launch)
    assert cli.runtime_restart(SimpleNamespace(test=False)) == 0
    assert len(launched) == 1


@pytest.mark.parametrize("key,launch", [
    ("__watcher__", watcher.launch_watcher),
    ("__audio_worker__", watcher.launch_audio_worker),
])
def test_live_stale_instance_must_retire_before_replacement(runtime, monkeypatch, key, launch):
    record = {"pid": 321, "instance": "old", "heartbeat_ts_ms": 1}
    runtime.write_text(json.dumps({key: record}))
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: None)
    spawned = []
    monkeypatch.setattr(watcher.subprocess, "Popen", lambda *_a, **_k: spawned.append(322) or SimpleNamespace(pid=322))
    launch()
    assert not spawned and json.loads(runtime.read_text())[key]["retiring"]
    monkeypatch.setattr(watcher.os, "getpid", lambda: 321)
    audio_worker.release_instance(key, "other", runtime, audio_worker.LOCK_PATH)
    assert json.loads(runtime.read_text())[key]["retiring"]
    assert not audio_worker.refresh_instance(key, "old", runtime, audio_worker.LOCK_PATH)
    audio_worker.release_instance(key, "old", runtime, audio_worker.LOCK_PATH)
    launch()
    assert spawned == [322] and json.loads(runtime.read_text())[key]["instance"] != "old"


def test_stop_during_mock_playback_preserves_next_job(runtime, monkeypatch):
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (False, None, 0))
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: {"tts": "system"})
    now = int(audio_worker.time.time() * 1000)
    jobs = [{"jarvis_line": word, "message_id": word, "phase": "final", "enqueued_ts_ms": now}
            for word in ("first", "second")]
    audio_worker.save_json_unlocked(audio_worker.QUEUE_PATH, {"jobs": jobs})
    played = []
    def playback(line, *_args, **_kwargs):
        played.append(line)
        cli.runtime_stop(None)
        assert "__audio_worker__" in json.loads(runtime.read_text())
        return True
    monkeypatch.setattr(audio_worker, "speak_line", playback)
    monkeypatch.setattr(audio_worker.time, "sleep", lambda _: pytest.fail("unexpected idle wait"))
    assert audio_worker.run_worker() == 0
    assert len(played) == 1
    assert len(json.loads(audio_worker.QUEUE_PATH.read_text())["jobs"]) == 1
    assert "__audio_worker__" not in json.loads(runtime.read_text())


def test_adapter_job_after_final_empty_check_launches_replacement(runtime, monkeypatch):
    monkeypatch.setattr(audio_worker.os, "getpid", lambda: 321)
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (True, 700, 512))
    launches = []
    played = []

    def spawn(_cmd, **kwargs):
        launches.append(kwargs["env"][audio_worker.INSTANCE_ENV])
        return SimpleNamespace(pid=322)

    def enqueue_before_finally(event, **_):
        if event == "worker_rss_exit" and audio_worker.os.getpid() == 321:
            assert events.emit_event(events.SpeechEvent(1, "codex", "sample", "final", "Next job."))

    monkeypatch.setattr(watcher.subprocess, "Popen", spawn)
    monkeypatch.setattr(audio_worker.diagnostics, "record_event", enqueue_before_finally)
    monkeypatch.setattr(audio_worker, "speak_line", lambda line, *_a, **_k: played.append(line) or True)
    assert audio_worker.run_worker() == 0
    assert len(launches) == 1
    assert json.loads(runtime.read_text())["__audio_worker__"]["instance"] == launches[0]

    monkeypatch.setattr(audio_worker.os, "getpid", lambda: 322)
    monkeypatch.setenv(audio_worker.INSTANCE_ENV, launches[0])
    assert audio_worker.run_worker() == 0
    assert played == ["Next job."]
    assert json.loads(audio_worker.QUEUE_PATH.read_text())["jobs"] == []


@pytest.mark.parametrize("action", ["stop", "retire"])
def test_revocation_after_dequeue_finishes_only_claimed_job(runtime, monkeypatch, action):
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    monkeypatch.setattr(audio_worker, "warm_tts_if_configured", lambda: None)
    monkeypatch.setattr(audio_worker, "rss_limit_exceeded", lambda: (False, None, 0))
    now = int(audio_worker.time.time() * 1000)
    jobs = [{"message_id": word, "session_key": word, "jarvis_line": word, "phase": "final",
             "enqueued_ts_ms": now} for word in ("first", "second")]
    audio_worker.save_json_unlocked(audio_worker.QUEUE_PATH, {"jobs": jobs, "last_session_key": "first"})
    dequeue = audio_worker.dequeue_audio_job
    played = []

    def revoke_after_claim(instance):
        job = dequeue(instance)
        assert job is not None and job["message_id"] == "second"
        if action == "stop":
            assert cli.runtime_stop(None) == 0
        else:
            audio_worker.update_json(runtime, {}, lambda state: state["__audio_worker__"].update(retiring=True))
        return job

    monkeypatch.setattr(audio_worker, "dequeue_audio_job", revoke_after_claim)
    monkeypatch.setattr(audio_worker, "speak_line", lambda line, *_a, **_k: played.append(line) or True)
    assert audio_worker.run_worker() == 0
    assert played == ["second"]
    queue = json.loads(audio_worker.QUEUE_PATH.read_text())
    assert queue["jobs"] == jobs[:1] and queue["last_session_key"] == "second"
    assert "__audio_worker__" not in json.loads(runtime.read_text())


def test_retired_worker_cannot_release_replacement_slot(runtime, monkeypatch):
    monkeypatch.setattr(audio_worker.os, "getpid", lambda: 321)
    replacement = {"pid": 321, "instance": "new", "mode": "audio"}
    runtime.write_text(json.dumps({"__audio_worker__": replacement}))
    assert audio_worker.prepare_worker_exit_if_queue_empty("old")
    assert json.loads(runtime.read_text())["__audio_worker__"] == replacement
    assert not audio_worker.QUEUE_PATH.exists()


@pytest.mark.parametrize("mode", ["file", "supervisor"])
def test_managed_watcher_acknowledges_stop_on_heartbeat(runtime, monkeypatch, mode):
    key = "__watcher__"
    token = "synthetic-watcher"
    monkeypatch.setattr(watcher.os, "getpid", lambda: 321)
    monkeypatch.setenv(audio_worker.INSTANCE_ENV, token)
    monkeypatch.setattr(cleanup, "process_liveness", lambda _: True)
    runtime.write_text(json.dumps({key: {"pid": 321, "instance": token, "mode": mode}}))
    monkeypatch.setattr(watcher, "launch_audio_worker", lambda: None)
    monkeypatch.setattr(watcher, "maybe_run_cleanup", lambda *_: 1.0)
    monkeypatch.setattr(watcher, "current_session_candidates", lambda: [])
    monkeypatch.setattr(watcher, "WATCHER_HEARTBEAT_SECONDS", 0)
    def stop(_):
        assert not json.loads(runtime.read_text()).get("__runtime__")
        cli.runtime_stop(None)
        assert key in json.loads(runtime.read_text())
    monkeypatch.setattr(watcher.time, "sleep", stop)
    if mode == "file":
        session = runtime.with_name("synthetic.jsonl")
        session.touch()
        assert watcher.watch_file(session) == 0
    else:
        assert watcher.watch_sessions() == 0
    assert key not in json.loads(runtime.read_text())
