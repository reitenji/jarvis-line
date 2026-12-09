import ctypes
import os
from pathlib import Path
import random
import sys

import pytest

from jarvis_line import native_core, queue_policy


def test_native_matches_reference_for_mixed_sessions(monkeypatch):
    name = {"darwin": "libjarvis_line_native.dylib", "win32": "jarvis_line_native.dll"}.get(
        sys.platform, "libjarvis_line_native.so")
    path = Path(__file__).resolve().parents[1] / "native/target/debug" / name
    if not path.is_file():
        if os.getenv("JARVIS_TEST_REQUIRE_NATIVE") == "1":
            pytest.fail(f"build the native library before running parity tests: {name}")
        pytest.skip("Rust build not available")
    lib = ctypes.CDLL(str(path))
    randomizer = random.Random(747)
    for _ in range(400):
        def job():
            return dict(session_key=randomizer.choice(["a","b","c"]), message_id=str(randomizer.randrange(7)),
                        enqueued_ts_ms=randomizer.randrange(8), expires_ts_ms=randomizer.choice([0, 3, 6]),
                        phase=randomizer.choice(["final", "final_answer","attention","commentary","status"]),
                        attention_type=randomizer.choice(["","input_required","permission_request"]),
                        line="private text", extra={"untouched": True})
        jobs = [job() for _ in range(randomizer.randrange(12))]
        new = job()
        limit, stale = randomizer.randrange(6), randomizer.randrange(3)
        now = randomizer.choice([None, 0, 2, 7])
        last = randomizer.choice(["", "a", "b", "c"])
        def exercise():
            return (queue_policy.schedule_job(jobs, new, limit, stale),
                    queue_policy.dequeue_next(jobs, last, now))
        monkeypatch.setattr(native_core, "library", lambda: None)
        expected = exercise()
        monkeypatch.setattr(native_core, "library", lambda: lib)
        assert exercise() == expected
