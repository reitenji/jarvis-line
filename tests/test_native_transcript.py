import ctypes
import json
import os
from pathlib import Path
import sys

import pytest

from jarvis_line import native_core, watcher


@pytest.fixture(scope="module")
def lib():
    name = {"darwin": "libjarvis_line_native.dylib", "win32": "jarvis_line_native.dll"}.get(
        sys.platform, "libjarvis_line_native.so")
    path = Path(__file__).resolve().parents[1] / "native/target/debug" / name
    if not path.is_file():
        if os.getenv("JARVIS_TEST_REQUIRE_NATIVE") == "1":
            pytest.fail("build the native library before running transcript parity tests")
        pytest.skip("Rust build not available")
    return ctypes.CDLL(str(path))


def response(**payload):
    return {"type": "response_item", "payload": payload}


@pytest.fixture
def calls(monkeypatch):
    captured = []
    for name in ("remember_latest_message", "queue_jarvis_line", "cancel_attention_job",
                 "remember_approval_reviewer"):
        monkeypatch.setattr(watcher, name, lambda *a, _name=name, **kw:
                            captured.append((_name, a, kw)) or True)
    return captured


@pytest.fixture(params=["python", "rust"])
def engine(request, monkeypatch):
    selected = request.getfixturevalue("lib") if request.param == "rust" else None
    monkeypatch.setattr(native_core, "library", lambda: selected)


def test_record_limits_and_invalid_fields(engine, monkeypatch, calls):
    monkeypatch.setattr(watcher, "runtime_config", lambda: {})
    for raw in (None, [], b'\xff', b'{"', b'[]', b'{}' + b'\0', "\ud800",
                json.dumps(response(type=[])), json.dumps(response(type={"bad": True})),
                json.dumps(response(role=[], text="Jarvis line: ignored.")),
                json.dumps(response(type="message", text="Jarvis line: bad \udfff")),
                json.dumps(response(type="function_call_output", call_id="\ud800")),
                json.dumps(response(type="function_call", name="request_user_input",
                                    arguments=r'{"questions":[{"header":"\udfff"}]}')),
                json.dumps(response(type="function_call", name="request_user_input",
                                    arguments="[" * 2000 + "]" * 2000)),
                "[" * 2000 + "]" * 2000,
                json.dumps(response(type="message", text="Jarvis line: oversized")).ljust(
                    watcher.MAX_TRANSCRIPT_RECORD_BYTES + 1)):
        watcher.process_line(raw, "test")
    assert calls == []


@pytest.mark.parametrize("as_bytes", [False, True])
def test_source_size_counts_utf8_bytes_including_newline(engine, monkeypatch, calls, as_bytes):
    monkeypatch.setattr(watcher, "runtime_config", lambda: {})
    text = json.dumps(response(text="Jarvis line: \u65e5"), ensure_ascii=False)
    limit = watcher.MAX_TRANSCRIPT_RECORD_BYTES
    raw = text + " " * (limit - len(text.encode()) - 1) + "\n"
    if as_bytes:
        raw = raw.encode()
    watcher.process_line(raw, "test")
    assert calls == [(name, ("test", "final", "\u65e5"), {})
                     for name in ("remember_latest_message", "queue_jarvis_line")]
    calls.clear()
    watcher.process_line(raw + (b"\n" if as_bytes else "\n"), "test")
    assert calls == []


@pytest.mark.parametrize("encoding", ["utf-8-sig", "utf-16", "utf-32"])
def test_json_byte_encodings(engine, monkeypatch, calls, encoding):
    monkeypatch.setattr(watcher, "runtime_config", lambda: {})
    text = json.dumps(response(text="Jarvis line: \u65e5"), ensure_ascii=False)
    watcher.process_line(text.encode(encoding), "test")
    assert calls[-1] == ("queue_jarvis_line", ("test", "final", "\u65e5"), {})


@pytest.mark.parametrize("cfg", [
    {}, {"speak_without_prefix": True, "max_spoken_chars": 12},
    {"line_prefixes": ["Note:", "Jarvis line:"], "attention_enabled": True},
])
def test_dispatch_matches_python(lib, monkeypatch, calls, cfg):
    monkeypatch.setattr(watcher, "runtime_config", lambda: cfg)
    body = "Private preamble\nNote: First\nJARVIS LINE: \u0130yi \U0001f600\nPrivate footer"
    message = dict(type="message", role="assistant", phase="final_answer",
                   content=[{"type": "output_text", "text": body}])
    events = [
        response(**message), response(**{**message, "role": None}),
        *(response(**{**message, "role": role}) for role in ("developer", "tool", "user")),
        response(type="message", content=[{"content": [{"value": body}]}]),
        response(type="agent_message", message="Ordinary sentence."),
        {"type": "event_msg", "phase": "final", "payload": {"type": "agent_message", "text": body}},
        {"payload": {"type": "task_complete", "last_agent_message": body}},
        {"payload": {"type": "task_complete", "last_agent_message": "plain"}, "item": message},
        {"payload": {"type": "task_complete", "last_agent_message": "plain"}},
        {"message": message}, {"item": message},
        {"message": {**message, "role": "user"}, "item": message},
        {"type": "turn_context", "payload": {"approvals_reviewer": "auto_review"}},
        response(type="function_call", name="request_user_input", call_id="same", arguments=json.dumps(
            {"questions": [{"header": "Release", "question": "Which one?", "options": ["private"]}]})),
        *(response(type=t, call_id="same", output="private")
          for t in ("function_call_output", "custom_tool_call_output")),
        response(type="message", text="Jarvis line:\ncontinued"),
        response(type="message", text="Jarv\u0131s line: special case"),
        response(type="message", text="Jarvis line: before\nJarvis line: after"),
        response(type="message", text="Jarvis line: " + "long " * 1000),
    ]
    for event in events:
        raw = json.dumps(event, ensure_ascii=False).encode()
        def dispatch(engine):
            monkeypatch.setattr(native_core, "library", lambda: engine)
            calls.clear()
            watcher.process_line(raw, "test")
            return calls.copy()
        assert dispatch(lib) == dispatch(None), event


def test_native_projection_omits_unselected_content(lib, monkeypatch):
    from jarvis_line.native_transcript import project

    monkeypatch.setattr(native_core, "library", lambda: lib)
    for event, selected in [
        (response(type="message", text="private\nJarvis line: Ready.\nprivate"), "Ready."),
        (response(type="message", text="private"), None),
    ]:
        assert project(json.dumps(event), watcher.MAX_TRANSCRIPT_RECORD_BYTES) == {
            "phase": "final", "line": selected}
    assert project(json.dumps(response(role="user", text="Jarvis line: private")),
                   watcher.MAX_TRANSCRIPT_RECORD_BYTES) == {}
    assert project(json.dumps(response(type="function_call_output", call_id="abc", output="private")),
                   watcher.MAX_TRANSCRIPT_RECORD_BYTES) == response(type="function_call_output", call_id="abc")


def test_abi_rejects_oversized_and_null_buffers(lib):
    from jarvis_line.native_transcript import _function

    call = _function(lib)
    out = ctypes.create_string_buffer(16)
    raw = json.dumps(response(text="Jarvis line: here")).encode()
    assert call(raw.ljust(watcher.MAX_TRANSCRIPT_RECORD_BYTES + 1), watcher.MAX_TRANSCRIPT_RECORD_BYTES + 1,
                out, len(out)) == 0
    assert call(None, 1, out, len(out)) == 0
    assert call(raw, len(raw), None, 0) == 0
    assert call(raw, len(raw), out, 1) == -1
