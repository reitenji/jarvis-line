"""Per-user settings, including non-mutating reads of older installations."""
import errno
import hashlib
import json
import os
import stat
import sys
import tempfile
from contextlib import contextmanager, nullcontext
from pathlib import Path

from jarvis_line import runtime


HOOKS = Path.home() / ".codex" / "hooks"
SUPPORT = Path.home() / "Library" / "Application Support" / "Jarvis Line"
MAC = sys.platform == "darwin"
CONFIG_PATH = SUPPORT / "config.json" if MAC else HOOKS / "jarvis_line_config.json"
PROFILES_PATH = SUPPORT / "profiles.json" if MAC else HOOKS / "jarvis_line_profiles.json"
LEGACY_CONFIG_PATH = HOOKS / "kokoro_tts_config.json"
_MANIFEST = ".app-owned-settings.json"


def config_candidates(primary=None, legacy=None):
    primary = primary or CONFIG_PATH
    legacy = legacy or LEGACY_CONFIG_PATH
    # An explicitly relocated primary uses its own siblings, never the real home.
    if primary != CONFIG_PATH and legacy == LEGACY_CONFIG_PATH:
        legacy = primary.with_name(legacy.name)
    return tuple(dict.fromkeys((primary, legacy.with_name("jarvis_line_config.json"), legacy)))


def profile_candidates(primary=None):
    primary = primary or PROFILES_PATH
    directory = HOOKS if primary == PROFILES_PATH else primary.parent
    return tuple(dict.fromkeys((primary, directory / "jarvis_line_profiles.json")))


def source(paths):
    for path in paths:
        try:
            path.lstat()
        except FileNotFoundError:
            continue
        # A dangling compatibility link means canonical settings were removed.
        if path != paths[0] and path.is_symlink() and path.readlink() == paths[0]:
            return None
        return path
    return None


def read(paths, defaults=None):
    path = source(paths)
    if path is None:
        return dict(defaults or {})
    if not path.is_file():
        raise OSError(f"Not a readable settings file: {path.name}")
    value = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise ValueError(f"{path.name} must contain a JSON object")
    return {**(defaults or {}), **value}


def _identity(path):
    info = path.lstat()
    if stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
    elif stat.S_ISDIR(info.st_mode):
        digest = "directory"
    else:
        return None
    return f"{info.st_dev}:{info.st_ino}:{digest}"


def _owned(manifest, path):
    recorded = manifest["files"].get(path.name)
    return bool(recorded and path.is_file() and not path.is_symlink() and recorded == _identity(path))


@contextmanager
def _locked_support(*, create):
    import fcntl

    for directory in (SUPPORT.parent.parent, SUPPORT.parent, SUPPORT):
        if directory.is_symlink():
            raise OSError(f"Refusing redirected settings directory: {directory}")
    created = False
    if create:
        SUPPORT.parent.mkdir(parents=True, exist_ok=True)
        try:
            SUPPORT.mkdir(mode=0o700)
        except FileExistsError:
            pass
        else:
            created = True
    fd = os.open(SUPPORT, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        if not os.path.samestat(os.fstat(fd), SUPPORT.lstat()):
            raise OSError("Settings directory changed; retry")
        marker = SUPPORT / _MANIFEST
        identity = _identity(SUPPORT)
        if os.path.lexists(marker):
            if marker.is_symlink() or not marker.is_file():
                raise OSError("Invalid app settings ownership marker")
            manifest = read((marker,))
            if manifest.get("directory") != identity or not isinstance(manifest.get("files"), dict):
                raise OSError("Unrecognized app settings ownership marker")
        else:
            manifest = {"directory": identity, "created": created and runtime.bundled(), "files": {}}
            if manifest["created"]:
                atomic_json(marker, manifest)
        yield manifest
    finally:
        os.close(fd)


def prepare_app_support():
    if MAC and runtime.bundled():
        with _locked_support(create=True):
            pass


def atomic_json(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            json.dump(data, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def _backup_previous(previous):
    original = previous.read_bytes()
    backup = previous.with_suffix(".json.migrated.bak")
    try:
        write_private_bytes(backup, original)
    except FileExistsError:
        if (backup.is_symlink() or not backup.is_file() or backup.read_bytes() != original):
            raise ValueError(f"Existing migration backup differs: {backup.name}")


def _settings_lock(primary):
    if MAC and primary in (CONFIG_PATH, PROFILES_PATH):
        return _locked_support(create=True)
    return nullcontext()


def migrate(paths, defaults, *, legacy_only=False):
    primary = paths[0]
    if legacy_only and source(paths) in (None, primary):
        return  # No directory or marker to create just to inspect profiles.
    with _settings_lock(primary) as manifest:
        current = source(paths)
        if not legacy_only or current not in (None, primary):
            _publish(paths, read(paths, defaults), current, manifest)


def save(paths, data, *, patch_defaults=None):
    with _settings_lock(paths[0]) as manifest:
        current = source(paths)
        if patch_defaults is not None:
            data = {**(patch_defaults if current is None else read(paths)), **data}
        elif manifest is not None:
            read(paths)  # Never replace an unreadable/non-object file with defaults.
        _publish(paths, data, current, manifest)


def _publish(paths, data, current, manifest):
    primary = paths[0]
    if manifest is None:
        atomic_json(primary, data)
        return
    if primary.is_symlink():
        raise OSError(f"Refusing redirected settings file: {primary.name}")
    previous = next((p for p in paths[1:] if os.path.lexists(p)), None)
    if previous is not None and previous.is_symlink() and previous.readlink() != primary:
        raise OSError(f"Cannot migrate a user-managed legacy symlink: {previous.name}")
    redirect = previous is not None and not previous.is_symlink()
    if redirect:
        if previous.parent.is_symlink() or previous.parent.parent.is_symlink() or not previous.is_file():
            raise OSError(f"Refusing redirected or non-file legacy settings: {previous.name}")
        _backup_previous(previous)
    owned = runtime.bundled() and previous is None and (current is None or _owned(manifest, primary))
    atomic_json(primary, data)
    if owned:
        manifest["files"][primary.name] = _identity(primary)
        atomic_json(SUPPORT / _MANIFEST, manifest)
    elif primary.name in manifest["files"]:
        del manifest["files"][primary.name]
        atomic_json(SUPPORT / _MANIFEST, manifest)
    if redirect:
        # Old wrappers keep opening their original path after every atomic save.
        with tempfile.TemporaryDirectory(dir=previous.parent) as directory:
            link = Path(directory) / "link"
            link.symlink_to(primary)
            os.replace(link, previous)


def backup_setup(path, backup):
    """Create the private first-setup backup without claiming existing CLI data."""
    shared = MAC and path == CONFIG_PATH
    with (_locked_support(create=False) if shared else nullcontext()) as manifest:
        write_private_bytes(backup, path.read_bytes())
        if shared and runtime.bundled() and _owned(manifest, path):
            manifest["files"][backup.name] = _identity(backup)
            atomic_json(SUPPORT / _MANIFEST, manifest)


def write_private_bytes(path, payload):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(payload)
            stream.flush()
            os.fsync(stream.fileno())
    except BaseException:
        path.unlink(missing_ok=True)
        raise


def cleanup_owned_installation(*, keep_config=False):
    """Unlink only proven app-created files; shared runtime/log paths are not ours."""
    if not MAC or not runtime.bundled() or not SUPPORT.exists():
        return []
    removed = []
    with _locked_support(create=False) as manifest:
        marker = SUPPORT / _MANIFEST
        if not marker.exists():
            return []
        for paths in (config_candidates(), profile_candidates()):
            primary = paths[0]
            # Removing a canonical file must never reactivate stale legacy data.
            if (primary == CONFIG_PATH and keep_config) or any(os.path.lexists(p) for p in paths[1:]):
                continue
            files = [primary]
            if primary == CONFIG_PATH:
                files.append(primary.with_suffix(".json.setup.bak"))
            for path in files:
                if _owned(manifest, path):
                    path.unlink()
                    removed.append(path.name)
                manifest["files"].pop(path.name, None)
        if keep_config and (manifest["files"] or (SUPPORT / "Voices").is_dir()):
            atomic_json(marker, manifest)
            return removed
        marker.unlink()
        if manifest.get("created") is True:
            try:
                SUPPORT.rmdir()
            except OSError as exc:
                if exc.errno != errno.ENOTEMPTY:
                    raise
    return removed
