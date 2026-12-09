"""Metadata-only session discovery for the watcher and standalone Python."""

import ctypes
import os
import re
import stat
from pathlib import Path

_MAX_ENTRIES = 100_000
_MAX_DEPTH = 32
_VISIT = ctypes.CFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_size_t,
                          ctypes.c_double, ctypes.c_bool)


def _python_scan(root, ids, cutoff, visit):
    remaining = _MAX_ENTRIES

    def walk(directory, depth):
        nonlocal remaining
        try:
            info = os.stat(directory, follow_symlinks=False)
            if not stat.S_ISDIR(info.st_mode) or (
                getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            ):
                return
            with os.scandir(directory) as entries:
                while remaining:
                    entry = next(entries, None)
                    if entry is None:
                        break
                    remaining -= 1
                    try:
                        if entry.is_dir(follow_symlinks=False):
                            if remaining and depth < _MAX_DEPTH:
                                walk(entry.path, depth + 1)
                            continue
                        name = os.path.normcase(entry.name)
                        if not name.endswith(".jsonl"):
                            continue
                        stem = name[:-6]
                        active = any(key in stem for key in ids)
                        if not active and cutoff == float("inf"):
                            continue
                        info = entry.stat()
                        if stat.S_ISREG(info.st_mode) and (active or info.st_mtime >= cutoff):
                            visit(Path(entry.path), info.st_mtime, active)
                    except OSError:
                        continue
        except OSError:
            pass

    walk(root, 0)


def _native_scan(scan, root, ids, cutoff, visit):
    windows = os.name == "nt"
    wire_root = str(root).encode("utf-16-le", "surrogatepass") if windows else os.fsencode(root)
    errors = []

    @_VISIT
    def accept(data, size, modified, active):
        try:
            raw = ctypes.string_at(data, size)
            path = raw.decode("utf-16-le", "surrogatepass") if windows else os.fsdecode(raw)
            visit(Path(path), modified, active)
            return True
        except BaseException as exc:
            # ctypes otherwise swallows callback exceptions and returns an undefined value.
            errors.append(exc)
            return False

    scan.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_double,
                     ctypes.c_size_t, ctypes.c_uint, _VISIT]
    scan.restype = None
    scan(wire_root, len(wire_root), b"\n".join(key.encode("ascii") for key in ids),
         cutoff, _MAX_ENTRIES, _MAX_DEPTH, accept)
    if errors:
        raise errors[0]


def candidates(root: Path, thread_ids: list[str], cutoff: float | None) -> list[Path]:
    from jarvis_line.native_core import library

    ids = {os.path.normcase(re.sub(r"[^A-Za-z0-9-]", "", value)) for value in thread_ids}
    ids.discard("")
    if cutoff is None:
        if not ids:
            return []
        cutoff = float("inf")
    try:
        base = root.resolve(strict=True)
    except (OSError, RuntimeError):
        return []
    ranks = {}

    def visit(path, modified, active):
        try:
            key = path.resolve(strict=True)
        except (OSError, RuntimeError):
            return
        if key.is_relative_to(base):
            rank = (not active, -modified, path)
            if key not in ranks or rank < ranks[key]:
                ranks[key] = rank

    scan = getattr(library(), "jarvis_line_discover_sessions_v1", None)
    if scan is None:
        _python_scan(root, ids, cutoff, visit)
    else:
        _native_scan(scan, root, ids, cutoff, visit)
    return [path for _, _, path in sorted(ranks.values())]
