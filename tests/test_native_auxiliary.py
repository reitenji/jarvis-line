import json
import hashlib
import http.server
import os
from pathlib import Path
import subprocess
import threading
import time

import pytest


BIN = Path(__file__).resolve().parents[1] / "native/target/debug/jarvis-line"


@pytest.fixture
def cli(tmp_path):
    if not BIN.is_file():
        if os.getenv("JARVIS_TEST_REQUIRE_NATIVE") == "1":
            pytest.fail("build the native CLI before running auxiliary tests")
        pytest.skip("native CLI not built")
    hooks = tmp_path / ".codex/hooks"
    hooks.mkdir(parents=True)

    def call(*args, code=0, stdin=None):
        result = subprocess.run([BIN, *args], input=stdin, capture_output=True, text=True, timeout=5,
                                env={"HOME": str(tmp_path), "PATH": "/nonexistent"})
        assert result.returncode == code, (result.stdout, result.stderr)
        assert "PRIVATE" not in result.stdout + result.stderr
        return result.stdout
    return hooks, call


def test_log_and_report_privacy(cli, tmp_path):
    hooks, call = cli
    (hooks / "jarvis_line_watcher.log").write_text(
        "1 job-done duration_ms=21 phase=final line=PRIVATE\n2 PRIVATE\n")
    assert call("logs", "tail", "watcher", "--lines", "2").splitlines()[1:] == [
        "1 job-done duration_ms=21 phase=final", "[details omitted]"]
    report = call("support-report", "--full")
    assert "### Queue Summary" in report and "1 job-done\n[details omitted]" in report
    assert "duration_ms" not in report
    output = tmp_path / "report.md"
    call("support-report", "--full", "--output", output)
    assert output.read_text().rstrip() == report.rstrip()


def test_trace_filters_and_clears(cli):
    hooks, call = cli
    trace = hooks / "jarvis_line_trace.jsonl"
    trace.write_text('{"event":"queued","ts_ms":1,"phase":"final","line":"PRIVATE"}\n'
                     '{"event":"completed","ts_ms":2,"duration_ms":99,"backend":"PRIVATE"}\n')
    assert json.loads(call("trace", "--json", "--limit=1")) == [
        {"ts_ms": 2, "event": "completed", "duration_ms": 99}]
    assert json.loads(call("trace", "--json"))[0]["phase"] == "final"
    call("trace", "--clear")
    assert not trace.exists()
    assert json.loads(call("trace", "--json")) == []


def test_report_and_snapshot_allowlists(cli):
    hooks, call = cli
    config = hooks / "jarvis_line_config.json"
    config.write_text('{"speak_mode":"PRIVATE"}')
    (hooks / "jarvis_line_audio_queue.json").write_text('{"jobs":[{"phase":"PRIVATE"},{"phase":"final"}]}')
    assert json.loads(call("diagnostics", "snapshot", "--json"))["queue"]["phase_counts"] == {
        "unknown": 1, "final": 1}
    report = call("support-report")
    assert '"speak_mode": "default/other"' in report and '"other": 1' in report
    config.write_text('{"speak_mode":"commentary_and_final"}')
    assert '"speak_mode": "commentary_and_final"' in call("support-report")


def test_emit_real_queue_skip_dedupe_and_attention(cli):
    hooks, call = cli
    # Advertise a live worker in this private HOME, so delivery exercises the
    # actual admission and queue lock without ever spawning or playing audio.
    state = hooks / ".jarvis_line_state.json"
    state.write_text(json.dumps({"__audio_worker__": {"pid": os.getpid(), "mode": "audio",
        "instance": "fixture", "heartbeat_ts_ms": int(time.time() * 1000)}}))
    cfg = hooks / "jarvis_line_config.json"
    cfg.write_text('{"speak_mode":"both","attention_enabled":true}')
    event = {"version": 1, "source": "Example Agent", "session_id": "1", "phase": "final_answer",
             "line": "Ready.", "text": "PRIVATE"}
    queued = call("emit", "--stdin", stdin=json.dumps(event))
    assert queued.strip() == "Queued Jarvis Line event for example-agent."
    queue = hooks / "jarvis_line_audio_queue.json"
    jobs = json.loads(queue.read_text())["jobs"]
    assert [j["jarvis_line"] for j in jobs] == ["Ready."]
    assert jobs[0]["session_key"] == "example-agent:1" and jobs[0]["phase"] == "final"
    assert "skipped playback" in call("emit", "--stdin", stdin=json.dumps(event))
    assert json.loads(queue.read_text())["jobs"] == jobs
    cache = hooks / "jarvis_line_latest_messages.json"
    cached = cache.read_bytes()
    call("emit", "--source", "test", "--session", "a", "--phase", "attention",
         "--attention-type", "input_required", "--line", "Choose.", "--text", "PRIVATE")
    assert cache.read_bytes() == cached
    assert any(j.get("attention_type") == "input_required" for j in json.loads(queue.read_text())["jobs"])
    assert "PRIVATE" not in queue.read_text() + cache.read_text() + state.read_text()
    cfg.write_text('{"speak_mode":"off"}')
    assert "skipped playback" in call("emit", "--stdin", stdin=json.dumps({**event, "line":"Disabled."}))
    before = queue.read_bytes()
    call("emit", "--stdin", stdin='{"line":"PRIVATE"}', code=2)
    call("emit", "--stdin", stdin=" " * 65537, code=2)
    assert queue.read_bytes() == before


def test_bundle_updates_do_not_run_an_installer(cli):
    _, call = cli
    for action in ("install", "apply"):
        assert "latest Jarvis Line DMG" in call("update", action, "--pre", code=1)


def test_snapshot_and_locked_recovery(cli):
    import fcntl
    hooks, call = cli
    now = int(time.time() * 1000)
    q = hooks / "jarvis_line_audio_queue.json"
    original = {"jobs": [{"phase": "final", "jarvis_line": "PRIVATE", "enqueued_ts_ms": now},
                         {"phase": "attention", "expires_ts_ms": now - 10},
                         {"phase": "commentary", "enqueued_ts_ms": 1}], "other": "PRIVATE"}
    q.write_text(json.dumps(original))
    mid = "4a" * 10
    (hooks / "jarvis_line_trace.jsonl").write_text(json.dumps({
        "event": "failed", "message_id": mid, "ts_ms": now, "text": "PRIVATE"}) + "\n")
    snapshot = json.loads(call("diagnostics", "snapshot", "--json"))
    assert snapshot["version"] == 1
    assert [snapshot["queue"][k] for k in ("active", "expired", "stale")] == [1, 1, 1]
    assert snapshot["deliveries"][0]["message_id"] == hashlib.sha256(mid.encode()).hexdigest()[:12]
    assert snapshot["health"] == "action_required"
    with (hooks / ".jarvis_line.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        busy = json.loads(call("diagnostics", "recover", "prune-expired", "--json", code=1))
        assert not busy["ok"] and not busy["changed"]
        assert json.loads(q.read_text()) == original
    result = json.loads(call("diagnostics", "recover", "prune-expired", "--json"))
    assert result["ok"] and result["changed"] and result["snapshot"]["queue"]["active"] == 1
    assert json.loads(q.read_text())["jobs"] == original["jobs"][:1]
    assert json.loads(q.read_text())["other"] == "PRIVATE"


def test_cleanup_status_matches_reference_without_deletion(cli, tmp_path, monkeypatch):
    from jarvis_line import cleanup
    monkeypatch.setenv("HOME", str(tmp_path))
    hooks, call = cli
    generated = tmp_path / ".jarvis-line/tts/generated"
    generated.mkdir(parents=True)
    entries = [generated / "jarvis_line_old.wav", hooks / "jarvis_line_watcher.log.1",
               hooks / ".jarvis_line_config.json.1.tmp", hooks / "unrelated.wav"]
    for path in entries:
        path.write_text("PRIVATE")
        os.utime(path, (1, 1))
    (generated / "kokoro_alias").symlink_to(entries[0])
    assert json.loads(call("cleanup", "status", "--json")) == cleanup.inspect().to_dict()
    assert all(p.read_text() == "PRIVATE" for p in entries)


def test_cleanup_run_active_owner_and_scoped_removal(cli):
    hooks, call = cli
    lock = hooks / ".jarvis_line_cleanup.lock.d"
    lock.mkdir()
    (lock / "owner.json").write_text(json.dumps({"pid": os.getpid(), "created_ts": 1}))
    old = hooks / "jarvis_line_audio_worker.log.1"
    old.write_text("old")
    os.utime(old, (1, 1))
    unrelated = hooks / "another.log.1"
    unrelated.write_text("untouched")
    assert json.loads(call("cleanup", "run", "--json"))["already_running"] and old.exists()
    (lock / "owner.json").unlink()
    lock.rmdir()
    result = json.loads(call("cleanup", "run", "--json"))
    assert result["removed_files"] == 1 and result["removed_bytes"] == 3
    assert result["last_success_at"] and not old.exists() and not lock.exists()
    assert unrelated.read_text() == "untouched"
    assert json.loads(call("cleanup", "run", "--json"))["removed_files"] == 0


def test_updates_use_local_fixture_no_pip(cli):
    _, call = cli
    class Index(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b'{"info":{"version":"99.2.3rc1"}}')
        def log_message(self, *args):
            pass
    with http.server.HTTPServer(("127.0.0.1", 0), Index) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            url = f"http://127.0.0.1:{server.server_port}/"
            call("update", "configure", "--source", "pypi", "--index-url", url)
            assert "Latest version: 99.2.3rc1" in call("update", "check", code=10)
        finally:
            server.shutdown()
            thread.join()
    assert "Could not check" in call("update", "check", "--source", "git", "--repo", "-PRIVATE", code=1)


def test_symlinks_and_special_files_are_not_followed(cli, tmp_path):
    hooks, call = cli
    secret = tmp_path / "secret"
    secret.write_text("PRIVATE")
    (hooks / "jarvis_line_trace.jsonl").symlink_to(secret)
    call("trace", "--clear", code=1)
    assert secret.read_text() == "PRIVATE"
    os.mkfifo(hooks / "jarvis_line_watcher.log")
    call("logs", "tail", "watcher", code=1)
    (hooks / "jarvis_line_watcher.log").unlink()
    out = tmp_path / "report.md"
    out.symlink_to(secret)
    call("support-report", "--output", out, code=1)
    assert secret.read_text() == "PRIVATE"
