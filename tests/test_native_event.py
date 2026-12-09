import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys

import pytest

from jarvis_line import events, native_core


DEBUG = Path(__file__).resolve().parents[1] / "native/target/debug"
EVENT = {"version": 1, "source": " Private Adapter ", "session_id": " private-id ",
         "phase": "Final Answer", "line": " private\nline ", "text": "private body"}


def artifact(name):
    path = DEBUG / name
    if not path.is_file():
        if os.getenv("JARVIS_TEST_REQUIRE_NATIVE") == "1":
            pytest.fail(f"missing native test artifact: {name}")
        pytest.skip(f"native build not available: {name}")
    return path


@pytest.fixture(scope="module")
def lib():
    name = {"darwin": "libjarvis_line_native.dylib", "win32": "jarvis_line_native.dll"}.get(
        sys.platform, "libjarvis_line_native.so")
    return ctypes.CDLL(str(artifact(name)))


def test_normalizer_used_for_common_fields(lib, monkeypatch):
    monkeypatch.setattr(native_core, "library", lambda: lib)
    monkeypatch.setattr(events, "_phase", lambda _: pytest.fail("unexpected Python fallback"))
    event = events.SpeechEvent.from_mapping({**EVENT, "unrelated": object()})
    assert event == events.SpeechEvent(1, "private-adapter", "private-id", "final",
                                       "private line", "private body")


def test_native_python_parity(lib, monkeypatch):
    def outcome(value, engine):
        monkeypatch.setattr(native_core, "library", lambda: engine)
        try:
            return events.SpeechEvent.from_mapping(value)
        except ValueError as exc:
            return str(exc)

    variants = [
        {}, {"source": " \u212a--HELLO::A  \u0130 "}, {"source": "--__internal"},
        {"phase": "attention", "attention_type": "Permission-Request"},
        {"phase": "attention", "attention_type": "Input Required"}, {"phase": "attention"},
        {"phase": "not-a-phase"}, {"attention_type": "bad"}, {"text": None},
        {"line": "a\x1c\x85\u2003b"}, {"session_id": "a\x00b"}, {"source": "!!!"},
        {"source": "x" * 129}, {"session_id": "\u65e5" * 128}, {"line": "\U0001f600" * 4096},
        {"line": "\u65e5" * 4097}, {"text": "x" * 16385}, {"line": " " * 70_000 + "ok"},
        {"version": True, "source": 99, "line": ["legacy"]}, {"version": "1"},
        {"version": 2}, {"version": "invalid"}, {"session_id": 7}, {"line": "\ud800"},
    ]
    values = [{**EVENT, **variant} for variant in variants]
    values.extend({k: v for k, v in EVENT.items() if k != key} for key in EVENT)
    values.extend({**EVENT, "phase": alias} for alias in events.PHASE_ALIASES)
    for value in values:
        assert outcome(value, lib) == outcome(value, None)


def check(raw):
    return subprocess.run([artifact("jarvis-line"), "check-event", "--stdin"],
                          input=raw, capture_output=True, timeout=5)


def test_check_stdin_bounded_private_receipt():
    raw = json.dumps({**EVENT, "phase": "Attention", "attention_type": "Input-Required"}).encode()
    result = check(raw.ljust(65536))
    assert result.returncode == 0 and not result.stderr
    assert json.loads(result.stdout) == {"ok": True, "version": 1, "phase": "attention",
                                         "attention_type": "input_required"}
    for bad in (raw.ljust(65537), raw + b"private", b"\xff", b"[]", b"{" * 2000,
                json.dumps({k: v for k, v in EVENT.items() if k != "version"}).encode(),
                *(json.dumps({**EVENT, **v}).encode() for v in (
                    {"line": ["private"]}, {"text": False}, {"version": True},
                    {"version": "private"}, {"phase": "private"}, {"session_id": []}))):
        result = check(bad)
        assert result.returncode == 2 and not result.stdout
        assert b"private" not in result.stderr.lower()
        assert json.loads(result.stderr)["ok"] is False
