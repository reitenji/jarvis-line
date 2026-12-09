"""Tail a regular binary file through the bundled library, at its logical offset."""
import ctypes
from functools import lru_cache
import io
import os
import stat

from jarvis_line import native_core


_EMIT = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_size_t)


@lru_cache(maxsize=1)
def _functions(lib):
    start = lib.jarvis_line_tail_open
    start.argtypes = [ctypes.c_int, ctypes.c_int64, ctypes.c_size_t]
    start.restype = ctypes.c_void_p
    poll = lib.jarvis_line_tail_next
    poll.argtypes = [ctypes.c_void_p, _EMIT]
    poll.restype = ctypes.c_int
    close = lib.jarvis_line_tail_close
    close.argtypes = [ctypes.c_void_p]
    close.restype = None
    return start, poll, close


def records(stream, limit):
    # Wrappers may transform bytes or implement their own notion of position.
    if type(stream) is not io.FileIO and not (
        type(stream) is io.BufferedReader and type(stream.raw) is io.FileIO
    ):
        return None
    lib = native_core.library()
    if lib is None or not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
        return None
    return _iterate(stream, limit, *_functions(lib))


def _iterate(stream, limit, start, poll, close):
    output = []

    @_EMIT
    def receive(data, size):
        try:
            output.append(ctypes.string_at(data, size))
        except BaseException as exc:
            # ctypes cannot propagate a callback exception through Rust.
            output.append(exc)

    cursor = start(stream.fileno(), stream.tell(), limit)
    if not cursor:
        raise OSError("could not open native transcript cursor")
    try:
        while True:
            status = poll(cursor, receive)
            if status < 0:
                raise OSError("native transcript read failed")
            if output:
                if isinstance(output[0], BaseException):
                    raise output.pop()
                yield output.pop()
            else:
                yield b"" if status else None
    finally:
        close(cursor)
