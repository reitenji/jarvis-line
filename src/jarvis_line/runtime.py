"""Interpreter selection for installed CLIs and signed app bundles."""
import sys
from pathlib import Path


def bundled() -> bool:
    return (Path(sys.prefix) / ".jarvis-line-bundled").is_file()


def python_command(python: Path | None = None) -> list[str]:
    if bundled():
        # Persist the unversioned path in hooks; a DMG upgrade can change Python.
        return [str(python or Path(sys.prefix) / "bin/python3"), "-I", "-B"]
    return [str(python or sys.executable)]
