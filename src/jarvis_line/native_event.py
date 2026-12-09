"""Normalize ordinary v1 mappings in process; leave Python coercions to the caller."""
import ctypes
from functools import lru_cache
import json

from jarvis_line import native_core


@lru_cache(maxsize=1)
def _function(lib):
    fn = lib.jarvis_event_v1
    fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_char), ctypes.c_size_t]
    fn.restype = ctypes.c_ssize_t
    return fn


def normalize(value):
    if type(value) is not dict:
        return None
    lib = native_core.library()
    if lib is None:
        return None
    version = value.get("version", 1)
    if type(version) is not int or version != 1:
        return None
    fields = {"version": 1}
    for key in ("source", "session_id", "phase", "line", "text", "attention_type"):
        field = value.get(key)
        if field is not None and (type(field) is not str or len(field) > 65536):
            return None
        fields[key] = field
    try:
        data = json.dumps(fields, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    except UnicodeEncodeError:
        return None
    if len(data) > 65536:
        return None  # In-process mappings have field limits, not the CLI wire limit.
    out = ctypes.create_string_buffer(32768)  # Fits even 4096 JSON-escaped control characters.
    size = _function(lib)(data, len(data), out, len(out))
    if not 0 < size <= len(out):
        return None
    normalized = json.loads(out[:size])
    if "error" in normalized:
        raise ValueError(normalized["error"])
    normalized["text"] = fields["text"] or ""
    return normalized
