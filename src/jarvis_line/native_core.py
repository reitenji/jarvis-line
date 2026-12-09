"""Load the companion library only from the installed application runtime."""
import ctypes
from functools import lru_cache
from pathlib import Path
import sys


@lru_cache(maxsize=1)
def library():
    prefix = Path(sys.prefix)
    if sys.platform != "darwin" or not (prefix / ".jarvis-line-bundled").is_file():
        return None
    # No PATH, user config or environment-based library search.
    lib = ctypes.CDLL(str(prefix / "lib" / "libjarvis_line_native.dylib"))
    version = lib.jarvis_line_abi_version
    version.argtypes = []
    version.restype = ctypes.c_uint32
    if version() != 1:
        raise RuntimeError("Incompatible Jarvis Line native runtime; reinstall the application")
    return lib


def resident_mb(pid):
    if not 0 < pid <= 2**31 - 1:
        return None
    lib = library()
    if lib is None:
        return None
    fn = lib.jarvis_resident_bytes_v1
    fn.argtypes = [ctypes.c_int32]
    fn.restype = ctypes.c_uint64
    size = fn(pid)
    return size / (1024 * 1024) if size else None
