"""Bridge the existing, locked queue store to the native decision function."""
import ctypes as c
from functools import lru_cache

from jarvis_line import native_core


class _Job(c.Structure):
    _fields_ = [("enqueued", c.c_int64), ("expires", c.c_int64),
                ("priority", c.c_uint8), ("same_session", c.c_uint8),
                ("same_message", c.c_uint8), ("same_attention", c.c_uint8)]


@lru_cache(maxsize=1)
def _function(lib):
    fn = lib.jarvis_queue_v1
    fn.argtypes = [c.POINTER(_Job), c.c_size_t, c.c_uint8, c.c_int64, c.c_uint8,
                   c.c_int64, c.c_size_t, c.POINTER(c.c_size_t), c.POINTER(c.c_size_t)]
    fn.restype = c.c_ssize_t
    return fn


def decide(jobs, priority, *, new=None, last="", now=None, stale=0, limit=0):
    lib = native_core.library()
    if lib is None or len(jobs) + (new is not None) > 4096:
        return None
    values = [*jobs, new] if new is not None else jobs
    if not values:
        return [], None
    rows = (_Job * len(values))()
    is_dequeue = new is None
    for i, job in enumerate(values):
        ts = int(job.get("enqueued_ts_ms") or 0)
        expiry = int(job.get("expires_ts_ms") or 0)
        if not (-(1 << 63) <= ts < 1 << 63 and -(1 << 63) <= expiry < 1 << 63):
            return None  # The Python schema historically accepted unbounded integers.
        session = job.get("session_key")
        rows[i] = _Job(ts, expiry, priority(job.get("phase")),
                       str(session or "") == last if is_dequeue else session == new.get("session_key"),
                       not is_dequeue and job.get("message_id") == new.get("message_id"),
                       not is_dequeue and str(job.get("attention_type") or "") == str(new.get("attention_type") or ""))
    if any(not -(1 << 63) <= v < 1 << 63 for v in (now or 0, stale)):
        return None
    indices = (c.c_size_t * len(values))()
    winner = c.c_size_t()
    count = _function(lib)(rows, len(rows), is_dequeue, now or 0, now is not None,
                           stale, max(0, min(limit, len(values))), indices, c.byref(winner))
    if not 0 <= count <= len(values):
        raise RuntimeError("Native queue rejected the scheduling request")
    picked = None if winner.value == c.c_size_t(-1).value else dict(values[winner.value])
    return [dict(values[i]) for i in indices[:count]], picked
