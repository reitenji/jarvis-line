"""macOS app voice storage. No deletion destination is taken from config."""
from __future__ import annotations

import json
import os
import re
import stat
import subprocess
import sys
import time
from contextlib import ExitStack, contextmanager
from pathlib import Path

from jarvis_line import piper_backend, runtime, storage


LABELS = {"kokoro": "Kokoro", "piper": "Piper"}
MARKER = ".jarvis-line-owned"


def voice_path(voice: str) -> Path:
    return Path.home() / "Library/Application Support/Jarvis Line/Voices" / LABELS[voice]


def kokoro_models() -> tuple[Path, Path]:
    root = voice_path("kokoro") / "models"
    return root / "kokoro-v1.0.onnx", root / "voices-v1.0.bin"


def uses_managed_kokoro(config) -> bool:
    model, voices = kokoro_models()
    return config.get("model_path") == str(model) or config.get("voices_path") == str(voices)


def _identity(fd: int, label: str) -> bytes:
    st = os.fstat(fd)
    return f"jarvis-line:1:{label}:{st.st_dev}:{st.st_ino}\n".encode()


def _mark(fd: int, name: str) -> None:
    marker = os.open(MARKER, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=fd)
    with os.fdopen(marker, "wb") as stream:
        stream.write(_identity(fd, name))


def _marked(fd: int, name: str) -> bool:
    try:
        marker = os.open(MARKER, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
    except FileNotFoundError:
        return False
    try:
        st = os.fstat(marker)
        return (stat.S_ISREG(st.st_mode) and st.st_uid == os.getuid() and st.st_nlink == 1
                and os.read(marker, 256) == _identity(fd, name))
    finally:
        os.close(marker)


@contextmanager
def _directory(voice: str, *, create=False):
    path = voice_path(voice)
    flags = os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW
    with ExitStack() as stack:
        fd = os.open(Path.home(), flags)
        stack.callback(os.close, fd)
        for name in path.relative_to(Path.home()).parts:
            parent = fd
            created = False
            if create:
                try:
                    os.mkdir(name, 0o700, dir_fd=parent)
                    created = True
                except FileExistsError:
                    pass
            fd = os.open(name, flags, dir_fd=parent)
            stack.callback(os.close, fd)
            if name in ("Voices", path.name) and created:
                _mark(fd, name)
            if name == "Voices":
                voices_parent = parent
        if not _marked(fd, path.name):
            raise ValueError(f"{path.name} folder has no matching ownership marker; left untouched.")
        yield fd, parent, voices_parent


def _check_contents(fd: int, voice: str, *, create=False) -> None:
    from jarvis_line import kokoro_assets

    if set(os.listdir(fd)) - {MARKER, "models", "venv"}:
        raise ValueError("Unexpected items in the voice folder; move them before removal.")
    for name in ("models", "venv"):
        created = False
        if create:
            try:
                os.mkdir(name, 0o700, dir_fd=fd)
                created = True
            except FileExistsError:
                pass
        try:
            child = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
        except FileNotFoundError:
            continue
        try:
            label = f"{voice}/{name}"
            if created:
                _mark(child, label)
            elif not _marked(child, label):
                raise ValueError(f"Unmarked {name} folder; left untouched.")
            if name == "models":
                specs = kokoro_assets.OFFICIAL_ASSETS.values() if voice == "kokoro" else piper_backend.ASSETS
                assets = {spec.name for spec in specs}
                for item in set(os.listdir(child)) - {MARKER}:
                    st = os.stat(item, dir_fd=child, follow_symlinks=False)
                    if (not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or
                            (item not in assets and not any(item.startswith(a + ".part-") for a in assets))):
                        raise ValueError("Unexpected or linked model file; move it before removal.")
        finally:
            os.close(child)


def prepare_voice(voice: str) -> Path:
    if runtime.bundled() and storage.SUPPORT == voice_path(voice).parent.parent:
        storage.prepare_app_support()
    with _directory(voice, create=True) as (fd, _, _):
        _check_contents(fd, voice, create=True)
    return voice_path(voice)


def _remove_child(parent: int, name: str, device: int, *, label=None) -> None:
    st = os.stat(name, dir_fd=parent, follow_symlinks=False)
    if not stat.S_ISDIR(st.st_mode):
        if label:
            raise ValueError(f"Replaced {name} directory; stopping removal.")
        os.unlink(name, dir_fd=parent)
        return
    fd = os.open(name, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW, dir_fd=parent)
    try:
        if (not os.path.samestat(st, os.fstat(fd)) or st.st_dev != device
                or (label and not _marked(fd, label))):
            raise ValueError("Voice directory changed or contains a mount; stopping removal.")
        for child in sorted(os.listdir(fd), key=lambda item: item == MARKER):
            _remove_child(fd, child, device)
        if not os.path.samestat(st, os.stat(name, dir_fd=parent, follow_symlinks=False)):
            raise ValueError("Voice directory changed during removal.")
        os.rmdir(name, dir_fd=parent)
    finally:
        os.close(fd)


def remove_voice(voice: str) -> None:
    with _directory(voice) as (fd, parent, grandparent):
        _check_contents(fd, voice)
        entries = set(os.listdir(fd)) - {MARKER}
        for name in sorted(entries):
            _remove_child(fd, name, os.fstat(fd).st_dev, label=f"{voice}/{name}")
        if not os.path.samestat(os.fstat(fd), os.stat(LABELS[voice], dir_fd=parent, follow_symlinks=False)):
            raise ValueError("Voice folder changed during removal.")
        os.unlink(MARKER, dir_fd=fd)
        os.rmdir(LABELS[voice], dir_fd=parent)
        if set(os.listdir(parent)) == {MARKER} and _marked(parent, "Voices"):
            os.unlink(MARKER, dir_fd=parent)
            os.rmdir("Voices", dir_fd=grandparent)


def voice_info(voice: str, config: dict) -> dict:
    row = dict(id=voice, label=LABELS[voice], path=str(voice_path(voice)),
               installed=False, removable=False, detail="No app-managed installation.")
    try:
        with _directory(voice) as (fd, _, _):
            row["installed"] = True  # Includes interrupted installations.
            _check_contents(fd, voice)
            root = str(voice_path(voice))
            custom = json.dumps([config.get(key) for key in ("command", "command_env", "command_cwd")],
                                ensure_ascii=False)
            if config.get("tts") == "command" and any(path + "/" in custom for path in (
                    root, "~/" + str(voice_path(voice).relative_to(Path.home())))):
                row["detail"] = "The active custom command references this voice. Change it before removal."
            elif config.get("tts", "kokoro") == voice and (
                uses_managed_kokoro(config) if voice == "kokoro" else piper_backend.uses_managed(config)
            ):
                row["detail"] = "Switch to System before removing this active voice."
            else:
                row.update(removable=True, detail="App-managed voice files.")
    except FileNotFoundError:
        pass
    except (ValueError, OSError) as exc:
        row["detail"] = f"Folder left untouched: {exc}"
    return row


def require_bundle() -> None:
    prefix = Path(sys.prefix)
    app = prefix.parent.parent.parent
    if (sys.platform != "darwin" or not runtime.bundled() or app.suffix != ".app"
            or prefix != app / "Contents/Resources/runtime"):
        raise ValueError("Run Uninstall from the signed macOS app.")
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "-R",
                    '=identifier "dev.jarvisline.manager"', str(app)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)


def check_idle(voice: str | None) -> None:
    roots = (voice_path(voice),) if voice else tuple(voice_path(v) for v in LABELS)
    if any(str(root) + "/" in command for command in _processes().values() for root in roots):
        raise ValueError("An app-managed voice is in use. Wait for playback or installation to finish and retry.")


def _processes() -> dict[int, str]:
    lines = subprocess.check_output(["/bin/ps", "-U", str(os.getuid()), "-ww",
                                     "-o", "pid=,command="], text=True, timeout=5)
    return {int(pid): command.strip() for line in lines.splitlines()
            for pid, _, command in [line.strip().partition(" ")]
            if pid.isdigit() and int(pid) != os.getpid()}


def _read_regular(path: Path) -> bytes | None:
    home = Path.home()
    if not path.is_relative_to(home) or any(p.is_symlink() for p in path.parents if p.is_relative_to(home)):
        raise ValueError(f"Refusing redirected {path.name}.")
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return None
    with os.fdopen(fd, "rb") as stream:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_uid != os.getuid():
            raise ValueError(f"Refusing unowned or linked {path.name}.")
        return stream.read()


def _retire_runtime(cli) -> None:
    # A worker acknowledges retirement by releasing its own instance record.
    if _read_regular(cli.STATE_PATH) is None:
        return
    _read_regular(cli.RUNTIME_LOCK_PATH)
    deadline = time.monotonic() + 8
    while True:
        processes = _processes()
        with cli.audio_worker.file_lock(cli.RUNTIME_LOCK_PATH):
            state = json.loads(_read_regular(cli.STATE_PATH) or b"{}")
            if not isinstance(state, dict):
                raise ValueError("Cannot verify runtime state.")
            changed = pending = False
            for key, entry in (("__watcher__", f"{cli.WATCHER_PATH} --watch-sessions"),
                               ("__audio_worker__", str(cli.WORKER_PATH))):
                record = state.get(key)
                if not isinstance(record, dict):
                    continue
                command = processes.get(record.get("pid"), "")
                interpreters = (Path(sys.prefix) / "bin/python3",
                                voice_path("kokoro") / "venv/bin/python", cli.KOKORO_PY)
                native_worker = (key == "__audio_worker__" and record.get("mode") == "audio"
                                 and command == f"{Path(sys.prefix) / 'bin/jarvis-line'} audio-worker")
                if not native_worker and not any(command == f"{py} -I -B {entry}" for py in interpreters):
                    if str(cli.PACKAGE_DIR) + "/" in command:
                        raise ValueError("Unrecognized app runtime. Stop it and retry.")
                    continue
                if not re.fullmatch("[a-f0-9]{32}", str(record.get("instance", ""))):
                    raise ValueError("Pre-upgrade app runtime is still active. Stop it and retry.")
                pending = True
                if not record.get("retiring"):
                    record["retiring"] = changed = True
            if changed:
                cli.audio_worker.save_json_unlocked(cli.STATE_PATH, state)
        if not pending:
            return
        if time.monotonic() >= deadline:
            raise ValueError("App runtime is finishing its current job. Retry Uninstall after it exits.")
        time.sleep(0.15)


def _disconnect(cli) -> int:
    original = _read_regular(cli.HOOKS_JSON)
    if original is None:
        return 0
    hooks = json.loads(original)
    if not isinstance(hooks, dict) or not isinstance(hooks.get("hooks", {}), dict):
        raise ValueError("Cannot verify Codex hooks; file left unchanged.")
    events = hooks.get("hooks", {})
    removed = 0
    for event in ("SessionStart", "PermissionRequest"):
        entries = events.get(event)
        if not isinstance(entries, list):
            continue
        for group in entries[:]:
            if (not isinstance(group, dict) or group.get("matcher", "") != ""
                    or not isinstance(group.get("hooks"), list)):
                continue
            for hook in group["hooks"][:]:
                if cli._owns_codex_hook(hook, event):
                    group["hooks"].remove(hook)
                    removed += 1
                    if not group["hooks"] and not group.keys() - {"hooks", "matcher"}:
                        entries.remove(group)
                        if not entries:
                            del events[event]
    if removed:
        if _read_regular(cli.HOOKS_JSON) != original:
            raise ValueError("Codex hooks changed during removal. Retry.")
        cli.save_json(cli.HOOKS_JSON, hooks)
    return removed


def register(sub) -> None:
    voice = sub.add_parser("voice", help="Inspect and remove macOS app-managed voices.")
    commands = voice.add_subparsers(dest="voice_action", required=True)
    for action in ("list", "uninstall", "uninstall-app"):
        cmd = commands.add_parser(action)
        cmd.add_argument("--json", action="store_true", dest="json_output")
        if action != "list":
            cmd.add_argument("--yes", action="store_true")
        if action == "uninstall":
            cmd.add_argument("voice_id", choices=LABELS)
        if action == "uninstall-app":
            cmd.add_argument("--keep-voices", action="store_true")
        cmd.set_defaults(func=voice_command)


def voice_command(args) -> int:
    from jarvis_line import cli, storage

    completed = []
    result = {"version": 1, "ok": True}
    try:
        if sys.platform != "darwin":
            raise ValueError("Managed voices are only available on macOS.")
        if args.voice_action != "list" and not args.yes:
            raise ValueError("Confirmation required: pass --yes.")
        config = cli.load_effective_config({})
        if args.voice_action == "list":
            result["models"] = [voice_info(v, config) for v in LABELS]
        elif args.voice_action == "uninstall":
            info = voice_info(args.voice_id, config)
            if not info["removable"]:
                raise ValueError(info["detail"])
            check_idle(args.voice_id)
            if cli.load_effective_config({}) != config:
                raise ValueError("Voice selection changed. Retry.")
            remove_voice(args.voice_id)
            completed.append(f"Removed {info['label']}.")
        else:
            require_bundle()
            count = _disconnect(cli)
            completed.append(f"Disconnected {count} app hooks.")
            _retire_runtime(cli)
            if not args.keep_voices:
                check_idle(None)
                for voice in LABELS:
                    info = voice_info(voice, config)
                    if not info["installed"]:
                        if os.path.lexists(voice_path(voice)):
                            completed.append(f"{info['label']}: {info['detail']}")
                        continue
                    if not info["removable"]:
                        model, voices = kokoro_models()
                        current = (piper_backend.uses_managed(config) if voice == "piper" else
                                   (config.get("model_path"), config.get("voices_path")) == (str(model), str(voices)))
                        if not (config.get("tts", "kokoro") == voice and current
                                and voice_info(voice, {"tts": "system"})["removable"]):
                            raise ValueError(info["detail"])
                        if cli.load_effective_config({}) != config:
                            raise ValueError("Voice selection changed. Retry.")
                        config = {**config, "tts": "system"}
                        cli.save_json(cli.CONFIG_PATH, config)
                        completed.append("Switched to System.")
                    if cli.load_effective_config({}) != config:
                        raise ValueError("Voice selection changed. Retry.")
                    remove_voice(voice)
                    completed.append(f"Removed {info['label']}.")
            removed = storage.cleanup_owned_installation(keep_config=args.keep_voices)
            completed.extend(f"Removed {name}." for name in removed)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        result["ok"] = False
        completed.append(str(exc))
    result["detail"] = " ".join(completed)
    if args.json_output or args.voice_action == "list":
        print(json.dumps(result))
    else:
        print(result["detail"])
    return 0 if result["ok"] else 1
