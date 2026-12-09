"""Project a UTF-8 transcript record without copying message bodies out of Rust."""
import ctypes
from functools import lru_cache
import json
import re

from jarvis_line import native_core


@lru_cache(maxsize=1)
def _function(lib):
    fn = lib.jarvis_transcript_v1
    fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_char), ctypes.c_size_t]
    fn.restype = ctypes.c_ssize_t
    return fn


def project(raw, limit):
    """None: use Python; {}: ignore; otherwise a status line or control event."""
    if not isinstance(raw, (bytes, str)) or len(raw) > limit:
        return {}
    if isinstance(raw, str):
        try:
            raw = raw.encode("utf-8")
        except UnicodeError:
            return {}
        if len(raw) > limit:
            return {}
    lib = native_core.library()
    if lib is None:
        return None
    out = ctypes.create_string_buffer(4096)
    size = _function(lib)(raw, len(raw), out, len(out))
    if size == -1:
        return None
    if not 0 < size <= len(out):
        return {}
    return json.loads(out[:size])


def python_event(raw):
    try:
        text = raw.decode(json.detect_encoding(raw)) if isinstance(raw, bytes) else raw
        event = json.loads(text)
        # CPython accepts unpaired surrogate escapes; these cannot reach speech/storage.
        if re.search(r"\\u[dD][89a-fA-F]", text):
            json.dumps(event, ensure_ascii=False).encode("utf-8")
        return event if isinstance(event, dict) else {}
    except (ValueError, RecursionError):
        return {}
