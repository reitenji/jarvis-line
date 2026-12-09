import ctypes
import os
from pathlib import Path
import shutil
import subprocess
import sys

import pytest

from jarvis_line import native_core, native_discovery, watcher


@pytest.fixture(scope="session")
def discovery_lib(tmp_path_factory):
    # Exercise the actual ABI without installing a package or changing the bundle.
    rustc = shutil.which("rustc")
    if rustc is None:
        pytest.skip("rustc required for native discovery differential tests")
    source = Path(__file__).resolve().parents[1] / "native/src/discovery.rs"
    suffix = ".dll" if os.name == "nt" else ".dylib" if sys.platform == "darwin" else ".so"
    lib = tmp_path_factory.mktemp("discovery") / ("discovery" + suffix)
    subprocess.run([rustc, "--edition=2021", "--crate-type=cdylib", str(source), "-o", str(lib)],
                   check=True)
    return ctypes.CDLL(str(lib))


def link(path, target, directory=False):
    try:
        path.symlink_to(target, target_is_directory=directory)
    except OSError as exc:
        pytest.skip(f"symlink creation unavailable: {exc}")


def test_watcher_fallback_skips_nonfiles_and_broken_links(tmp_path, monkeypatch):
    monkeypatch.setattr(native_core, "library", lambda: None)
    monkeypatch.setattr(watcher, "SESSIONS_ROOT", tmp_path)
    (tmp_path / "thread-directory.jsonl").mkdir()
    link(tmp_path / "thread-dangling.jsonl", tmp_path / "gone")
    assert watcher.session_candidates_for_thread_ids(["thread"]) == []


def test_native_matches_fallback_in_real_watcher(tmp_path, monkeypatch, discovery_lib):
    root = tmp_path / "sessions"
    day = root / "2026" / "12" / "08"
    day.mkdir(parents=True)
    monkeypatch.setattr(watcher, "SESSIONS_ROOT", root)
    monkeypatch.setattr(watcher, "active_thread_ids", lambda: ["a/lpha", "beta", "[]", "alpha"])
    monkeypatch.setattr(watcher.time, "time", lambda: 2_000_000)
    cutoff = 2_000_000 - watcher.SESSION_SCAN_WINDOW_SECONDS
    names = ["beta-old.jsonl", "alpha-new.jsonl", "future.jsonl", "boundary.jsonl",
             "too-old.jsonl", "alpha-other.txt", ".jsonl"]
    paths = [day / name for name in names]
    for path, mtime in zip(paths, [cutoff - 20, cutoff + 1, 2_000_100, cutoff,
                                   cutoff - 1, cutoff, cutoff + 2]):
        path.touch()
        os.utime(path, (mtime, mtime))
    (day / "alpha-directory.jsonl").mkdir()
    expected = [paths[i] for i in (1, 0, 2, 6, 3)]
    for lib in (None, discovery_lib):
        monkeypatch.setattr(native_core, "library", lambda: lib)
        if lib is not None:
            monkeypatch.setattr(native_discovery, "_python_scan",
                                lambda *args: pytest.fail("native scan fell back"))
        assert watcher.current_session_candidates() == expected
        assert watcher.session_candidates_for_thread_ids(["a/lpha", "beta"]) == expected[:2]
        assert watcher.session_candidates_for_thread_ids([".jsonl", "[]"]) == []


def test_links_and_disappearing_entries(tmp_path, monkeypatch, discovery_lib):
    root = tmp_path / "sessions"
    root.mkdir()
    target = root / "real.jsonl"
    target.touch()
    alias = root / "active-alias.jsonl"
    link(alias, target)
    link(root / "loop", root, directory=True)
    link(tmp_path / "alias-root", root, directory=True)
    link(root / "broken.jsonl", root / "gone")
    outside = tmp_path / "outside.jsonl"
    outside.touch()
    link(root / "outside-link.jsonl", outside)
    if hasattr(os, "mkfifo"):
        os.mkfifo(root / "active-pipe.jsonl")
    for lib in (None, discovery_lib):
        monkeypatch.setattr(native_core, "library", lambda: lib)
        assert native_discovery.candidates(root, ["active"], 0) == [alias]
        assert native_discovery.candidates(root / "missing", [], 0) == []
        assert native_discovery.candidates(tmp_path / "alias-root", [], 0) == []
        target.unlink()
        assert native_discovery.candidates(root, ["active"], 0) == []
        target.touch()


def test_removal_during_scan_and_native_path_roundtrip(tmp_path, monkeypatch, discovery_lib):
    root = tmp_path / "s\u00e9ances"
    root.mkdir()
    # Include non-BMP characters and a line separator; paths are not line-delimited.
    keep = root / "active-\U0001d11e\u2028.jsonl"
    keep.touch()
    removed = root / "active-drop.jsonl"
    resolve = Path.resolve

    def remove_before_resolve(path, *args, **kwargs):
        if path == removed:
            path.unlink()
        return resolve(path, *args, **kwargs)

    monkeypatch.setattr(Path, "resolve", remove_before_resolve)
    for lib in (None, discovery_lib):
        removed.touch()
        monkeypatch.setattr(native_core, "library", lambda: lib)
        assert native_discovery.candidates(root, ["active"], None) == [keep]
        assert not removed.exists()


def test_both_backends_respect_visit_and_depth_limits(tmp_path, monkeypatch, discovery_lib):
    day = tmp_path / "day"
    day.mkdir()
    session = day / "one.jsonl"
    session.touch()
    for lib in (None, discovery_lib):
        monkeypatch.setattr(native_core, "library", lambda: lib)
        for budget, depth, expected in [(1, 8, []), (8, 0, []), (2, 1, [session])]:
            monkeypatch.setattr(native_discovery, "_MAX_ENTRIES", budget)
            monkeypatch.setattr(native_discovery, "_MAX_DEPTH", depth)
            assert native_discovery.candidates(tmp_path, [], 0) == expected
