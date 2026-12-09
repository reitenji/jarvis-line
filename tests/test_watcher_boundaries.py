import io
import json

import pytest

from jarvis_line import watcher


@pytest.fixture
def isolated(tmp_path, monkeypatch):
    for name in ("LATEST_MESSAGES_PATH", "AUDIO_QUEUE_PATH", "LOCK_PATH", "STATE_PATH", "LOG_PATH"):
        monkeypatch.setattr(watcher, name, tmp_path / name)
    monkeypatch.delenv("CODEX_THREAD_ID", raising=False)
    monkeypatch.setattr(watcher, "runtime_config", lambda: {})
    monkeypatch.setattr(watcher, "launch_audio_worker", lambda: None)
    monkeypatch.setattr(watcher.diagnostics, "record_event", lambda *args, **kwargs: None)


def test_only_spoken_line_persisted(isolated):
    payload = {"type": "message", "role": "assistant", "phase": "final_answer",
               "content": "Ordinary private context.\nJarvis line: All done."}
    assert watcher.maybe_speak_from_payload(payload, "one")
    for path in (watcher.LATEST_MESSAGES_PATH, watcher.AUDIO_QUEUE_PATH):
        saved = path.read_text()
        assert "All done." in saved
        assert "Ordinary private context." not in saved


def test_upgrade_scrubs_bodies_without_removing_jobs(isolated):
    entry = {"jarvis_line": "Ready.", "message_id": "k", "text": "unneeded body"}
    watcher.save_json(watcher.AUDIO_QUEUE_PATH, {"jobs": [entry]})
    watcher.save_json(watcher.LATEST_MESSAGES_PATH, {"sessions": {"one": {"latest": entry, "latest_final": entry}}})
    watcher.scrub_legacy_message_bodies()
    for path in (watcher.LATEST_MESSAGES_PATH, watcher.AUDIO_QUEUE_PATH):
        saved = path.read_text()
        assert "Ready." in saved
        assert "unneeded body" not in saved
        modified = path.stat().st_mtime_ns
        watcher.scrub_legacy_message_bodies()
        assert path.stat().st_mtime_ns == modified


def test_status_and_report_skip_oversized_cache_without_modifying_it(tmp_path, monkeypatch, capsys):
    from types import SimpleNamespace
    from jarvis_line import cli

    monkeypatch.setattr(watcher, "MAX_LEGACY_CACHE_BYTES", 8)
    for name in ("LATEST_PATH", "QUEUE_PATH", "STATE_PATH", "WATCHER_LOG_PATH", "AUDIO_WORKER_LOG_PATH"):
        monkeypatch.setattr(cli, name, tmp_path / name)
    monkeypatch.setattr(cli, "load_effective_config", lambda *_: {})
    original = b'{"sessions":{"one":{}}}'
    cli.LATEST_PATH.write_bytes(original)
    args = SimpleNamespace()
    assert cli.collect_support_data(args)["summary"]["cached_sessions"] is None
    assert cli.status(args) == 0
    assert "cached_sessions: n/a" in capsys.readouterr().out
    assert cli.LATEST_PATH.read_bytes() == original


def test_adapter_upgrades_legacy_storage_without_a_codex_watcher(isolated):
    from jarvis_line.events import SpeechEvent, emit_event

    old = {"text": "old body", "jarvis_line": "Still current.", "session_key": "old",
           "phase": "final", "updated_ts_ms": int(watcher.time.time() * 1000)}
    watcher.save_json(watcher.LATEST_MESSAGES_PATH, {"sessions": {"old": {"latest": old, "latest_final": old}}})
    watcher.save_json(watcher.AUDIO_QUEUE_PATH, {"jobs": [dict(old, enqueued_ts_ms=old["updated_ts_ms"])]})
    assert emit_event(SpeechEvent.from_mapping({"source": "gemini", "session_id": "new", "phase": "final", "line": "Next."}))
    for path in (watcher.LATEST_MESSAGES_PATH, watcher.AUDIO_QUEUE_PATH):
        saved = path.read_text()
        assert "Still current." in saved
        assert "old body" not in saved


@pytest.mark.parametrize("has_identity", [True, False])
def test_notify_never_borrows_another_chats_final(isolated, monkeypatch, has_identity):
    a = "11111111-1111-1111-1111-111111111111"
    b = "22222222-2222-2222-2222-222222222222"
    sessions = {f"codex:{i}": {"latest_final": {"session_key": f"codex:{i}", "phase": "final",
                "jarvis_line": line, "updated_ts_ms": int(watcher.time.time() * 1000)}}
                for i, line in [(a, "First project."), (b, "Second project.")]}
    watcher.save_json(watcher.LATEST_MESSAGES_PATH, {"active_session_key": f"codex:{b}", "sessions": sessions})
    queued = []
    monkeypatch.setattr(watcher, "queue_jarvis_line", lambda session, phase, line, *args: queued.append((session, line)) or True)
    event = {"type": "agent-turn-complete"}
    if has_identity:
        event["thread-id"] = a
    assert watcher.notify_trigger(json.dumps(event)) == 0
    assert queued == ([(f"codex:{a}", "First project.")] if has_identity else [])


def test_transcript_reader_skips_one_record_and_retains_split_line():
    stream = io.BytesIO(b"abcdefghijklmnop\nok\npar")
    records = watcher.transcript_records(stream, max_bytes=8)
    received = []
    for item in records:
        if item is None:
            break
        if item:
            received.append(item)
    assert received == [b"ok\n"]
    offset = stream.tell()
    stream.write(b"t\n")
    stream.seek(offset)
    assert next(records) == b"part\n"


def test_recovery_leaves_newly_appended_record_for_live_reader(tmp_path, monkeypatch):
    path = tmp_path / "session.jsonl"
    event = {"type": "response_item", "timestamp": "2026-01-01T00:00:00Z",
             "payload": {"role": "assistant", "type": "message", "content": "First."}}
    path.write_bytes(json.dumps(event).encode() + b"\n")

    def append_during_recovery(*_):
        with path.open("ab") as writer:
            writer.write(b"next record\n")
        return True

    monkeypatch.setattr(watcher, "maybe_speak_from_payload", append_during_recovery)
    with path.open("rb") as stream:
        assert watcher.recover_latest_recent_line(stream, "one", 0)
        assert next(watcher.transcript_records(stream)) == b"next record\n"


def test_notify_stdin_reads_a_bounded_number_of_bytes(monkeypatch):
    class Input(io.BytesIO):
        def read(self, size=-1):
            assert 0 < size <= 17
            return super().read(size)

    monkeypatch.setattr(watcher, "MAX_NOTIFY_BYTES", 16, raising=False)
    monkeypatch.setattr(watcher.sys, "stdin", io.TextIOWrapper(Input(b'{"note":"ordinary text"}')))
    assert watcher.load_notify_event() == {}
    assert watcher.load_notify_event('{"note":"ordinary text"}') == {}


@pytest.mark.parametrize("message,expected", [("A regular reply.", []), ("Jarvis line: New reply.", ["New reply."])])
def test_explicit_reply_never_replays_cache(isolated, monkeypatch, message, expected):
    event = {"type": "agent-turn-complete", "thread-id": "11111111-1111-1111-1111-111111111111",
             "last-assistant-message": message}
    queued = []
    monkeypatch.setattr(watcher, "watcher_is_healthy", lambda state: True)
    monkeypatch.setattr(watcher, "speak_latest_final_from_cache", lambda *a, **kw: pytest.fail("Unexpected replay"))
    monkeypatch.setattr(watcher, "queue_jarvis_line", lambda session, phase, line: queued.append(line))
    watcher.notify_trigger(json.dumps(event))
    assert queued == expected
