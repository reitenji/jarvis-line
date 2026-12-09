import ctypes
import io
import os
from contextlib import ExitStack
from pathlib import Path
import shutil
import subprocess
import sys

import pytest

from jarvis_line import native_core, watcher


@pytest.fixture(scope="module")
def lib(tmp_path_factory):
    if os.name != "posix":
        pytest.skip("the bundled tail uses POSIX positioned reads")
    rustc = shutil.which("rustc")
    if rustc is None:
        pytest.skip("rustc required for native tail tests")
    source = Path(__file__).resolve().parents[1] / "native/src/tail.rs"
    path = tmp_path_factory.mktemp("native-tail") / ("tail.dylib" if sys.platform == "darwin" else "tail.so")
    subprocess.run([rustc, "--edition=2021", "--crate-type=cdylib", source, "-o", path], check=True)
    return ctypes.CDLL(str(path))


def test_buffered_recovery_cursor_is_independent(tmp_path, monkeypatch, lib):
    monkeypatch.setattr(native_core, "library", lambda: lib)
    path = tmp_path / "session.jsonl"
    path.write_bytes(b"old\npart")
    with path.open("rb") as stream, path.open("ab", buffering=0) as writer:
        assert watcher.read_recent_lines(stream) == ["old"]
        assert stream.tell() == 4
        assert stream.peek(1).startswith(b"part")
        assert os.lseek(stream.fileno(), 0, os.SEEK_CUR) == 8
        records = watcher.transcript_records(stream)
        assert next(records) == b""
        assert next(records) is None
        assert stream.tell() == 4
        writer.write(b"ial\nnext\n")
        assert next(records) == b"partial\n"
        assert next(records) == b"next\n"
        assert next(records) is None
        assert stream.tell() == 4
        records.close()


def test_interleaved_real_files_match_python(tmp_path, monkeypatch, lib):
    paths = [tmp_path / name for name in ("one", "two")]
    for path in paths:
        path.touch()
    limit = 1024 * 1024
    with ExitStack() as stack:
        writers = [stack.enter_context(p.open("ab", buffering=0)) for p in paths]
        readers = []
        for backend in (None, lib):
            monkeypatch.setattr(native_core, "library", lambda: backend)
            pair = [watcher.transcript_records(stack.enter_context(p.open("rb"))) for p in paths]
            for reader in pair:
                stack.callback(reader.close)
                assert next(reader) is None
            readers.append(pair)

        def poll(index, expected):
            for pair in readers:
                assert next(pair[index]) == expected

        encoded = '{"text":"\U0001d11e"}\n'.encode()
        writers[0].write(encoded[:-4])
        poll(0, b"")
        writers[1].write(b"x" * (limit + 1))
        poll(1, b"")
        poll(1, None)
        writers[0].write(encoded[-4:])
        poll(0, encoded)
        writers[1].write(b"x" * (limit + 5) + b"\nok\n")
        poll(1, b"")
        poll(1, b"")
        poll(1, b"ok\n")
        exact = b"A" * (limit - 1) + b"\n"
        writers[0].write(exact[:-1])
        poll(0, b"")
        poll(0, None)
        writers[0].write(b"\n" + b"B" * limit + b"\n" + exact + b"\n")
        poll(0, exact)
        poll(0, b"")
        poll(0, exact)
        poll(0, b"\n")
        poll(0, None)


def test_bytesio_fallback_in_bundle(monkeypatch, lib):
    monkeypatch.setattr(native_core, "library", lambda: lib)
    stream = io.BytesIO(b"12345678\n\xff\n")
    records = watcher.transcript_records(stream, max_bytes=8)
    assert [next(records) for _ in range(3)] == [b"", b"\xff\n", None]


def test_recovery_at_eof_and_replaced_path(tmp_path, monkeypatch, lib):
    monkeypatch.setattr(native_core, "library", lambda: lib)
    path = tmp_path / "session.jsonl"
    path.write_bytes(b"x" * (watcher.RECENT_BYTES + 1))
    with path.open("ab", buffering=0) as writer, path.open("rb") as stream:
        # Recovery cannot see the beginning of this partial record and leaves EOF.
        assert not watcher.recover_latest_recent_line(stream, "one", 0)
        assert stream.tell() == path.stat().st_size
        records = watcher.transcript_records(stream)
        assert next(records) is None
        stream.close()
        path.unlink()
        path.write_bytes(b"wrong inode\n")
        writer.write(b"tail\n")
        assert next(records) == b"tail\n"
        assert next(records) is None
        records.close()
