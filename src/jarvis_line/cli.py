#!/usr/bin/env python3
import argparse
import contextlib
import io
import json
import os
import platform
import re
import shlex
import shutil
import stat
import subprocess
import sys
import time
import urllib.request
from datetime import datetime, timezone
from importlib.resources import files
from pathlib import Path
from typing import Any, Mapping, NamedTuple

from jarvis_line import (
    __version__,
    audio_worker,
    cleanup,
    config_contract,
    diagnostics,
    events,
    kokoro_assets,
    piper_backend,
    managed_voice,
    native_core,
    reliability,
    runtime,
    setup_flow,
    storage,
    watcher,
)
from jarvis_line.cleanup import pid_alive
from jarvis_line.watcher import read_message_cache
from jarvis_line.config_contract import (
    BACKEND_CAPABILITIES,
    CONFIG_FIELD_HELP,
    DEFAULT_COMMAND_CONFIG,
    DEFAULT_GIT_REPO,
    DEFAULT_KOKORO_CONFIG,
    DEFAULT_MACOS_CONFIG,
    DEFAULT_SYSTEM_CONFIG,
)


CODEX_HOME = Path.home() / ".codex"
JARVIS_HOME = Path.home() / ".jarvis-line"
HOOKS_DIR = CODEX_HOME / "hooks"
CONFIG_PATH = storage.CONFIG_PATH
CONFIG_PROFILES_PATH = storage.PROFILES_PATH
LEGACY_CONFIG_PATH = storage.LEGACY_CONFIG_PATH
HOOKS_JSON = CODEX_HOME / "hooks.json"
PACKAGE_DIR = Path(__file__).resolve().parent
WATCHER_PATH = PACKAGE_DIR / "watcher.py"
WORKER_PATH = PACKAGE_DIR / "audio_worker.py"
STATE_PATH = HOOKS_DIR / ".jarvis_line_state.json"
QUEUE_PATH = HOOKS_DIR / "jarvis_line_audio_queue.json"
LATEST_PATH = HOOKS_DIR / "jarvis_line_latest_messages.json"
WATCHER_LOG_PATH = HOOKS_DIR / "jarvis_line_watcher.log"
AUDIO_WORKER_LOG_PATH = HOOKS_DIR / "jarvis_line_audio_worker.log"
RUNTIME_LOCK_PATH = HOOKS_DIR / ".jarvis_line.lock"
TTS_HOME = JARVIS_HOME / "tts"
KOKORO_VENV = TTS_HOME / "kokoro-venv"
KOKORO_PY = KOKORO_VENV / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
KOKORO_MODEL = TTS_HOME / "kokoro-models" / "kokoro-v1.0.onnx"
KOKORO_VOICES = TTS_HOME / "kokoro-models" / "voices-v1.0.bin"
LANGUAGE_PROFILES = {
    "English": {
        "instruction_language": "English",
        "recommended_tts": "kokoro",
        "kokoro_lang": "en-gb",
        "note": "English Jarvis line with Kokoro English voice.",
    },
    "Turkish": {
        "instruction_language": "Turkish",
        "recommended_tts": "command",
        "kokoro_lang": None,
        "note": "Turkish is not supported by the current Kokoro ONNX language list; use command/Edge/OpenAI/custom TTS.",
    },
}

LANGUAGE_ALIASES = {
    "english": "English",
    "en": "English",
    "turkish": "Turkish",
    "tr": "Turkish",
}


def normalize_instruction_language(language: str) -> str:
    text = str(language or "English").strip()
    return LANGUAGE_ALIASES.get(text.lower(), text)


def parse_language_arg(language: str) -> str:
    text = str(language or "").strip()
    if not text:
        raise argparse.ArgumentTypeError('Use a full language name, for example "English".')
    if text.lower() in {"en", "tr", "user", "user language", "same as user"}:
        raise argparse.ArgumentTypeError('Use a full language name, for example "English", "Turkish", or "German".')
    return text


def language_display_name(language: str) -> str:
    normalized = normalize_instruction_language(language)
    return str(normalized).strip() or "English"


def load_json(path: Path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return default


def save_json(path: Path, data) -> None:
    if path == CONFIG_PATH:
        storage.save(_config_paths(), data)
    elif path == CONFIG_PROFILES_PATH:
        storage.save(storage.profile_candidates(path), data)
    else:
        storage.atomic_json(path, data)


def _config_paths():
    return storage.config_candidates(CONFIG_PATH, LEGACY_CONFIG_PATH)


def load_effective_config(default=None) -> dict[str, Any]:
    default = DEFAULT_KOKORO_CONFIG if default is None else default
    paths = _config_paths()
    active = storage.source(paths)
    if active is None:
        return dict(default)
    # Older Kokoro-only files are overlays. Full Jarvis files keep their own
    # missing-key behavior (e.g. update_source defaults to PyPI for old CLIs).
    return storage.read((active,), default if active == paths[-1] else None)


def print_check(ok: bool, label: str, detail: str = "") -> None:
    status = "OK" if ok else "WARN"
    suffix = f" - {detail}" if detail else ""
    print(f"[{status}] {label}{suffix}")


def print_next(message: str) -> None:
    print(f"Next: {message}")


def format_bytes(value: int) -> str:
    size = float(max(0, value))
    units = ("B", "KB", "MB", "GB", "TB")
    for unit in units:
        if size < 1024 or unit == units[-1]:
            if unit == "B":
                return f"{int(size)} B"
            return f"{size:.1f} {unit}"
        size /= 1024
    return "0 B"


def format_cleanup_time(timestamp: int | None) -> str:
    if timestamp is None:
        return "never"
    try:
        return datetime.fromtimestamp(timestamp, timezone.utc).isoformat().replace(
            "+00:00", "Z"
        )
    except (OSError, OverflowError, ValueError):
        return "unknown"


SUPPORT_LOG_EVENTS = frozenset("""
    queued-audio skip-queue skip-queue-debounced worker-start worker-idle-exit
    worker-rss-drained-exit job-skip job-speak job-done job-error watch-start
    watch-sessions-start watch-recover watch-add watch-drop watch-error launch-ok
    launch-skip notify-turn-complete notify-skip notify-watchdog audio-worker-launch
    audio-worker-relaunch audio-worker-skip attention-cancelled backend-fallback
    speaker-init stream-played stream-fallback tts-warm-ready tts-warm-error
    command-attempt-error cleanup-error cleanup-run backend-done voice-warm
    stream-warm final-chime final-chime-error cancel-check-error watcher-start
    child-reaped stale-watcher-killed stale-audio-worker-killed audio-worker-stale-killed
""".split())
LOCAL_LOG_FIELD = re.compile(
    r"(?:duration_ms|queue_delay_ms|idle_seconds|rss_mb|limit_mb|first_chunk_ms|pid)"
    r"=[0-9]{1,12}(?:\.[0-9]{1,3})?|phase=(?:commentary|final|attention)"
    r"|(?:backend|from|to|fallback_from)=(?:system|command|macos|kokoro|piper)"
    r"|reason=(?:OSError|PermissionError|FileNotFoundError|TimeoutError|RuntimeError|ValueError)"
    r"|expired|cancelled|empty-line|cancelled-before-play"
)


def redact_log_line(line: str, *, local_details: bool = False) -> str:
    parts = line.split(maxsplit=2)
    if (len(parts) >= 2 and parts[1] in SUPPORT_LOG_EVENTS
            and re.fullmatch(r"[0-9]{1,12}(?:\.[0-9]{1,9})?", parts[0])):
        safe = parts[:2]
        if local_details and len(parts) == 3:
            for field in parts[2].split():
                if not LOCAL_LOG_FIELD.fullmatch(field):
                    break
                safe.append(field)
        return " ".join(safe)
    return "[details omitted]"


def markdown_code_block(content: str, info: str = "") -> list[str]:
    max_backticks = max((len(match.group(0)) for match in re.finditer(r"`+", content)), default=0)
    fence = "`" * max(3, max_backticks + 1)
    opener = f"{fence}{info}" if info else fence
    return [opener, content, fence]


def read_support_log(path: Path, full: bool = False, max_bytes: int = 5_000_000,
                     tail_count: int = 80) -> tuple[list[str], dict[str, Any]]:
    meta = {"exists": False, "truncated": False, "mode": "full" if full else "tail"}
    try:
        with path.open("rb") as stream:
            size = stream.seek(0, os.SEEK_END)
            count = min(size, max(0, max_bytes))
            stream.seek(size - count)
            data = stream.read(count)
        meta.update(exists=True, size_bytes=size, included_bytes=len(data), truncated=size > count)
        if meta["truncated"]:
            # Do not treat a partial first line as a separate event.
            data = data.partition(b"\n")[2]
        lines = data.decode("utf-8", errors="replace").splitlines()
        if not full:
            lines = lines[-tail_count:] if tail_count > 0 else []
        meta["lines"] = len(lines)
        return lines, meta
    except FileNotFoundError:
        return [], meta
    except OSError as exc:
        meta["error"] = type(exc).__name__
        return [], meta


def parse_since_seconds(value: str | None) -> int | None:
    if not value:
        return None
    text = value.strip().lower()
    try:
        if text.endswith("h"):
            return int(float(text[:-1]) * 3600)
        if text.endswith("m"):
            return int(float(text[:-1]) * 60)
        if text.endswith("s"):
            return int(float(text[:-1]))
        return int(float(text))
    except Exception:
        return None


def filter_lines_since(lines: list[str], seconds: int | None) -> list[str]:
    if not seconds:
        return lines
    cutoff = int(time.time()) - seconds
    kept = []
    for line in lines:
        try:
            if float(line.split(maxsplit=1)[0]) >= cutoff:
                kept.append(line)
        except (IndexError, ValueError):
            kept.append(line)
    return kept


def selected_backend(cfg: dict[str, Any]) -> str:
    return str(cfg.get("tts") or "kokoro")


def unsupported_config_keys(cfg: dict[str, Any]) -> list[str]:
    backend = selected_backend(cfg)
    caps = BACKEND_CAPABILITIES.get(backend)
    if not caps:
        return []
    unsupported = set(caps["unsupported"])
    return sorted(key for key in cfg.keys() if key in unsupported)


def validate_config(cfg: dict[str, Any]) -> list[str]:
    backend = selected_backend(cfg)
    warnings = []
    if backend not in BACKEND_CAPABILITIES:
        warnings.append("unknown tts backend")
        return warnings
    for key in unsupported_config_keys(cfg):
        warnings.append(f"{key} is ignored by {backend}")
    if backend == "kokoro":
        lang = str(cfg.get("lang") or "")
        if lang and lang not in ("en-us", "en-gb", "fr-fr", "it", "ja", "cmn"):
            warnings.append("kokoro lang is not in supported language list")
    line_language = normalize_instruction_language(str(cfg.get("line_language") or "English"))
    if line_language != "English" and backend == "piper":
        warnings.append("the verified Piper voice supports English only")
    if line_language == "Turkish" and backend == "kokoro":
        warnings.append("line_language is Turkish but kokoro does not support Turkish; use command/Edge/OpenAI/custom TTS")
    if line_language == "English" and backend == "kokoro" and str(cfg.get("lang") or "") not in ("en-us", "en-gb"):
        warnings.append("line_language is English but kokoro lang is not en-us/en-gb")
    return warnings


def version_key(version: str) -> tuple[int, int, int, int, int]:
    text = str(version or "0").strip().lstrip("v")
    pre_rank = 9
    pre_num = 0
    for marker, rank in (("a", 0), ("b", 1), ("rc", 2)):
        if marker in text:
            base, _, rest = text.partition(marker)
            text = base
            pre_rank = rank
            try:
                pre_num = int(rest.split(".")[0] or 0)
            except Exception:
                pre_num = 0
            break
    parts = []
    for part in text.split(".")[:3]:
        try:
            parts.append(int("".join(ch for ch in part if ch.isdigit()) or 0))
        except Exception:
            parts.append(0)
    while len(parts) < 3:
        parts.append(0)
    return (parts[0], parts[1], parts[2], pre_rank, pre_num)


def is_newer_version(latest: str, current: str = __version__) -> bool:
    return version_key(latest) > version_key(current)


def fetch_latest_version(index_url: str, timeout: float = 5.0) -> str | None:
    try:
        req = urllib.request.Request(index_url, headers={"User-Agent": f"jarvis-line/{__version__}"})
        with urllib.request.urlopen(req, timeout=timeout) as response:
            data = json.loads(response.read().decode("utf-8"))
        version = ((data.get("info") or {}) if isinstance(data, dict) else {}).get("version")
        return str(version) if version else None
    except Exception:
        return None


def is_valid_git_repo_arg(repo: str) -> bool:
    return bool(repo) and not repo.startswith("-")


SEMVER_TAG_RE = re.compile(r"^v?(\d+\.\d+\.\d+(?:(?:a|b|rc)\d+)?)$")


def latest_git_tag_ref(version: str) -> str:
    tag = str(version).strip()
    if tag.startswith("refs/tags/"):
        return tag
    if not tag.startswith("v"):
        tag = f"v{tag}"
    return f"refs/tags/{tag}"


def fetch_latest_git_version(repo: str, timeout: float = 10.0) -> str | None:
    if not is_valid_git_repo_arg(repo):
        return None
    try:
        proc = subprocess.run(
            ["git", "ls-remote", "--tags", "--refs", "--", repo],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=timeout,
        )
    except Exception:
        return None
    if proc.returncode != 0:
        return None

    versions = []
    for line in proc.stdout.splitlines():
        ref = line.rsplit("/", 1)[-1].strip()
        if not ref:
            continue
        match = SEMVER_TAG_RE.match(ref)
        if match:
            versions.append(match.group(1))
    if not versions:
        return None
    return max(versions, key=version_key)


BUNDLED_UPDATE = "Update the app using the latest Jarvis Line DMG."


def update_check(args) -> int:
    cfg = load_effective_config()
    source = str(getattr(args, "source", None) or cfg.get("update_source") or "pypi").strip().lower()
    if source == "git":
        repo = getattr(args, "repo", None) or cfg.get("update_git_repo") or DEFAULT_GIT_REPO
        if not repo:
            print("Could not check for updates.")
            print_next("set `update_git_repo` or pass `--repo` for git-based update checks.")
            return 1
        latest = fetch_latest_git_version(str(repo))
    else:
        index_url = str(getattr(args, "index_url", None) or cfg.get("update_index_url") or DEFAULT_KOKORO_CONFIG["update_index_url"])
        latest = fetch_latest_version(index_url)
    if not latest:
        print("Could not check for updates.")
        if source == "git":
            print_next("check your network, git authentication, or set `update_git_repo` to a reachable repository.")
        else:
            print_next("check your network or set `update_index_url` to a reachable package index.")
        return 1
    print("Current version:", __version__)
    print("Latest version:", latest)
    cfg["last_update_check_ts"] = int(time.time())
    save_json(CONFIG_PATH, cfg)
    if is_newer_version(latest):
        print("Update available.")
        print_next(BUNDLED_UPDATE if runtime.bundled() else "run `jarvis-line update install`.")
        return 10
    print("Jarvis Line is up to date.")
    return 0


def update_install_command(args, cfg: dict[str, Any], ref_override: str | None = None) -> list[str] | None:
    source = getattr(args, "source", None) or cfg.get("update_source") or "pypi"
    cmd = [sys.executable, "-m", "pip", "install", "--upgrade"]
    if source == "pypi" and getattr(args, "pre", False):
        cmd.append("--pre")
    if source == "git":
        repo = getattr(args, "repo", None) or cfg.get("update_git_repo") or DEFAULT_GIT_REPO
        ref = ref_override or getattr(args, "ref", None) or cfg.get("update_git_ref") or "latest"
        if not repo:
            print("Git update requires --repo or config key update_git_repo.")
            print_next("set it with `jarvis-line update configure --source git --git-repo <url>`.")
            return None
        repo = str(repo)
        if not is_valid_git_repo_arg(repo):
            print("Git update requires a repository URL that does not start with '-'.")
            print_next("set `update_git_repo` or pass `--repo` to a reachable repository URL.")
            return None
        if str(ref).strip().lower() == "latest":
            latest = fetch_latest_git_version(str(repo))
            if not latest:
                print("Could not resolve latest git tag.")
                print_next("check your network, git authentication, or pass `--ref vX.Y.Z`.")
                return None
            ref = latest_git_tag_ref(latest)
        package = f"git+{repo}@{ref}"
    else:
        package = getattr(args, "package", None) or "jarvis-line"
    cmd.append(package)
    return cmd


def run_update_command(cmd: list[str]) -> int:
    print("Installing the Jarvis Line update with pip.")
    try:
        proc = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except OSError:
        print("Could not start the update installer.", file=sys.stderr)
        return 1
    if proc.returncode == 0:
        print_next("run `jarvis-line --version` and `jarvis-line doctor`.")
    else:
        print(f"Update installer exited with status {proc.returncode}. Check package access and configuration.", file=sys.stderr)
    return proc.returncode


def update_install(args) -> int:
    if runtime.bundled():
        print_next(BUNDLED_UPDATE)
        return 1
    cfg = load_effective_config()
    cmd = update_install_command(args, cfg)
    if cmd is None:
        return 1
    return run_update_command(cmd)


def update_apply(args) -> int:
    if runtime.bundled():
        print_next(BUNDLED_UPDATE)
        return 1
    cfg = load_effective_config()
    source = str(getattr(args, "source", None) or cfg.get("update_source") or "git").strip().lower()
    if source == "git":
        repo = getattr(args, "repo", None) or cfg.get("update_git_repo") or DEFAULT_GIT_REPO
        requested_ref = getattr(args, "ref", None) or "latest"
        latest = fetch_latest_git_version(str(repo))
        if not latest:
            print("Could not check for updates.")
            print_next("check your network, git authentication, or set `update_git_repo` to a reachable repository.")
            return 1
        ref = latest_git_tag_ref(latest) if str(requested_ref).strip().lower() == "latest" else str(requested_ref)
        print("Current version:", __version__)
        print("Latest version:", latest)
        cfg["last_update_check_ts"] = int(time.time())
        save_json(CONFIG_PATH, cfg)
        if not is_newer_version(latest) and str(requested_ref).strip().lower() == "latest":
            print("Jarvis Line is up to date.")
            return 0
        cmd = update_install_command(argparse.Namespace(source="git", repo=repo, ref=ref, pre=False, package=None), cfg, ref_override=ref)
        return 1 if cmd is None else run_update_command(cmd)

    latest = fetch_latest_version(str(getattr(args, "index_url", None) or cfg.get("update_index_url") or DEFAULT_KOKORO_CONFIG["update_index_url"]))
    if not latest:
        print("Could not check for updates.")
        print_next("check your network or set `update_index_url` to a reachable package index.")
        return 1
    print("Current version:", __version__)
    print("Latest version:", latest)
    cfg["last_update_check_ts"] = int(time.time())
    save_json(CONFIG_PATH, cfg)
    if not is_newer_version(latest):
        print("Jarvis Line is up to date.")
        return 0
    cmd = update_install_command(argparse.Namespace(source="pypi", pre=getattr(args, "pre", False), package=getattr(args, "package", None), repo=None, ref=None), cfg)
    return 1 if cmd is None else run_update_command(cmd)


def update_configure(args) -> int:
    cfg = load_effective_config()
    enabled = getattr(args, "enabled", None)
    interval_hours = getattr(args, "interval_hours", None)
    index_url = getattr(args, "index_url", None)
    source = getattr(args, "source", None)
    git_repo = getattr(args, "git_repo", None)
    git_ref = getattr(args, "git_ref", None)
    if enabled is not None:
        cfg["update_check_enabled"] = enabled == "true"
    if interval_hours is not None:
        cfg["update_check_interval_hours"] = interval_hours
    if index_url:
        cfg["update_index_url"] = index_url
    if source:
        cfg["update_source"] = source
    if git_repo:
        cfg["update_git_repo"] = git_repo
    if git_ref:
        cfg["update_git_ref"] = git_ref
    save_json(CONFIG_PATH, cfg)
    print("Updated update-check settings.")
    return 0


def maybe_print_update_notice(cfg: dict[str, Any]) -> None:
    if cfg.get("update_check_enabled") is False:
        return
    interval = int(cfg.get("update_check_interval_hours") or 24) * 3600
    last = int(cfg.get("last_update_check_ts") or 0)
    if time.time() - last < interval:
        return
    source = str(cfg.get("update_source") or "pypi").strip().lower()
    if source == "git":
        repo = cfg.get("update_git_repo")
        latest = fetch_latest_git_version(str(repo), timeout=2.0) if repo else None
    else:
        latest = fetch_latest_version(str(cfg.get("update_index_url") or DEFAULT_KOKORO_CONFIG["update_index_url"]), timeout=2.0)
    if not latest:
        return
    cfg["last_update_check_ts"] = int(time.time())
    save_json(CONFIG_PATH, cfg)
    if is_newer_version(latest):
        print(f"[WARN] update available - current={__version__} latest={latest}")
        print_next(BUNDLED_UPDATE if runtime.bundled() else "run `jarvis-line update install`.")


def sync_language_config(language: str, apply_tts: bool = False) -> None:
    language = normalize_instruction_language(language)
    profile = LANGUAGE_PROFILES.get(language, {
        "instruction_language": language,
        "recommended_tts": None,
        "kokoro_lang": None,
        "note": "Custom instruction language. Choose a matching TTS backend and voice.",
    })
    cfg = load_effective_config()
    cfg["line_language"] = language
    if language == "English" and selected_backend(cfg) == "kokoro":
        cfg["lang"] = profile["kokoro_lang"]
    if apply_tts and profile.get("recommended_tts"):
        recommended = str(profile["recommended_tts"])
        if recommended == "kokoro":
            cfg = config_for_preset("kokoro", cfg)
            cfg["line_language"] = language
            cfg["lang"] = profile["kokoro_lang"]
        elif recommended == "command":
            cfg = config_for_preset("command", cfg)
            cfg["line_language"] = language
    save_json(CONFIG_PATH, cfg)


def config_for_preset(preset: str, current: dict[str, Any]) -> dict[str, Any]:
    if preset == "piper":
        return setup_flow.config_for_preset(preset, current)
    if preset == "kokoro":
        cfg = {**DEFAULT_KOKORO_CONFIG, **current, "tts": "kokoro"}
        layout = selected_kokoro_layout(current)
        cfg.update(model_path=str(layout.model), voices_path=str(layout.voices))
        for key in BACKEND_CAPABILITIES["kokoro"]["unsupported"]:
            cfg.pop(key, None)
        return cfg
    if preset == "macos":
        cfg = {**DEFAULT_MACOS_CONFIG, **current, "tts": "macos"}
        for key in BACKEND_CAPABILITIES["macos"]["unsupported"]:
            cfg.pop(key, None)
        cfg.setdefault("macos_voice", DEFAULT_MACOS_CONFIG["macos_voice"])
        cfg.setdefault("macos_rate", DEFAULT_MACOS_CONFIG["macos_rate"])
        return cfg
    if preset == "system":
        cfg = {**DEFAULT_SYSTEM_CONFIG, **current, "tts": "system"}
        for key in BACKEND_CAPABILITIES["system"]["unsupported"]:
            cfg.pop(key, None)
        cfg.setdefault("system_voice", DEFAULT_SYSTEM_CONFIG["system_voice"])
        cfg.setdefault("system_rate", DEFAULT_SYSTEM_CONFIG["system_rate"])
        return cfg
    if preset == "command":
        cfg = {**DEFAULT_COMMAND_CONFIG, **current, "tts": "command"}
        for key in BACKEND_CAPABILITIES["command"]["unsupported"]:
            cfg.pop(key, None)
        cfg.setdefault("command", DEFAULT_COMMAND_CONFIG["command"])
        cfg.setdefault("command_mode", DEFAULT_COMMAND_CONFIG["command_mode"])
        return cfg
    raise ValueError(f"Unknown preset: {preset}")


class KokoroLayout(NamedTuple):
    venv: Path
    python: Path
    model: Path
    voices: Path


def kokoro_layout(managed=False) -> KokoroLayout:
    if managed:
        venv = managed_voice.voice_path("kokoro") / "venv"
        return KokoroLayout(venv, venv / "bin/python", *managed_voice.kokoro_models())
    return KokoroLayout(KOKORO_VENV, KOKORO_PY, KOKORO_MODEL, KOKORO_VOICES)


def selected_kokoro_layout(cfg, *, managed=False) -> KokoroLayout:
    app = managed_voice.uses_managed_kokoro(cfg)
    if not app and not (cfg.get("model_path") or cfg.get("voices_path")) and (managed or runtime.bundled()):
        app = managed_voice.voice_info("kokoro", {})["installed"]
    layout = kokoro_layout(app)
    return layout._replace(model=Path(str(cfg.get("model_path") or layout.model)).expanduser(),
                           voices=Path(str(cfg.get("voices_path") or layout.voices)).expanduser())


def kokoro_model_paths() -> tuple[Path, Path]:
    layout = selected_kokoro_layout(load_effective_config({}))
    return layout.model, layout.voices


def kokoro_ready(*, managed=False) -> tuple[bool, str]:
    layout = selected_kokoro_layout(load_effective_config({}), managed=managed)
    if not layout.python.exists():
        return False, "kokoro venv python missing"
    if not layout.model.exists():
        return False, "kokoro model missing"
    if not layout.voices.exists():
        return False, "kokoro voices missing"
    try:
        _run_kokoro_dependency_check(layout)
    except Exception:
        return False, "kokoro python dependencies missing"
    return True, "ready"


def _kokoro_dependency_check_env() -> dict[str, str]:
    env = os.environ.copy()
    env.pop("PYTHONPATH", None)
    return env


def _run_kokoro_dependency_check(layout: KokoroLayout) -> None:
    imports = "import kokoro_onnx, sounddevice, soundfile, numpy"
    args = []
    if runtime.bundled():
        # Require the installed binding, then test our worker, not another CLI in the venv.
        imports += ("; import sys; sys.path.remove(sys.argv[1]); sys.path.insert(0, sys.argv[1]); "
                    "import jarvis_line.audio_worker, jarvis_line.kokoro_say")
        args.append(str(PACKAGE_DIR.parent))
    subprocess.run(
        [str(layout.python), "-I", "-B", "-c", imports, *args],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        timeout=5,
        check=True,
        cwd=layout.venv if layout.venv.exists() else Path.home(),
        env=_kokoro_dependency_check_env(),
    )


def managed_kokoro_ready(layout=None) -> tuple[bool, str]:
    layout = layout or kokoro_layout()
    assets = [
        ("model", layout.model, kokoro_assets.OFFICIAL_ASSETS["model"]),
        ("voices", layout.voices, kokoro_assets.OFFICIAL_ASSETS["voices"]),
    ]
    for label, path, spec in assets:
        verified, reason = kokoro_assets.verify_asset(path, spec)
        if not verified:
            return False, f"managed Kokoro {label} {reason}"
    if not layout.python.exists():
        return False, "kokoro venv python missing"
    try:
        _run_kokoro_dependency_check(layout)
    except Exception:
        return False, "kokoro python dependencies missing"
    return True, "ready"


def kokoro_status(_args) -> int:
    model_path, voices_path = kokoro_model_paths()
    ready, reason = kokoro_ready()
    print("Kokoro status")
    python = selected_kokoro_layout(load_effective_config({})).python
    print_check(python.exists(), "venv python", str(python))
    print_check(model_path.exists(), "model", str(model_path))
    print_check(voices_path.exists(), "voices", str(voices_path))
    print_check(ready, "dependencies", reason)
    if ready:
        print_next("run `jarvis-line tts use kokoro` or `jarvis-line tts test`.")
    else:
        print_next("run `jarvis-line kokoro install-deps`, add model files, or use `jarvis-line tts use system`.")
    return 0 if ready else 1


def kokoro_verify(_args) -> int:
    model_path, voices_path = kokoro_model_paths()
    results = [
        ("model", model_path, kokoro_assets.OFFICIAL_ASSETS["model"]),
        ("voices", voices_path, kokoro_assets.OFFICIAL_ASSETS["voices"]),
    ]
    print("Kokoro official asset verification")
    all_verified = True
    for label, path, spec in results:
        verified, reason = kokoro_assets.verify_asset(path, spec)
        print_check(verified, label, f"{path} - {reason}")
        all_verified = all_verified and verified
    print("Source:", kokoro_assets.OFFICIAL_RELEASE_URL)
    print("Model license:", kokoro_assets.MODEL_LICENSE)
    if all_verified:
        print_next("official Kokoro model assets are verified.")
        return 0
    print_next("run `jarvis-line kokoro download --accept-license`, or configure trusted custom model paths.")
    return 1


def kokoro_download(args) -> int:
    if not args.accept_license:
        print(
            "Kokoro model files use the Apache-2.0 license. Review the upstream release, "
            "then rerun with --accept-license.",
            file=sys.stderr,
        )
        print(f"Source: {kokoro_assets.OFFICIAL_RELEASE_URL}", file=sys.stderr)
        return 2

    print("Kokoro official model download")
    print("Source:", kokoro_assets.OFFICIAL_RELEASE_URL)
    print("Model license:", kokoro_assets.MODEL_LICENSE)
    cfg = load_effective_config()
    managed = runtime.bundled()
    layout = kokoro_layout(managed)
    destinations = [
        ("model", layout.model, kokoro_assets.OFFICIAL_ASSETS["model"]),
        ("voices", layout.voices, kokoro_assets.OFFICIAL_ASSETS["voices"]),
    ]
    try:
        if managed:
            managed_voice.prepare_voice("kokoro")
        for label, destination, spec in destinations:
            print(f"Downloading {label}: {spec.name}")
            result = kokoro_assets.download_verified_asset(
                spec,
                destination,
                force=args.force,
            )
            print_check(True, label, f"{destination} - {result}")
    except (OSError, ValueError) as exc:
        print(f"Kokoro download failed: {exc}", file=sys.stderr)
        return 1
    cfg["model_path"] = str(layout.model)
    cfg["voices_path"] = str(layout.voices)
    save_json(CONFIG_PATH, cfg)
    print("Activated verified model paths in:", CONFIG_PATH)
    print_next("run `jarvis-line kokoro verify`, then `jarvis-line kokoro install-deps`.")
    return 0


def bind_kokoro_package(layout=None) -> None:
    layout = layout or kokoro_layout()
    # Query the managed interpreter: its Python minor need not match the app's.
    path = subprocess.check_output(
        [str(layout.python), "-IB", "-c", "import sysconfig; print(sysconfig.get_path('purelib'))"],
        text=True, timeout=15,
    )
    site = Path(path.strip()).resolve()
    if not site.is_relative_to(layout.venv.resolve()):
        raise ValueError("Kokoro site-packages is outside the managed venv")
    source = str(PACKAGE_DIR.parent)
    if "\n" in source or "\r" in source:
        raise ValueError("The app path must fit on a single .pth line")
    (site / "jarvis_line_app.pth").write_text(source + "\n", encoding="utf-8")


def kokoro_install_deps(_args, quiet: bool = False) -> int:
    managed = getattr(_args, "managed", False) or runtime.bundled()
    layout = kokoro_layout(managed)
    if managed:
        managed_voice.prepare_voice("kokoro")
    layout.venv.parent.mkdir(parents=True, exist_ok=True)
    output = subprocess.DEVNULL if quiet else None
    try:
        # Reseed pip when an in-place app upgrade changes the embedded Python minor.
        # Never rebase a working external venv (it may also serve another CLI).
        if not layout.python.exists() or (
            runtime.bundled() and layout.python.resolve().is_relative_to(Path(sys.prefix))
        ):
            subprocess.run(
                [*runtime.python_command(), "-m", "venv", str(layout.venv)],
                check=True,
                stdout=output,
                stderr=output,
                timeout=120,
            )
        subprocess.run(
            [
                *runtime.python_command(layout.python),
                "-m",
                "pip",
                "--require-virtualenv",
                *(["--no-cache-dir"] if managed else []),
                "install",
                "--upgrade",
                "pip",
                "kokoro-onnx",
                "sounddevice",
                "soundfile",
                "numpy",
            ],
            check=True,
            stdout=output,
            stderr=output,
            timeout=900,
        )
        if runtime.bundled():
            bind_kokoro_package(layout)
    except subprocess.TimeoutExpired:
        if not quiet:
            print(
                "Kokoro dependency installation timed out. Check the network and try again.",
                file=sys.stderr,
            )
        return 1
    if quiet:
        return 0
    print("Installed Kokoro Python dependencies into:", layout.venv)
    print("Model path expected:", layout.model)
    print("Voices path expected:", layout.voices)
    print_next("place model files there, or run `jarvis-line kokoro configure --model-path ... --voices-path ...`.")
    return kokoro_status(argparse.Namespace())


def kokoro_configure(args) -> int:
    cfg = config_for_preset("kokoro", load_effective_config())
    if args.model_path:
        cfg["model_path"] = str(Path(args.model_path).expanduser())
    if args.voices_path:
        cfg["voices_path"] = str(Path(args.voices_path).expanduser())
    if args.voice:
        cfg["voice"] = args.voice
    if args.lang:
        cfg["lang"] = args.lang
    save_json(CONFIG_PATH, cfg)
    print("Configured Kokoro paths in:", CONFIG_PATH)
    warnings = validate_config(cfg)
    if warnings:
        print("Config warnings:")
        for warning in warnings:
            print(f"- {warning}")
    print_next("run `jarvis-line kokoro status`, then `jarvis-line tts use kokoro`.")
    return 0


def linux_player_ready() -> tuple[bool, str]:
    players = [name for name in ("paplay", "aplay", "ffplay") if shutil.which(name)]
    if players:
        return True, ", ".join(players)
    return False, "install paplay, aplay, or ffplay for tempfile fallback"


def system_tts_ready() -> tuple[bool, str]:
    system = platform.system()
    if system == "Darwin":
        return (True, "say") if shutil.which("say") else (False, "macOS say missing")
    if system == "Windows":
        shell = shutil.which("powershell") or shutil.which("pwsh")
        return (True, Path(shell).name) if shell else (False, "PowerShell missing")
    if system == "Linux":
        engines = [name for name in ("spd-say", "espeak-ng", "espeak") if shutil.which(name)]
        if engines:
            return True, ", ".join(engines)
        return False, "install spd-say, espeak-ng, or espeak"
    return False, f"no built-in system TTS preset for {system or 'unknown platform'}"


def process_rss_mb(pid: int) -> float | None:
    if not pid or not pid_alive(pid) or platform.system() == "Windows":
        return None
    measured = native_core.resident_mb(pid)
    if measured is not None:
        return round(measured, 1)
    try:
        out = subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)], text=True, stderr=subprocess.DEVNULL).strip()
        return round(int(out) / 1024, 1) if out else None
    except Exception:
        return None


def watcher_command() -> list[str]:
    return [*runtime.python_command(), "-m", "jarvis_line.watcher", "--launch"]


def _format_codex_hook(argv: list[str]) -> str:
    if sys.platform != "win32":
        return shlex.join(argv)
    executable, *fixed_args = argv
    if any(c in executable for c in "\"\r\n"):
        raise ValueError("Cannot quote this Windows interpreter path for a Codex hook.")
    system_shell = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    modern_shell = Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "PowerShell/7/pwsh.exe"
    if shutil.which("pwsh") or shutil.which("powershell") or modern_shell.is_file() or system_shell.is_file():
        if any(c in executable for c in "\u2018\u2019\u201a\u201b"):
            raise ValueError("Cannot quote this Windows interpreter path for PowerShell.")
        program = "& '" + executable.replace("'", "''") + "'"
    else:
        if "%" in executable or "!" in executable:
            raise ValueError("Cannot quote this Windows interpreter path for cmd.exe.")
        program = f'"{executable}"'
    return " ".join([program, *fixed_args])


def hook_command_string() -> str:
    return _format_codex_hook(watcher_command())


def permission_hook_command() -> list[str]:
    return [*runtime.python_command(), "-m", "jarvis_line.codex_hook"]


def permission_hook_command_string() -> str:
    return _format_codex_hook(permission_hook_command())


def _owns_codex_hook(hook: Any, event: str) -> bool:
    if (not isinstance(hook, dict) or hook.get("type", "command") != "command"
            or "commandWindows" in hook or "command_windows" in hook):
        return False
    command = hook.get("command")
    if not isinstance(command, str) or event not in ("SessionStart", "PermissionRequest"):
        return False
    expected = (["-m", "jarvis_line.watcher", "--launch"] if event == "SessionStart"
                else ["-m", "jarvis_line.codex_hook"])
    if runtime.bundled():
        return (not (hook.keys() - {"type", "command", "timeout"})
                and command == _format_codex_hook([*runtime.python_command(), *expected]))
    # Early releases joined argv without quoting, including interpreter paths with spaces.
    for py in (sys.executable, KOKORO_PY):
        argv = [str(py), *expected]
        if command in (" ".join(argv), shlex.join(argv), subprocess.list2cmdline(argv)):
            return True
    python_name = re.compile(r"pythonw?(?:[0-9]+(?:\.[0-9]+)*t?)?(?:\.exe)?", re.I)
    ps = re.fullmatch(r"& '((?:[^'\r\n]|'')+)' " + re.escape(" ".join(expected)), command)
    if ps:
        program = ps[1].replace("''", "'")
        return (program in (sys.executable, str(KOKORO_PY))
                or bool(python_name.fullmatch(program.replace("\\", "/").rsplit("/", 1)[-1])))
    for posix in (True, False):
        try:
            argv = shlex.split(command, posix=posix)
        except ValueError:
            continue
        if not posix:
            argv = [arg.removeprefix('"').removesuffix('"') for arg in argv]
        if not argv:
            continue
        executable = argv[0].replace("\\", "/").rsplit("/", 1)[-1]
        if not python_name.fullmatch(executable):
            continue
        if any(c in argv[0] for c in ";&|<>$\x60\r\n#") and command != shlex.join(argv):
            continue
        if argv[1:] == expected:
            return True
        if event == "SessionStart" and len(argv) in (2, 3) and argv[2:] in ([], ["--launch"]):
            legacy = HOOKS_JSON.parent / "hooks" / "jarvis_line_watcher.py"
            if argv[1].replace("\\", "/") in (legacy.as_posix(), "~/.codex/hooks/jarvis_line_watcher.py"):
                return True
    return False


def has_codex_session_start_hook(hooks) -> bool:
    """Return whether Codex has a Jarvis Line SessionStart watcher hook."""
    if not isinstance(hooks, dict):
        return False
    events = hooks.get("hooks")
    if not isinstance(events, dict):
        return False
    session_hooks = events.get("SessionStart")
    if not isinstance(session_hooks, list):
        return False
    for entry in session_hooks:
        if not isinstance(entry, dict) or entry.get("matcher", "") != "":
            continue
        commands = entry.get("hooks")
        if not isinstance(commands, list):
            continue
        for hook in commands:
            if _owns_codex_hook(hook, "SessionStart"):
                return True
    return False


def _pending_runtime(state, *, starting=False) -> list[str]:
    pending = []
    for key in ("__watcher__", "__audio_worker__"):
        record = state.get(key)
        if not isinstance(record, dict):
            continue
        if starting and record.get("instance") and not record.get("retiring"):
            continue
        if cleanup.process_liveness(record.get("pid")) is False:
            del state[key]
        else:
            label = "pending" if record.get("instance") else "unverified legacy"
            pending.append(f"{key.strip('_')} ({label}, pid={record.get('pid')})")
    return pending


def launch_runtime(args, selected: str) -> int:
    if not WATCHER_PATH.exists() or not WORKER_PATH.exists():
        print("Jarvis Line hook scripts are missing.")
        return 1

    deadline = time.monotonic() + 6
    while True:
        with audio_worker.file_lock(RUNTIME_LOCK_PATH):
            state = load_json(STATE_PATH, {})
            runtime = state.setdefault("__runtime__", {})
            pending = _pending_runtime(state, starting=not runtime.get("stopped"))
            if not pending:
                runtime.update(stopped=False, updated_ts_ms=int(time.time() * 1000))
                save_json(STATE_PATH, state)
                break
        if any("legacy" in item for item in pending) or time.monotonic() >= deadline:
            print("Start deferred:", ", ".join(pending))
            print("Verify any pre-upgrade process manually. Retry start after shutdown.")
            return 1
        time.sleep(0.1)

    proc = subprocess.run(watcher_command(), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=15)
    print(f"Selected TTS: {selected}")
    print("Config written:", CONFIG_PATH)
    print("Watcher launch:", "OK" if proc.returncode == 0 else f"FAILED ({proc.returncode})")
    if proc.stderr.strip():
        print(proc.stderr.strip())
    if getattr(args, "test", False):
        return tts_test(argparse.Namespace(text="Jarvis line setup is ready."))
    return 0 if proc.returncode == 0 else proc.returncode


def setup_default(args) -> int:
    current = load_effective_config({})
    try:
        language = setup_flow.normalize_language(current.get("line_language"))
    except setup_flow.SetupContractError:
        language = "English"

    if language != "English":
        system_ready, system_reason = system_tts_ready()
        if not system_ready:
            print(f"[WARN] System TTS is not ready for {language}: {system_reason}")
            print_next("install or enable system TTS, or configure `jarvis-line tts use command --command ...`.")
            return 1
        cfg = config_for_preset("system", current)
        cfg["line_language"] = language
        save_json(CONFIG_PATH, cfg)
        selected = "system"
    else:
        ready, reason = kokoro_ready()
        if ready:
            cfg = config_for_preset("kokoro", current)
            cfg["line_language"] = language
            save_json(CONFIG_PATH, cfg)
            selected = "kokoro"
        else:
            system_ready, system_reason = system_tts_ready()
            if not system_ready:
                print(f"[WARN] Kokoro is not ready: {reason}")
                print(f"[WARN] System TTS fallback is not ready: {system_reason}")
                print_next("install Kokoro with `jarvis-line kokoro install-deps`, or configure `jarvis-line tts use command --command ...`.")
                return 1
            print(f"[WARN] Kokoro is not ready: {reason}")
            print("Kokoro is the recommended default voice. Falling back to system TTS for now.")
            print_next("keep system TTS, or install Kokoro and run `jarvis-line tts use kokoro`.")
            cfg = config_for_preset("system", current)
            cfg["line_language"] = language
            save_json(CONFIG_PATH, cfg)
            selected = "system"

    return launch_runtime(args, selected)


def detect_setup_environment(*, managed=False) -> setup_flow.SetupEnvironment:
    kokoro_ok, kokoro_detail = kokoro_ready(managed=True) if managed else kokoro_ready()
    system_ok, system_detail = system_tts_ready()
    piper_owned = piper_backend.uses_managed(load_effective_config({}), new_selection=managed or piper_backend.bundled_macos())
    piper_ok, piper_detail = piper_backend.ready(managed=piper_owned)
    return setup_flow.SetupEnvironment(
        piper_ready=piper_ok,
        piper_detail=piper_detail,
        platform=platform.system(),
        config_exists=storage.source(_config_paths()) is not None,
        kokoro_ready=kokoro_ok,
        kokoro_detail=kokoro_detail,
        system_tts_ready=system_ok,
        system_tts_detail=system_detail,
        macos_say_ready=platform.system() == "Darwin" and bool(shutil.which("say")),
    )


def read_setup_plan_stdin() -> setup_flow.SetupPlan:
    limit = setup_flow.MAX_SETUP_PLAN_BYTES
    binary_stdin = getattr(sys.stdin, "buffer", None)
    if binary_stdin is not None:
        raw = binary_stdin.read(limit + 1)
        if len(raw) > limit:
            raise setup_flow.SetupContractError("setup plan exceeds 64 KiB")
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise setup_flow.SetupContractError("setup plan must be valid UTF-8") from exc
    else:
        text = sys.stdin.read(limit + 1)
        if len(text.encode("utf-8")) > limit:
            raise setup_flow.SetupContractError("setup plan exceeds 64 KiB")
    if len(text.encode("utf-8")) > limit:
        raise setup_flow.SetupContractError("setup plan exceeds 64 KiB")
    try:
        payload = json.loads(text)
    except json.JSONDecodeError as exc:
        raise setup_flow.SetupContractError("setup plan must be valid JSON") from exc
    return setup_flow.SetupPlan.from_mapping(payload)


def setup_inspect(args) -> int:
    current = load_effective_config({})
    requested_language = getattr(args, "language", None)
    try:
        if requested_language is None:
            try:
                language = setup_flow.normalize_language(
                    current.get("line_language", "English")
                )
            except setup_flow.SetupContractError:
                language = "English"
        else:
            language = setup_flow.normalize_language(requested_language)
    except setup_flow.SetupContractError as exc:
        print(json.dumps({
            "version": setup_flow.SETUP_SCHEMA_VERSION,
            "ok": False,
            "error": str(exc),
        }))
        return 2

    environment = detect_setup_environment()
    inspection = setup_flow.build_inspection(environment, current, language=language)
    inspection["config_exists"] = environment.config_exists
    print(json.dumps(inspection, ensure_ascii=False))
    return 0


def _setup_result(
    plan: setup_flow.SetupPlan,
    steps: list[dict[str, Any]],
    *,
    ok: bool,
    error: str | None = None,
) -> dict[str, Any]:
    instruction = setup_flow.instruction_guidance(plan)
    if runtime.bundled():
        launcher = Path(sys.prefix) / "bin/jarvis-line"
        instruction["command"] = shlex.join([str(launcher), "instructions", "print",
                                              plan.agent_target, "--language", plan.language])
    instruction["text"] = instruction_snippet(plan.agent_target, plan.language)
    result: dict[str, Any] = {
        "version": setup_flow.SETUP_SCHEMA_VERSION,
        "ok": ok,
        "steps": steps,
        "instruction": instruction,
    }
    if error:
        result["error"] = error
    return result


def _run_setup_callable(callback, *, json_mode: bool):
    if not json_mode:
        return callback()
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        return callback()


def run_setup_kokoro_install(*, managed=False) -> int:
    managed = managed or runtime.bundled()
    layout = kokoro_layout(managed)
    try:
        if managed:
            managed_voice.prepare_voice("kokoro")
        for destination, spec in (
            (layout.model, kokoro_assets.OFFICIAL_ASSETS["model"]),
            (layout.voices, kokoro_assets.OFFICIAL_ASSETS["voices"]),
        ):
            kokoro_assets.download_verified_asset(spec, destination, force=False)
        if kokoro_install_deps(argparse.Namespace(managed=managed), quiet=True) != 0:
            return 1
    except (OSError, subprocess.SubprocessError, ValueError):
        return 1
    ready, _reason = managed_kokoro_ready(layout) if managed else managed_kokoro_ready()
    return 0 if ready else 1


def _install_piper(accept: bool, managed: bool) -> int:
    piper_backend.install(accept_license=accept, managed=managed)
    return 0


def piper_cli(args) -> int:
    owned = piper_backend.bundled_macos()
    if args.piper_command == "install":
        if not args.accept_license:
            print(piper_backend.DISCLOSURE, file=sys.stderr)
            print("Review and rerun with --accept-license to install.", file=sys.stderr)
            return 2
        try:
            _install_piper(True, owned)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            print("Piper installation failed:", exc, file=sys.stderr)
            return 1
    else:
        owned = piper_backend.uses_managed(load_effective_config({}), new_selection=owned)
    if args.piper_command == "verify":
        ok, detail = piper_backend.verify(piper_backend.paths(owned)[0])
    else:
        ok, detail = piper_backend.ready(managed=owned)
    print_check(ok, "Piper", detail)
    return 0 if ok else 1


def setup_doctor_json() -> dict[str, Any]:
    output = io.StringIO()
    with contextlib.redirect_stdout(output), contextlib.redirect_stderr(io.StringIO()):
        code = doctor(argparse.Namespace(json_output=True, fix=False))
    try:
        payload = json.loads(output.getvalue())
    except json.JSONDecodeError:
        return {"ok": False, "error": "doctor did not produce JSON"}
    selected_tts = payload.get("selected_tts")
    selected_checks = {
        "piper": payload.get("piper", {}),
        "kokoro": payload.get("kokoro", {}),
        "system": payload.get("system_tts", {}),
        "macos": payload.get("macos_say", {}),
        "command": payload.get("command_tts", {}),
    }
    selected_backend_ok = bool(selected_checks.get(selected_tts, {}).get("ok"))
    runtime_ok = bool(payload.get("watcher", {}).get("ok")) and bool(
        payload.get("audio_worker", {}).get("ok")
    )
    return {
        "ok": code == 0 and selected_backend_ok and runtime_ok,
        "selected_backend_ok": selected_backend_ok,
        "runtime_ok": runtime_ok,
        "result": payload,
    }


def _setup_backup_path() -> Path:
    return CONFIG_PATH.with_name(f"{CONFIG_PATH.name}.setup.bak")


def _write_private_bytes(path: Path, payload: bytes) -> None:
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
    descriptor: int | None = os.open(path, flags, 0o600)
    try:
        stream = os.fdopen(descriptor, "wb")
        descriptor = None
        with stream:
            stream.write(payload)
    except Exception:
        if descriptor is not None:
            os.close(descriptor)
        path.unlink(missing_ok=True)
        raise


def apply_setup_plan(plan: setup_flow.SetupPlan, *, json_mode: bool, managed=False) -> dict[str, Any]:
    steps: list[dict[str, Any]] = []
    try:
        current = load_effective_config({})
        env = detect_setup_environment(managed=True) if managed else detect_setup_environment()
        setup_flow.preflight_backend(plan, env, current)
        config = setup_flow.build_config(plan, current)
    except (EOFError, KeyboardInterrupt):
        raise
    except setup_flow.SetupContractError as exc:
        steps.append({"name": "backend_preflight", "ok": False, "error": str(exc)})
        error = "Kokoro preflight failed" if str(exc).startswith("Kokoro is not ready:") else str(exc)
        return _setup_result(plan, steps, ok=False, error=error)
    except Exception as exc:
        return _setup_result(plan, steps, ok=False, error=str(exc))

    def run_step(name: str, callback) -> bool:
        try:
            code = _run_setup_callable(callback, json_mode=json_mode)
        except (EOFError, KeyboardInterrupt):
            raise
        except Exception as exc:
            steps.append({"name": name, "ok": False, "error": str(exc)})
            return False
        ok = code == 0
        steps.append({"name": name, "ok": ok, "code": code})
        return ok

    if plan.tts == "kokoro":
        if plan.install_kokoro:
            layout = kokoro_layout(managed or runtime.bundled())
            config.update(model_path=str(layout.model), voices_path=str(layout.voices))
            install = (lambda: run_setup_kokoro_install(managed=True)) if managed else run_setup_kokoro_install
            if not run_step("kokoro_preflight", install):
                return _setup_result(plan, steps, ok=False, error="Kokoro preflight failed")
        else:
            layout = selected_kokoro_layout(current, managed=managed)
            config.update(model_path=str(layout.model), voices_path=str(layout.voices))
            ready, detail = kokoro_ready(managed=True) if managed else kokoro_ready()
            steps.append({"name": "kokoro_preflight", "ok": ready, "detail": detail})
            if not ready:
                return _setup_result(plan, steps, ok=False, error="Kokoro preflight failed")

    if plan.tts == "piper":
        owned = managed or piper_backend.bundled_macos()
        if not plan.install_piper:
            owned = piper_backend.uses_managed(current, new_selection=owned)
        if plan.install_piper and not run_step(
            "piper_install", lambda: _install_piper(plan.accept_piper_license, owned)
        ):
            return _setup_result(plan, steps, ok=False, error="Piper installation failed")
        ready, detail = piper_backend.ready(managed=owned)
        steps.append({"name": "piper_preflight", "ok": ready, "detail": detail})
        if not ready:
            return _setup_result(plan, steps, ok=False, error="Piper preflight failed")
        config["piper_managed"] = owned
    backup = _setup_backup_path()
    try:
        if CONFIG_PATH.exists() and not backup.exists():
            storage.backup_setup(CONFIG_PATH, backup)
            steps.append({"name": "config_backup", "ok": True, "path": str(backup)})
        save_json(CONFIG_PATH, config)
        steps.append({"name": "config_write", "ok": True})
    except (EOFError, KeyboardInterrupt):
        raise
    except Exception as exc:
        steps.append({"name": "config_write", "ok": False, "error": str(exc)})
        return _setup_result(plan, steps, ok=False, error="config write failed")

    if plan.install_codex_hook:
        reason = io.StringIO()

        def install_hook():
            with contextlib.redirect_stderr(reason):
                return install_codex(argparse.Namespace())

        if not run_step("codex_hook", install_hook):
            return _setup_result(plan, steps, ok=False,
                                 error=reason.getvalue().strip() or "Codex hook install failed")

    if plan.start_runtime and not run_step(
        "runtime", lambda: launch_runtime(argparse.Namespace(test=False), plan.tts)
    ):
        return _setup_result(plan, steps, ok=False, error="runtime start failed")

    try:
        doctor_payload = _run_setup_callable(setup_doctor_json, json_mode=json_mode)
        health = doctor_payload.get("result", {})
        waiting = (
            plan.start_runtime and health.get("codex_hook_installed")
            and not health["watcher"]["ok"] and not health["audio_worker"]["running"]
            and health["queue_jobs"] == 0 and not watcher.current_session_candidates()
        )
        doctor_ok = bool(doctor_payload.get("selected_backend_ok")) and bool(
            not plan.start_runtime or doctor_payload.get("runtime_ok") or waiting
        )
        steps.append({
            "name": "doctor",
            "ok": doctor_ok,
            "scope": "backend_and_runtime" if plan.start_runtime else "backend_and_config",
            "status": ("warning" if not doctor_ok else
                       "waiting-for-codex-session" if waiting else "healthy-for-requested-scope"),
            "result": doctor_payload,
        })
    except (EOFError, KeyboardInterrupt):
        raise
    except Exception as exc:
        steps.append({"name": "doctor", "ok": False, "error": str(exc)})
        return _setup_result(plan, steps, ok=False, error="doctor failed")
    if not doctor_ok:
        return _setup_result(plan, steps, ok=False, error="doctor failed")

    if plan.test_voice and not run_step(
        "voice_test", lambda: tts_test(argparse.Namespace(text="Jarvis line setup is ready."), quiet=True)
    ):
        return _setup_result(plan, steps, ok=False, error="voice test failed")
    return _setup_result(plan, steps, ok=True)


def setup_apply(args) -> int:
    if not getattr(args, "stdin", False) or not getattr(args, "json_output", False):
        print(json.dumps({"version": setup_flow.SETUP_SCHEMA_VERSION, "ok": False, "error": "setup apply requires --stdin --json"}))
        return 2
    try:
        plan = read_setup_plan_stdin()
    except setup_flow.SetupContractError as exc:
        print(json.dumps({"version": setup_flow.SETUP_SCHEMA_VERSION, "ok": False, "error": str(exc)}))
        return 2
    try:
        if getattr(args, "managed", False):
            result = apply_setup_plan(plan, json_mode=True, managed=True)
        else:
            result = apply_setup_plan(plan, json_mode=True)
    except Exception as exc:
        result = _setup_result(plan, [], ok=False, error=str(exc))
    print(json.dumps(result, ensure_ascii=False))
    return 0 if result["ok"] else 1


def setup_command(args) -> int:
    if getattr(args, "setup_command", None) == "inspect":
        return setup_inspect(args)
    if getattr(args, "setup_command", None) == "apply":
        return setup_apply(args)
    if getattr(args, "default", False):
        return setup_default(args)
    return setup_wizard(args)


def print_setup_result(result: Mapping[str, Any]) -> None:
    if result.get("ok"):
        print("Setup complete.")
    else:
        print(f"Setup failed: {result.get('error', 'unknown error')}")
    for step in result.get("steps", []):
        print_check(bool(step.get("ok")), str(step.get("name", "setup")))
        if step.get("status") == "waiting-for-codex-session":
            print_next("Review the installed hooks in Codex and open a new session.")
    instruction = result.get("instruction")
    if isinstance(instruction, dict) and instruction.get("command"):
        destination = str(instruction.get("destination") or "the selected location")
        filename = str(instruction.get("filename") or "the agent instruction file")
        if instruction.get("scope") == "project":
            if destination == "the current project":
                destination = f"the current project's {filename}"
            else:
                destination = str(Path(destination) / filename)
        print_next(
            f"run `{instruction['command']}`, review the output, and paste it into "
            f"{destination}."
        )


def init_project(args) -> int:
    setup_rc = setup_default(argparse.Namespace(test=getattr(args, "test", False)))
    if setup_rc != 0:
        return setup_rc

    if getattr(args, "codex", False):
        hook_rc = install_codex(argparse.Namespace())
        if hook_rc != 0:
            return hook_rc

    target = getattr(args, "target", "agents")
    language = getattr(args, "language", "English")
    if getattr(args, "write_instructions", False) and not getattr(args, "no_instructions", False):
        instruction_rc = instructions_install(argparse.Namespace(
            target=target,
            language=language,
            path=getattr(args, "path", None),
            sync_config=True,
            apply_tts=getattr(args, "apply_tts", False),
        ))
        if instruction_rc != 0:
            return instruction_rc
    elif not getattr(args, "no_instructions", False):
        sync_language_config(language, apply_tts=getattr(args, "apply_tts", False))
        print("Jarvis Line instructions were not written automatically.")
        print_next(f'choose agent and project/global scope, then run `jarvis-line instructions print {target} --language "{language}"` and paste the output into the instruction file your agent reads.')

    print("Jarvis Line init complete.")
    if getattr(args, "codex", False):
        print_next("run `jarvis-line doctor` to verify the install, or start using Codex.")
    else:
        print_next("run `jarvis-line install codex` or `jarvis-line init --codex` if you want Codex hook integration.")
    return 0


def tts_use(args) -> int:
    preset = args.preset
    current = load_effective_config({}) if preset == "kokoro" else load_effective_config()
    if preset == "piper":
        if setup_flow.normalize_language(current.get("line_language", "English")) != "English":
            print("The verified Piper voice supports English only.")
            return 1
        owned = piper_backend.uses_managed(current, new_selection=piper_backend.bundled_macos())
        ok, detail = piper_backend.ready(managed=owned)
        if not ok:
            print("Piper is not ready:", detail)
            return 1
        cfg = config_for_preset("piper", current)
        cfg["piper_managed"] = owned
    elif preset == "kokoro":
        ready, reason = kokoro_ready()
        if not ready:
            print(f"Kokoro is not ready: {reason}")
            print_next("run `jarvis-line kokoro status` for details, or use `jarvis-line tts use system`.")
            return 1
        cfg = config_for_preset("kokoro", current)
    elif preset == "macos":
        if platform.system() != "Darwin" or not shutil.which("say"):
            print("macOS say is not available on this system.")
            return 1
        cfg = config_for_preset("macos", current)
    elif preset == "system":
        ready, reason = system_tts_ready()
        if not ready:
            print(f"System TTS is not ready: {reason}")
            print_next("install a platform TTS tool or use `jarvis-line tts use command --command ...`.")
            return 1
        cfg = config_for_preset("system", current)
    elif preset == "command":
        cfg = config_for_preset("command", current)
        if args.command:
            cfg["command"] = args.command
        if args.player:
            cfg["player"] = args.player
        if args.mode:
            cfg["command_mode"] = args.mode
        if not cfg.get("command"):
            print("Command backend requires --command, or set command later with config set.")
            print_next("try `jarvis-line tts use command --command 'my-tts --text {text_json}'`.")
            return 1
    else:
        print(f"Unknown preset: {preset}")
        return 1
    save_json(CONFIG_PATH, cfg)
    print(f"Selected TTS: {preset}")
    print_next("run `jarvis-line tts test` to hear a sample.")
    return 0


def tts_test(args, quiet: bool = False) -> int:
    cfg = load_effective_config()
    text = args.text or "Jarvis line test is ready."
    backend = str(cfg.get("tts") or "kokoro")
    output = subprocess.DEVNULL if quiet else None
    if backend == "macos":
        voice = str(cfg.get("macos_voice") or "Daniel")
        rate = str(cfg.get("macos_rate") or 185)
        proc = subprocess.run(
            ["say", "-v", voice, "-r", rate],
            input=text,
            text=True,
            timeout=20,
            stdout=output,
            stderr=output,
        )
        return proc.returncode
    if backend == "piper":
        def recheck():
            audio_worker.require_playback(load_effective_config(), "final")
            return False

        try:
            with audio_worker.file_lock(audio_worker.AUDIO_LOCK_PATH):
                return 0 if audio_worker.speak_with_backend(text, cfg, backend, recheck) else 1
        except audio_worker.PlaybackSkipped:
            if not quiet:
                print("Piper voice test skipped by speech preferences.")
            return 1
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
            if not quiet:
                print("Piper voice test failed; check `jarvis-line piper status`.", file=sys.stderr)
            return 1
    if backend == "system":
        proc = subprocess.run(
            [*runtime.python_command(), "-c", (
                "import json, sys; "
                "from jarvis_line.audio_worker import speak_system; "
                "speak_system(sys.stdin.read(), json.loads(sys.argv[1]))"
            ), json.dumps(cfg, ensure_ascii=False)],
            input=text,
            text=True,
            timeout=60,
            stdout=output,
            stderr=output,
        )
        return proc.returncode
    if backend == "command":
        command = cfg.get("command")
        if not command:
            if not quiet:
                print("Command backend has no command configured.")
            return 1
        import shlex
        parts = command if isinstance(command, list) else shlex.split(str(command))
        parts = [str(part).replace("{text}", text).replace("{text_json}", json.dumps(text, ensure_ascii=False)) for part in parts]
        proc = subprocess.run(
            parts,
            timeout=float(cfg.get("command_timeout_seconds") or 60),
            stdout=output,
            stderr=output,
        )
        return proc.returncode
    voice_entry = [str(PACKAGE_DIR / "kokoro_say.py")] if runtime.bundled() else ["-m", "jarvis_line.kokoro_say"]
    proc = subprocess.run(
        [*runtime.python_command(selected_kokoro_layout(cfg).python), *voice_entry, "--text", text, "--play"],
        timeout=60,
        stdout=output,
        stderr=output,
    )
    return proc.returncode


def doctor(_args) -> int:
    cfg = load_effective_config({})
    hooks = load_json(HOOKS_JSON, {})
    state = load_json(STATE_PATH, {})
    queue = load_json(QUEUE_PATH, {"jobs": []})
    watcher = state.get("__watcher__", {}) if isinstance(state, dict) else {}
    worker = state.get("__audio_worker__", {}) if isinstance(state, dict) else {}
    jobs = queue.get("jobs", []) if isinstance(queue, dict) else []
    queue_jobs = len(jobs) if isinstance(jobs, list) else 0
    piper_ok, piper_detail = piper_backend.ready(managed=piper_backend.uses_managed(cfg))
    ready, reason = kokoro_ready()
    system_ready, system_reason = system_tts_ready()
    watcher_ok = pid_alive(int(watcher.get("pid") or 0))
    worker_ok = pid_alive(int(worker.get("pid") or 0))
    idle_exit_seconds = float(cfg.get("audio_worker_idle_exit_seconds") or 0)
    worker_idle_ok = not worker_ok and queue_jobs == 0 and idle_exit_seconds > 0
    worker_health_ok = worker_ok or worker_idle_ok
    warnings = validate_config(cfg)
    macos_say_ok = platform.system() == "Darwin" and bool(shutil.which("say"))
    command_tts_ok = bool(cfg.get("command")) and not warnings
    if getattr(_args, "json_output", False):
        print(json.dumps({
            "config": storage.source(_config_paths()) is not None,
            "hooks_json": HOOKS_JSON.exists(),
            "codex_hook_installed": has_codex_session_start_hook(hooks),
            "watcher_script": WATCHER_PATH.exists(),
            "audio_worker_script": WORKER_PATH.exists(),
            "kokoro": {"ok": ready, "detail": reason},
            "piper": {"ok": piper_ok, "detail": piper_detail},
            "system_tts": {"ok": system_ready, "detail": system_reason},
            "macos_say": {"ok": macos_say_ok},
            "command_tts": {"ok": command_tts_ok},
            "watcher": {"ok": watcher_ok, "pid": watcher.get("pid")},
            "audio_worker": {
                "ok": worker_health_ok,
                "running": worker_ok,
                "idle_ok": worker_idle_ok,
                "pid": worker.get("pid"),
            },
            "queue": QUEUE_PATH.exists(),
            "queue_jobs": queue_jobs,
            "latest_cache": LATEST_PATH.exists(),
            "selected_tts": selected_backend(cfg),
            "warnings": warnings,
        }, ensure_ascii=False, indent=2))
        return 0
    print("Jarvis Line doctor")
    active_config = storage.source(_config_paths())
    print_check(active_config is not None, "config", str(active_config or CONFIG_PATH))
    print_check(HOOKS_JSON.exists(), "Codex hooks.json", str(HOOKS_JSON))
    print_check(has_codex_session_start_hook(hooks), "Jarvis Line Codex hook")
    print_check(WATCHER_PATH.exists(), "watcher script", str(WATCHER_PATH))
    print_check(WORKER_PATH.exists(), "audio worker script", str(WORKER_PATH))
    print_check(ready, "kokoro", reason)
    print_check(piper_ok, "piper", piper_detail)
    print_check(system_ready, "system TTS fallback", system_reason)
    system = platform.system()
    print_check(macos_say_ok, "macOS say fallback")
    if system == "Linux":
        linux_ok, linux_detail = linux_player_ready()
        print_check(linux_ok, "Linux tempfile player", linux_detail)
    if getattr(_args, "fix", False) and (not watcher_ok or (not worker_ok and queue_jobs > 0)):
        subprocess.run(watcher_command(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
        state = load_json(STATE_PATH, {})
        watcher = state.get("__watcher__", {}) if isinstance(state, dict) else {}
        worker = state.get("__audio_worker__", {}) if isinstance(state, dict) else {}
        watcher_ok = pid_alive(int(watcher.get("pid") or 0))
        worker_ok = pid_alive(int(worker.get("pid") or 0))
        worker_idle_ok = not worker_ok and queue_jobs == 0 and idle_exit_seconds > 0
        worker_health_ok = worker_ok or worker_idle_ok
    print_check(watcher_ok, "watcher process", f"pid={watcher.get('pid')}")
    if worker_idle_ok:
        print_check(True, "audio worker process", f"idle/stopped pid={worker.get('pid')} queue_jobs=0")
    else:
        print_check(worker_ok, "audio worker process", f"pid={worker.get('pid')} queue_jobs={queue_jobs}")
    print_check(QUEUE_PATH.exists(), "audio queue", str(QUEUE_PATH))
    print_check(LATEST_PATH.exists(), "latest message cache", str(LATEST_PATH))
    print("Selected TTS:", selected_backend(cfg))
    if warnings:
        print("Config warnings:")
        for warning in warnings:
            print(f"- {warning}")
        print_next("fix warnings with `jarvis-line config set ...` or switch TTS presets.")
    elif not watcher_ok or not worker_health_ok:
        print_next("run `jarvis-line doctor --fix` to restart the runtime.")
    else:
        print_next("Jarvis Line is healthy. Use `jarvis-line tts test` to test speech.")
    maybe_print_update_notice(cfg)
    return 0


def cached_session_count() -> int | None:
    latest = read_message_cache(LATEST_PATH)
    if latest is None:
        return None
    sessions = latest.get("sessions")
    return len(sessions) if isinstance(sessions, dict) else 0


def status(_args) -> int:
    cfg = load_effective_config({})
    state = load_json(STATE_PATH, {})
    queue = load_json(QUEUE_PATH, {"jobs": []})
    count = cached_session_count()
    watcher = state.get("__watcher__", {}) if isinstance(state, dict) else {}
    worker = state.get("__audio_worker__", {}) if isinstance(state, dict) else {}
    worker_pid = int(worker.get("pid") or 0)
    worker_rss = process_rss_mb(worker_pid)
    print("Jarvis Line status")
    print("tts:", selected_backend(cfg))
    print("watcher:", "running" if pid_alive(int(watcher.get("pid") or 0)) else "stopped", watcher.get("pid"))
    print("audio_worker:", "running" if pid_alive(worker_pid) else "stopped", worker.get("pid"))
    print("audio_worker_rss_mb:", worker_rss if worker_rss is not None else "n/a")
    print("audio_worker_idle_exit_seconds:", cfg.get("audio_worker_idle_exit_seconds", DEFAULT_KOKORO_CONFIG["audio_worker_idle_exit_seconds"]))
    print("audio_worker_max_rss_mb:", cfg.get("audio_worker_max_rss_mb", DEFAULT_KOKORO_CONFIG["audio_worker_max_rss_mb"]))
    print("queue_jobs:", len(queue.get("jobs") or []))
    print("cached_sessions:", count if count is not None else "n/a")
    print("speak_mode:", cfg.get("speak_mode", "final_only"))
    return 0


def runtime_start(args) -> int:
    return launch_runtime(argparse.Namespace(test=getattr(args, "test", False)), selected_backend(load_effective_config({})))


def runtime_stop(_args) -> int:
    with audio_worker.file_lock(RUNTIME_LOCK_PATH):
        state = load_json(STATE_PATH, {})
        runtime = state.setdefault("__runtime__", {})
        runtime.update(stopped=True, updated_ts_ms=int(time.time() * 1000))
        pending = _pending_runtime(state)
        save_json(STATE_PATH, state)
    print("Stop requested. New launches are disabled.")
    if pending:
        print("Awaiting shutdown:", ", ".join(pending))
        print("A job already claimed may still play. Hung or pre-upgrade processes are not force-stopped.")
    print_next("run `jarvis-line start` to start it again.")
    return 0


def runtime_restart(args) -> int:
    runtime_stop(argparse.Namespace())
    return runtime_start(args)


def queue_status(_args) -> int:
    queue = load_json(QUEUE_PATH, {"jobs": []})
    jobs = queue.get("jobs") or []
    print("Jarvis Line queue")
    print("jobs:", len(jobs))
    for job in jobs:
        print(f"- {job.get('phase')} {job.get('message_id')} {str(job.get('jarvis_line') or '')[:80]}")
    return 0


def queue_clear(_args) -> int:
    with audio_worker.try_file_lock(RUNTIME_LOCK_PATH) as acquired:
        if not acquired:
            print("The runtime queue is busy; try again.", file=sys.stderr)
            return 1
        save_json(QUEUE_PATH, {"jobs": [], "updated_ts_ms": int(time.time() * 1000)})
    print("Cleared Jarvis Line queue.")
    return 0


def logs_tail(args) -> int:
    lines = int(getattr(args, "lines", 80) or 80)
    paths = [WATCHER_LOG_PATH, AUDIO_WORKER_LOG_PATH] if args.target == "all" else [WATCHER_LOG_PATH if args.target == "watcher" else AUDIO_WORKER_LOG_PATH]
    for path in paths:
        print(f"==> {path} <==")
        for line in read_support_log(path, tail_count=lines)[0]:
            print(redact_log_line(line, local_details=True))
    return 0


def trace_command(args) -> int:
    if getattr(args, "clear", False):
        diagnostics.clear_events()
        print("Cleared Jarvis Line trace.")
        return 0
    events = diagnostics.read_events(int(getattr(args, "limit", 20) or 20))
    if getattr(args, "json_output", False):
        print(json.dumps(events, ensure_ascii=False, indent=2))
        return 0
    print("Jarvis Line trace")
    if not events:
        print("No trace events recorded.")
        return 0
    for event in events:
        details = " ".join(
            f"{key}={value}"
            for key, value in event.items()
            if key not in {"ts_ms", "event"}
        )
        print(f"- {event.get('ts_ms')} {event.get('event')} {details}".rstrip())
    return 0


def _reliability_tts_status(cfg: dict[str, Any]) -> dict[str, Any]:
    backend = selected_backend(cfg)
    if backend == "piper":
        ready, _detail = piper_backend.ready(managed=piper_backend.uses_managed(cfg))
        reason = "ready" if ready else "not_ready"
    elif backend == "kokoro":
        ready, _detail = kokoro_ready()
        reason = "ready" if ready else "not_ready"
    elif backend == "system":
        ready, _detail = system_tts_ready()
        reason = "ready" if ready else "not_ready"
    elif backend == "macos":
        ready = platform.system() == "Darwin" and bool(shutil.which("say"))
        reason = "ready" if ready else "not_available"
    elif backend == "command":
        ready = bool(cfg.get("command"))
        reason = "ready" if ready else "not_configured"
    else:
        ready = False
        reason = "unsupported_backend"
    return {"backend": backend, "ready": ready, "reason": reason}


def reliability_snapshot() -> dict[str, Any]:
    cfg = load_effective_config({})
    state = load_json(STATE_PATH, {})
    queue = load_json(QUEUE_PATH, {"jobs": []})
    return reliability.build_snapshot(
        config=cfg,
        state=state if isinstance(state, dict) else {},
        queue=queue if isinstance(queue, dict) else {"jobs": []},
        trace_events=diagnostics.read_events(100),
        now_ms=int(time.time() * 1000),
        pid_alive=pid_alive,
        process_rss_mb=process_rss_mb,
        tts_status=_reliability_tts_status(cfg),
    )


def diagnostics_snapshot_command(args) -> int:
    try:
        snapshot = reliability_snapshot()
    except Exception:
        if getattr(args, "json_output", False):
            print(json.dumps({
                "version": reliability.SNAPSHOT_VERSION,
                "ok": False,
                "error": "snapshot_failed",
            }, ensure_ascii=False, indent=2))
        else:
            print("Jarvis Line diagnostics could not read the runtime snapshot.")
        return 1

    if getattr(args, "json_output", False):
        print(json.dumps(snapshot, ensure_ascii=False, indent=2))
        return 0

    runtime = snapshot["runtime"]
    queue = snapshot["queue"]
    print("Jarvis Line diagnostics")
    print("health:", snapshot["health"])
    print("watcher:", runtime["watcher"]["state"])
    print("audio_worker:", runtime["worker"]["state"])
    print("queue_active:", queue["active"])
    print("queue_rejected:", queue["expired"] + queue["stale"])
    print("tts:", snapshot["tts"]["backend"], "ready" if snapshot["tts"]["ready"] else "not ready")
    return 0


def _recovery_result(
    *,
    action: str,
    ok: bool,
    changed: bool,
    summary: str,
) -> dict[str, Any]:
    try:
        snapshot = reliability_snapshot()
        if not isinstance(snapshot, dict) or snapshot.get("version") != reliability.SNAPSHOT_VERSION:
            raise ValueError("unsupported snapshot")
    except Exception:
        snapshot = _unavailable_reliability_snapshot()
        summary = f"{summary} Runtime status refresh is unavailable."
    return {
        "version": reliability.SNAPSHOT_VERSION,
        "ok": ok,
        "action": action,
        "changed": changed,
        "summary": summary,
        "snapshot": snapshot,
    }


def _unavailable_reliability_snapshot() -> dict[str, Any]:
    return {
        "version": reliability.SNAPSHOT_VERSION,
        "generated_at_ms": 0,
        "health": "degraded",
        "runtime": {
            "speech_enabled": False,
            "watcher": {"state": "unknown", "pid": None},
            "worker": {"state": "unknown", "pid": None, "rss_mb": None},
        },
        "queue": {
            "total": 0,
            "active": 0,
            "expired": 0,
            "stale": 0,
            "oldest_age_ms": 0,
            "phase_counts": {},
            "max_size": 0,
        },
        "tts": {
            "backend": "unknown",
            "ready": False,
            "reason": "snapshot_failed",
        },
        "deliveries": [],
        "recommendations": [],
    }


def _prune_expired_queue() -> tuple[bool, bool, str]:
    with audio_worker.try_file_lock(RUNTIME_LOCK_PATH) as acquired:
        if not acquired:
            return False, False, "The runtime queue is busy; try again."
        queue = load_json(QUEUE_PATH, {"jobs": []})
        if not isinstance(queue, dict):
            queue = {"jobs": []}
        raw_jobs = queue.get("jobs")
        jobs = raw_jobs if isinstance(raw_jobs, list) else []
        now_ms = int(time.time() * 1000)
        active, removed = reliability.prune_expired_jobs(
            jobs,
            now_ms=now_ms,
            stale_after_ms=reliability.DEFAULT_STALE_AFTER_MS,
        )
        if removed:
            queue["jobs"] = active
            queue["updated_ts_ms"] = now_ms
            save_json(QUEUE_PATH, queue)
    if not removed:
        return True, False, "No expired or stale queue entries were found."
    noun = "entry" if removed == 1 else "entries"
    return True, True, f"Removed {removed} expired or stale queue {noun}."


def diagnostics_recover_command(args) -> int:
    action = str(getattr(args, "action", "") or "")
    ok = False
    changed = False
    summary = "Unsupported recovery action."
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            if action == "restart-runtime":
                ok = runtime_restart(argparse.Namespace(test=False)) == 0
                changed = ok
                summary = "Restarted the voice runtime." if ok else "The voice runtime restart failed."
            elif action == "prune-expired":
                ok, changed, summary = _prune_expired_queue()
            elif action == "test-tts":
                ok = tts_test(
                    argparse.Namespace(text="Jarvis line test is ready."),
                    quiet=True,
                ) == 0
                summary = "Played the fixed voice test." if ok else "The selected voice test failed."
            else:
                ok = False
    except Exception:
        ok = False
        changed = False
        summary = "Recovery failed without changing unrelated state."

    result = _recovery_result(
        action=action,
        ok=ok,
        changed=changed,
        summary=summary,
    )

    if getattr(args, "json_output", False):
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(result["summary"])
    return 0 if ok else 1


def emit_command(args) -> int:
    try:
        if getattr(args, "stdin", False):
            payload_text = sys.stdin.read(65_537)
            if len(payload_text) > 65_536:
                raise ValueError("stdin payload exceeds 64 KiB")
            payload = json.loads(payload_text)
        else:
            payload = {
                "version": 1,
                "source": getattr(args, "source", None),
                "session_id": getattr(args, "session", None),
                "phase": getattr(args, "phase", None),
                "attention_type": getattr(args, "attention_type", None),
                "line": getattr(args, "line", None),
                "text": getattr(args, "text", None),
            }
        event = events.SpeechEvent.from_mapping(payload)
    except (json.JSONDecodeError, ValueError) as exc:
        print(f"Invalid event: {exc}", file=sys.stderr)
        return 2

    queued = events.emit_event(event)
    if queued:
        print(f"Queued Jarvis Line event for {event.source}.")
    else:
        print(f"Accepted Jarvis Line event for {event.source}; runtime policy skipped playback.")
    return 0


def collect_support_data(args) -> dict[str, Any]:
    full_logs = bool(getattr(args, "full", False))
    since_seconds = parse_since_seconds(getattr(args, "since", None))
    max_log_bytes = max(0, int(getattr(args, "max_log_bytes", 5_000_000)))
    cfg = load_effective_config({})
    backend = selected_backend(cfg)
    queue = load_json(QUEUE_PATH, {})
    jobs = queue.get("jobs") if isinstance(queue, dict) else None
    jobs = jobs if isinstance(jobs, list) else []
    count = cached_session_count()
    summary = {
        "platform": {
            "system": platform.system(),
            "release": platform.release(),
            "python": sys.version.split()[0],
        },
        "selected_tts": backend if backend in BACKEND_CAPABILITIES else "unknown",
        "queue_jobs": len(jobs),
        "cached_sessions": count,
        "config_warnings": validate_config(cfg),
        "report": {
            "full_logs": full_logs,
            "max_log_bytes": max_log_bytes,
            "since_seconds": since_seconds,
        },
    }
    config_summary = {
        "command_configured": bool(cfg.get("command")),
        "player_configured": bool(cfg.get("player")),
        "speak_mode": cfg.get("speak_mode") if cfg.get("speak_mode") in ("final_only", "commentary_and_final", "off") else "default/other",
    }
    phases = {"commentary": 0, "final": 0, "attention": 0, "other": 0}
    for job in jobs:
        phase = job.get("phase") if isinstance(job, dict) else None
        phases[phase if isinstance(phase, str) and phase in phases else "other"] += 1
    watcher_lines, watcher_meta = read_support_log(WATCHER_LOG_PATH, full=full_logs, max_bytes=max_log_bytes)
    worker_lines, worker_meta = read_support_log(AUDIO_WORKER_LOG_PATH, full=full_logs, max_bytes=max_log_bytes)
    watcher_lines = filter_lines_since(watcher_lines, since_seconds)
    worker_lines = filter_lines_since(worker_lines, since_seconds)
    summary["logs"] = {
        "watcher": watcher_meta,
        "audio_worker": worker_meta,
    }
    return {
        "summary": summary,
        "config": config_summary,
        "queue_summary": {"phases": phases},
        "latest_summary": {"cached_sessions": count},
        "watcher_lines": [redact_log_line(line) for line in watcher_lines],
        "worker_lines": [redact_log_line(line) for line in worker_lines],
    }


def support_report(args) -> int:
    output = Path(args.output) if getattr(args, "output", None) else None
    data = collect_support_data(args)
    sections = [
        "## Jarvis Line Support Report",
        "",
        "Review this report before posting it to a public issue.",
        "",
        "### Summary",
        *markdown_code_block(json.dumps(data["summary"], ensure_ascii=False, indent=2), "json"),
        "",
        "### Config Summary",
        *markdown_code_block(json.dumps(data["config"], ensure_ascii=False, indent=2), "json"),
        "",
        "### Queue Summary",
        *markdown_code_block(json.dumps(data["queue_summary"], ensure_ascii=False, indent=2), "json"),
        "",
        "### Latest Message Summary",
        *markdown_code_block(json.dumps(data["latest_summary"], ensure_ascii=False, indent=2), "json"),
        "",
        "### Watcher Log",
        *markdown_code_block("\n".join(data["watcher_lines"]) or "(empty)", "text"),
        "",
        "### Audio Worker Log",
        *markdown_code_block("\n".join(data["worker_lines"]) or "(empty)", "text"),
        "",
    ]
    text = "\n".join(sections)
    if output:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(text, encoding="utf-8")
        print("Wrote support report:", output)
        print_next("review this markdown, then paste the relevant parts into your issue.")
    else:
        print(text)
    return 0


def codex_executable() -> str | None:
    cli = shutil.which("codex")
    if cli and not runtime.bundled():
        return cli
    if platform.system() == "Darwin":
        for apps in (Path("/Applications"), Path.home() / "Applications"):
            for resource in (
                "Codex.app/Contents/Resources/codex",
                "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            ):
                candidate = apps / resource
                if candidate.is_file() and os.access(candidate, os.X_OK):
                    return str(candidate)
    return cli


def enable_codex_hooks_feature() -> bool:
    codex = codex_executable()
    if not codex:
        print("Codex was not found. Install the Codex desktop app or CLI and retry, "
              "or turn off hook installation and runtime startup for now.", file=sys.stderr)
        return False
    env = os.environ.copy()
    env["CODEX_HOME"] = str(HOOKS_JSON.parent)
    config_path = HOOKS_JSON.parent / "config.toml"
    legacy_flag_present = _codex_features_has_key(config_path, "codex_hooks")
    try:
        # Codex refuses an explicitly configured home that does not exist yet.
        HOOKS_JSON.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        proc = subprocess.run(
            [codex, "features", "enable", "hooks"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=15,
            env=env,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    if proc.returncode != 0:
        return False
    if not legacy_flag_present:
        return True
    try:
        legacy_proc = subprocess.run(
            [codex, "features", "disable", "codex_hooks"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=15,
            env=env,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    return legacy_proc.returncode == 0


def _codex_features_has_key(path: Path, key: str) -> bool:
    try:
        if path.stat().st_size > 1_048_576:
            return False
        content = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError):
        return False
    section = ""
    assignment = re.compile(rf"^{re.escape(key)}\s*=")
    for raw_line in content.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1].strip()
            continue
        if section == "features" and assignment.match(line):
            return True
    return False


def _upsert_codex_hook(
    events: dict[str, Any],
    event_name: str,
    command: str,
    timeout: int,
) -> None:
    entries = events.setdefault(event_name, [])
    if not isinstance(entries, list):
        raise ValueError(f"invalid Codex hook list for {event_name}")
    for entry in entries:
        if not isinstance(entry, dict) or entry.get("matcher", "") != "":
            continue
        hooks = entry.get("hooks")
        if not isinstance(hooks, list):
            continue
        for hook in hooks:
            if _owns_codex_hook(hook, event_name):
                hook.update({"type": "command", "command": command, "timeout": timeout})
                return
    entries.append(
        {
            "matcher": "",
            "hooks": [{"type": "command", "command": command, "timeout": timeout}],
        }
    )


def _load_hooks_for_edit() -> dict[str, Any] | None:
    try:
        hooks = json.loads(HOOKS_JSON.read_bytes())
    except FileNotFoundError:
        return {"hooks": {}}
    except (ValueError, OSError):
        hooks = None
    if not isinstance(hooks, dict) or not isinstance(hooks.get("hooks", {}), dict):
        print("Could not read Codex hooks.json; leaving it unchanged.", file=sys.stderr)
        return None
    return hooks


def install_codex(_args) -> int:
    hooks = _load_hooks_for_edit()
    if hooks is None:
        return 1
    events = hooks.setdefault("hooks", {})
    try:
        _upsert_codex_hook(events, "SessionStart", hook_command_string(), 30)
        _upsert_codex_hook(
            events,
            "PermissionRequest",
            permission_hook_command_string(),
            5,
        )
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    if not enable_codex_hooks_feature():
        print("Could not enable the Codex hooks feature.", file=sys.stderr)
        return 1
    backup = HOOKS_JSON.with_suffix(".json.jarvis-line.bak")
    if HOOKS_JSON.exists():
        try:
            _write_private_bytes(backup, HOOKS_JSON.read_bytes())
        except FileExistsError:
            pass
    save_json(HOOKS_JSON, hooks)
    print("Installed or refreshed Codex SessionStart and PermissionRequest hooks.")
    return 0


def uninstall_codex(_args) -> int:
    hooks = _load_hooks_for_edit()
    if hooks is None:
        return 1
    removed = 0
    events = hooks.get("hooks", {})
    for event_name in ("SessionStart", "PermissionRequest"):
        entries = events.get(event_name)
        if not isinstance(entries, list):
            continue
        kept_entries = []
        for entry in entries:
            if not isinstance(entry, dict) or entry.get("matcher", "") != "" or not isinstance(entry.get("hooks"), list):
                kept_entries.append(entry)
                continue
            original = entry["hooks"]
            kept_hooks = [hook for hook in original if not _owns_codex_hook(hook, event_name)]
            removed += len(original) - len(kept_hooks)
            if kept_hooks or not original:
                kept_entries.append({**entry, "hooks": kept_hooks})
        if kept_entries:
            events[event_name] = kept_entries
        elif entries:
            events.pop(event_name, None)
    if removed:
        save_json(HOOKS_JSON, hooks)
    print(f"Removed {removed} Codex hook(s).")
    return 0


def migrate_config(args) -> int:
    storage.migrate(_config_paths(), {"config_version": 1, **DEFAULT_KOKORO_CONFIG})
    storage.migrate(storage.profile_candidates(CONFIG_PROFILES_PATH), {}, legacy_only=True)
    if getattr(args, "remove_legacy", False) and LEGACY_CONFIG_PATH.is_file():
        backup = LEGACY_CONFIG_PATH.with_suffix(".json.migrated.bak")
        if not LEGACY_CONFIG_PATH.is_symlink():
            if not backup.exists():
                _write_private_bytes(backup, LEGACY_CONFIG_PATH.read_bytes())
            elif backup.is_symlink() or backup.read_bytes() != LEGACY_CONFIG_PATH.read_bytes():
                raise ValueError("Existing legacy backup differs; keeping original")
        LEGACY_CONFIG_PATH.unlink()
    print("Wrote migrated config:", CONFIG_PATH)
    return 0


def tts_capabilities(args) -> int:
    names = [args.preset] if args.preset else sorted(BACKEND_CAPABILITIES.keys())
    for name in names:
        caps = BACKEND_CAPABILITIES.get(name)
        if not caps:
            print(f"Unknown preset: {name}")
            return 1
        print(name)
        print("  " + str(caps["description"]))
        print("  supports: " + ", ".join(sorted(caps["supports"])))
        print("  ignores: " + ", ".join(sorted(caps["unsupported"])))
    return 0


def preset_defaults(preset: str) -> dict[str, Any]:
    if preset == "piper":
        return config_contract.default_config("piper")
    if preset == "kokoro":
        return dict(DEFAULT_KOKORO_CONFIG)
    if preset == "system":
        return config_for_preset("system", {})
    if preset == "macos":
        return config_for_preset("macos", {})
    if preset == "command":
        return config_for_preset("command", {})
    raise ValueError(f"Unknown preset: {preset}")


def config_defaults(args) -> int:
    if args.preset:
        print(json.dumps(preset_defaults(args.preset), ensure_ascii=False, indent=2))
        return 0
    defaults = {name: preset_defaults(name) for name in config_contract.UI_OPTIONS["tts"]}
    print(json.dumps(defaults, ensure_ascii=False, indent=2))
    return 0


def config_schema(args) -> int:
    names = [args.preset] if args.preset else config_contract.UI_OPTIONS["tts"]
    schema: dict[str, Any] = {}
    for name in names:
        caps = BACKEND_CAPABILITIES[name]
        fields = {}
        for key in sorted(caps["supports"]):
            fields[key] = CONFIG_FIELD_HELP.get(key, {"type": "unknown", "description": "Backend-specific setting."})
        schema[name] = {
            "description": caps["description"],
            "supports": fields,
            "ignores": sorted(caps["unsupported"]),
        }
    print(json.dumps(schema if not args.preset else schema[args.preset], ensure_ascii=False, indent=2))
    return 0


def config_contract_command(_args) -> int:
    document = config_contract.contract_document()
    document["config_paths"] = [str(CONFIG_PATH), str(storage.source(_config_paths()) or CONFIG_PATH)]
    print(json.dumps(document, ensure_ascii=False, indent=2))
    return 0


def parse_config_value(value: str) -> Any:
    lowered = value.lower()
    if lowered in ("true", "false"):
        return lowered == "true"
    if lowered in ("none", "null"):
        return None
    if (value.startswith("[") and value.endswith("]")) or (value.startswith("{") and value.endswith("}")):
        try:
            return json.loads(value)
        except Exception:
            pass
    if "," in value:
        return [part.strip() for part in value.split(",") if part.strip()]
    try:
        if "." in value:
            return float(value)
        return int(value)
    except ValueError:
        return value


def config_get(args) -> int:
    cfg = load_effective_config()
    if args.key:
        print(json.dumps(cfg.get(args.key), ensure_ascii=False))
    else:
        print(json.dumps(cfg, ensure_ascii=False, indent=2))
    return 0


def config_patch(_args) -> int:
    payload = sys.stdin.buffer.read(65537)
    if len(payload) > 65536:
        raise ValueError("Settings patch exceeds 64 KiB")
    edits = json.loads(payload)
    if not isinstance(edits, dict):
        raise ValueError("Settings patch must be a JSON object")
    defaults = DEFAULT_SYSTEM_CONFIG if storage.MAC and runtime.bundled() else DEFAULT_KOKORO_CONFIG
    storage.save(_config_paths(), edits, patch_defaults=defaults)
    return 0


def config_set(args) -> int:
    cfg = load_effective_config()
    backend = selected_backend(cfg)
    caps = BACKEND_CAPABILITIES.get(backend, {})
    supported = set(caps.get("supports", set()))
    custom_allowed = backend == "command" and (args.key.startswith("custom_") or args.key.startswith("backend_"))
    if supported and args.key not in supported and not custom_allowed:
        print(f"{args.key} is not supported by {backend}.")
        print("Use `jarvis-line tts capabilities` to see supported settings.")
        return 1
    value = parse_config_value(args.value)
    if args.key == "cleanup_enabled" and type(value) is not bool:
        print("Invalid value for cleanup_enabled: expected true or false.")
        return 1
    if args.key == "cleanup_interval_hours" and not (
        type(value) is int and value in (24, 168)
    ):
        print("Invalid value for cleanup_interval_hours: expected 24 or 168.")
        return 1
    if args.key == "final_chime_volume" and not (
        type(value) in (int, float) and 0.0 <= float(value) <= 1.0
    ):
        print(
            "Invalid value for final_chime_volume: "
            "expected a number from 0.0 to 1.0."
        )
        return 1
    if args.key == "final_chime_volume":
        value = float(value)
    cfg[args.key] = value
    save_json(CONFIG_PATH, cfg)
    print(f"Set {args.key} = {cfg[args.key]!r}")
    return 0


def cleanup_command(args) -> int:
    report = cleanup.inspect() if args.cleanup_command == "status" else cleanup.run()
    if args.json_output:
        print(json.dumps(report.to_dict(), ensure_ascii=False, separators=(",", ":")))
        return 1 if report.error_count > 0 and not report.already_running else 0

    print(f"Jarvis Line cleanup {args.cleanup_command}")
    if report.already_running:
        print("Cleanup already running; no action taken.")
        print(f"Last successful cleanup: {format_cleanup_time(report.last_success_at)}")
        return 0

    print(f"Eligible: {report.eligible_files} files")
    print(f"Reclaimable: {format_bytes(report.eligible_bytes)}")
    if args.cleanup_command == "run":
        print(f"Removed: {report.removed_files} files")
        print(f"Reclaimed: {format_bytes(report.removed_bytes)}")
    print(f"Skipped: {report.skipped_files} files")
    print(f"Errors: {report.error_count}")
    for error in report.errors:
        category = Path(str(error.get("category") or "cleanup")).name
        name = Path(str(error.get("name") or "unknown")).name
        print(f"Error: {category}/{name}")
    print(f"Last successful cleanup: {format_cleanup_time(report.last_success_at)}")
    return 1 if report.error_count > 0 else 0


def profile_list(_args) -> int:
    profiles = storage.read(storage.profile_candidates(CONFIG_PROFILES_PATH))
    if not profiles:
        print("No config profiles saved.")
        return 0
    for name in sorted(profiles.keys()):
        cfg = profiles[name]
        print(f"{name}: tts={cfg.get('tts')} speak_mode={cfg.get('speak_mode')}")
    return 0


def profile_save(args) -> int:
    profiles = storage.read(storage.profile_candidates(CONFIG_PROFILES_PATH))
    profiles[args.name] = load_effective_config()
    save_json(CONFIG_PROFILES_PATH, profiles)
    print(f"Saved profile: {args.name}")
    return 0


def profile_use(args) -> int:
    profiles = storage.read(storage.profile_candidates(CONFIG_PROFILES_PATH))
    cfg = profiles.get(args.name)
    if not isinstance(cfg, dict):
        print(f"Profile not found: {args.name}")
        return 1
    save_json(CONFIG_PATH, cfg)
    print(f"Activated profile: {args.name}")
    print_next("run `jarvis-line doctor` or `jarvis-line tts test`.")
    return 0


def profile_delete(args) -> int:
    profiles = storage.read(storage.profile_candidates(CONFIG_PROFILES_PATH))
    if args.name not in profiles:
        print(f"Profile not found: {args.name}")
        return 1
    profiles.pop(args.name, None)
    save_json(CONFIG_PROFILES_PATH, profiles)
    print(f"Deleted profile: {args.name}")
    return 0


def prefix_list(_args) -> int:
    for prefix in load_effective_config().get("line_prefixes") or []:
        print(prefix)
    return 0


def prefix_add(args) -> int:
    cfg = load_effective_config()
    prefixes = cfg.get("line_prefixes") or []
    if isinstance(prefixes, str):
        prefixes = [part.strip() for part in prefixes.split(",") if part.strip()]
    if args.prefix not in prefixes:
        prefixes.append(args.prefix)
    cfg["line_prefixes"] = prefixes
    save_json(CONFIG_PATH, cfg)
    print(f"Added prefix: {args.prefix}")
    return 0


def prefix_remove(args) -> int:
    cfg = load_effective_config()
    prefixes = cfg.get("line_prefixes") or []
    if isinstance(prefixes, str):
        prefixes = [part.strip() for part in prefixes.split(",") if part.strip()]
    cfg["line_prefixes"] = [prefix for prefix in prefixes if prefix != args.prefix]
    save_json(CONFIG_PATH, cfg)
    print(f"Removed prefix: {args.prefix}")
    return 0


def setup_wizard(args) -> int:
    confirmed = False
    try:
        env = detect_setup_environment()
        plan = setup_flow.collect_setup_plan(
            env,
            load_effective_config({}),
            force_test=bool(getattr(args, "test", False)),
        )
        for line in setup_flow.review_lines(plan, env):
            print(line)
        if not setup_flow.prompt_yes_no("Apply this setup?", default=False):
            print("Setup cancelled. No changes were made.")
            return 0
        confirmed = True
        result = apply_setup_plan(plan, json_mode=False)
        print_setup_result(result)
        return 0 if result["ok"] else 1
    except (EOFError, KeyboardInterrupt):
        if confirmed:
            print(
                "\nSetup interrupted. Some approved setup steps may have applied. "
                "Run `jarvis-line doctor` or `jarvis-line status` to check the current state.",
                file=sys.stderr,
            )
        else:
            print("\nSetup cancelled. No changes were made.", file=sys.stderr)
        return 130


INSTRUCTION_FILES = {
    "agents": "AGENTS.md",
    "codex": "AGENTS.md",
    "claude": "CLAUDE.md",
    "gemini": "GEMINI.md",
}


HELP_DESCRIPTION = "Voice notifications for AI coding agents, powered by hook-driven TTS."

HELP_EPILOG = """Quick start:
  jarvis-line init --codex --language "English"
  jarvis-line doctor
  jarvis-line tts test --text "Jarvis line test is ready."

Common commands:
  jarvis-line status                 Show runtime, queue, and TTS status
  jarvis-line setup --default        Install a low-friction default setup
  jarvis-line tts use system         Switch to platform system TTS
  jarvis-line kokoro status          Check Kokoro model/runtime readiness
  jarvis-line kokoro verify          Verify official model files by SHA-256
  jarvis-line logs tail              Inspect watcher and audio worker logs
  jarvis-line support-report         Create redacted issue-report markdown
  jarvis-line update check           Check whether an update is available

More help:
  jarvis-line --help
  jarvis-line <command> --help
  jarvis-line help
"""


INSTRUCTION_BEGIN = "<!-- jarvis-line:begin -->"
INSTRUCTION_END = "<!-- jarvis-line:end -->"


def instruction_snippet(target: str = "agents", language: str = "English", style: str = "strict") -> str:
    name = "instructions-minimal.txt" if style == "minimal" else "instructions-strict.txt"
    template = (files("jarvis_line") / "templates" / name).read_text(encoding="utf-8")
    return template.replace("{language}", language_display_name(language))


def instructions_print(args) -> int:
    if getattr(args, "sync_config", False):
        sync_language_config(args.language, apply_tts=getattr(args, "apply_tts", False))
    print(instruction_snippet(args.target, args.language, getattr(args, "style", "strict")))
    return 0


def replace_jarvis_section(existing: str, snippet: str, replace: bool) -> str:
    newline = "\r\n" if "\r\n" in existing else "\n"
    block = snippet.rstrip("\n").replace("\n", newline)
    starts = list(re.finditer(rf"(?m)^{re.escape(INSTRUCTION_BEGIN)}(?=\r?$)", existing))
    ends = list(re.finditer(rf"(?m)^{re.escape(INSTRUCTION_END)}(?=\r?$)", existing))
    if starts or ends:
        if len(starts) != 1 or len(ends) != 1 or starts[0].end() > ends[0].start():
            raise ValueError("Ambiguous instruction markers; update the file manually.")
        return existing[:starts[0].start()] + block + existing[ends[0].end():] if replace else existing
    if re.search(r"(?m)^## Jarvis Line[ \t]*\r?$", existing):
        if replace:
            raise ValueError("Unmarked Jarvis Line section; update it manually before using --replace.")
        return existing
    separator = "" if not existing else newline if existing.endswith("\n") else newline * 2
    return existing + separator + block + newline


@contextlib.contextmanager
def _instruction_directory(directory: Path):
    if ".." in directory.parts:
        raise ValueError("Use an instruction path without parent traversal.")
    if sys.platform == "darwin" and directory.parts[1:2] in (("tmp",), ("var",)):
        alias = directory.parts[1]
        system_alias = Path("/", alias)
        if system_alias.is_symlink() and system_alias.readlink() == Path("private", alias):
            directory = Path("/private", *directory.parts[1:])
    if os.name == "nt":
        for parent in (*reversed(directory.parents), directory):
            parent.mkdir(exist_ok=True)
            info = parent.lstat()
            if not stat.S_ISDIR(info.st_mode) or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError("Instruction directories must not be links or junctions.")
        yield None
        return
    # Anchor all POSIX operations to the opened directory, even if an ancestor is renamed.
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    fd = os.open(directory.anchor, flags)
    try:
        for part in directory.parts[1:]:
            try:
                child = os.open(part, flags, dir_fd=fd)
            except FileNotFoundError:
                os.mkdir(part, dir_fd=fd)
                child = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = child
        yield fd
    finally:
        os.close(fd)


def _install_instruction_file(path: Path, snippet: str, replace: bool) -> bool:
    with _instruction_directory(path.parent) as directory:
        name = path if directory is None else path.name

        def file_info():
            try:
                return os.stat(name, dir_fd=directory, follow_symlinks=False)
            except FileNotFoundError:
                return None

        original = file_info()
        existing = ""
        if original is not None:
            if (not stat.S_ISREG(original.st_mode)
                    or getattr(original, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                    or (directory is not None and original.st_uid != os.geteuid())):
                raise ValueError("Instruction target must be an owned regular file, not a link.")
            flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
            with os.fdopen(os.open(name, flags | getattr(os, "O_BINARY", 0), dir_fd=directory), "rb") as handle:
                if not os.path.samestat(original, os.fstat(handle.fileno())):
                    raise ValueError("Instruction file changed; try again.")
                existing = handle.read().decode("utf-8")
        updated = replace_jarvis_section(existing, snippet, replace)
        if updated == existing:
            return False
        temporary = f".jarvis-line-{os.urandom(12).hex()}.tmp"
        if directory is None:
            temporary = path.parent / temporary
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
        fd = os.open(temporary, flags, 0o600, dir_fd=directory)
        try:
            with os.fdopen(fd, "wb") as handle:
                handle.write(updated.encode("utf-8"))
                handle.flush()
                if original is not None and directory is not None:
                    os.fchmod(handle.fileno(), original.st_mode & 0o777)
                os.fsync(handle.fileno())
            current = file_info()
            if original is None and directory is not None:
                os.link(temporary, name, src_dir_fd=directory, dst_dir_fd=directory)
            elif original is None:
                os.rename(temporary, name)  # Windows rename refuses an existing destination.
            elif (current is None or not os.path.samestat(original, current)
                  or (original.st_mtime_ns, original.st_size) != (current.st_mtime_ns, current.st_size)):
                raise ValueError("Instruction file changed; try again.")
            else:
                os.replace(temporary, name, src_dir_fd=directory, dst_dir_fd=directory)
        finally:
            with contextlib.suppress(FileNotFoundError):
                os.unlink(temporary, dir_fd=directory)
        return True


def instructions_install(args) -> int:
    path = Path(args.path or INSTRUCTION_FILES[args.target]).absolute()
    try:
        language = setup_flow.validate_full_language(args.language)
        snippet = instruction_snippet(args.target, language, getattr(args, "style", "strict"))
        changed = _install_instruction_file(path, snippet, getattr(args, "replace", False))
    except (ValueError, OSError) as exc:
        print(str(exc) if isinstance(exc, ValueError) and not isinstance(exc, UnicodeError)
              else "Could not safely update the instruction file.", file=sys.stderr)
        return 1
    if getattr(args, "sync_config", True):
        sync_language_config(args.language, apply_tts=getattr(args, "apply_tts", False))
    if changed:
        print(f"Installed Jarvis Line instructions into {path}")
    else:
        print(f"Jarvis Line instructions already exist in {path}")
    return 0


def instructions_doctor(args) -> int:
    filename = INSTRUCTION_FILES[args.target]
    path = Path(args.path or Path.cwd() / filename)
    if not path.exists():
        print_check(False, "instruction file", str(path))
        print_next("run `jarvis-line instructions print ...`, then paste the output into your instruction file.")
        return 1
    text = path.read_text(encoding="utf-8")
    has_section = "## Jarvis Line" in text
    has_format = "Jarvis line:" in text
    has_exactly = "exactly one" in text.lower()
    print("Jarvis Line instructions doctor")
    print_check(has_section, "Jarvis Line section", str(path))
    print_check(has_format, "Jarvis line format")
    print_check(has_exactly, "exactly-one rule")
    if has_section and has_format and has_exactly:
        print_next("instructions look ready.")
        return 0
    print_next("run `jarvis-line instructions print ...`, then update the Jarvis Line section manually.")
    return 1


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="jarvis-line",
        description=HELP_DESCRIPTION,
        epilog=HELP_EPILOG,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--version", action="version", version=f"jarvis-line {__version__}")
    sub = parser.add_subparsers(dest="command", required=True)

    help_cmd = sub.add_parser("help", help="Show this help message and exit.")
    help_cmd.set_defaults(func=lambda _args: parser.print_help() or 0)

    setup = sub.add_parser("setup", help="Configure Jarvis Line.")
    setup.add_argument("--default", action="store_true", help="Use the recommended low-friction setup.")
    setup.add_argument("--test", action="store_true", help="Play a short test phrase after setup.")
    setup_sub = setup.add_subparsers(dest="setup_command")
    setup_inspect_parser = setup_sub.add_parser(
        "inspect", help="Inspect setup choices for apps and automation."
    )
    setup_inspect_parser.add_argument("--json", action="store_true", dest="json_output", required=True)
    setup_inspect_parser.add_argument("--language")
    setup_apply_parser = setup_sub.add_parser("apply", help="Apply a reviewed setup plan.")
    setup_apply_parser.add_argument("--stdin", action="store_true", required=True)
    setup_apply_parser.add_argument("--managed", action="store_true", help="Install app-managed macOS voices.")
    setup_apply_parser.add_argument("--json", action="store_true", dest="json_output", required=True)
    setup.set_defaults(func=setup_command)

    managed_voice.register(sub)

    init = sub.add_parser("init", help="One-command setup for a project.")
    init.add_argument("--language", type=parse_language_arg, default="English")
    init.add_argument("--target", choices=tuple(INSTRUCTION_FILES.keys()), default="agents")
    init.add_argument("--path", help="Instruction file path. Defaults to the target's standard file in the current directory.")
    init.add_argument("--apply-tts", action="store_true", help="Also switch TTS preset when the selected language recommends it.")
    init.add_argument("--codex", action="store_true", help="Install the Codex hook during init.")
    init.add_argument("--no-instructions", action="store_true", help="Do not install agent instructions.")
    init.add_argument("--write-instructions", action="store_true", help="Write instructions into the target file. Default is to print the command so you can paste manually.")
    init.add_argument("--test", action="store_true", help="Play a short test phrase during setup.")
    init.set_defaults(func=init_project)

    doctor_parser = sub.add_parser("doctor", help="Run health checks and optional fixes.")
    doctor_parser.add_argument("--fix", action="store_true")
    doctor_parser.add_argument("--json", action="store_true", dest="json_output")
    doctor_parser.set_defaults(func=doctor)

    sub.add_parser("status", help="Show runtime, queue, and TTS status.").set_defaults(func=status)

    cleanup_parser = sub.add_parser(
        "cleanup", help="Inspect or remove safe runtime artifacts."
    )
    cleanup_sub = cleanup_parser.add_subparsers(
        dest="cleanup_command", required=True
    )
    for cleanup_name in ("status", "run"):
        cleanup_action = cleanup_sub.add_parser(cleanup_name)
        cleanup_action.add_argument(
            "--json", action="store_true", dest="json_output"
        )
        cleanup_action.set_defaults(func=cleanup_command)

    update = sub.add_parser("update", help="Check, install, or configure updates.")
    update_sub = update.add_subparsers(dest="update_command", required=True)
    update_check_parser = update_sub.add_parser("check")
    update_check_parser.add_argument("--source", choices=("pypi", "git"), help="Check PyPI or git tags.")
    update_check_parser.add_argument("--index-url")
    update_check_parser.add_argument("--repo", help="Git repository URL for --source git.")
    update_check_parser.set_defaults(func=update_check)
    update_apply_parser = update_sub.add_parser("apply")
    update_apply_parser.add_argument("--source", choices=("pypi", "git"), help="Apply updates from PyPI or git tags.")
    update_apply_parser.add_argument("--pre", action="store_true", help="Allow PyPI pre-release versions.")
    update_apply_parser.add_argument("--package", help="PyPI package spec to install, defaults to jarvis-line.")
    update_apply_parser.add_argument("--index-url")
    update_apply_parser.add_argument("--repo", help="Git repository URL for --source git.")
    update_apply_parser.add_argument("--ref", help="Git ref to install, defaults to the latest tag for git updates.")
    update_apply_parser.set_defaults(func=update_apply)
    update_install_parser = update_sub.add_parser("install")
    update_install_parser.add_argument("--source", choices=("pypi", "git"), help="Install from PyPI or a git repository.")
    update_install_parser.add_argument("--pre", action="store_true", help="Allow pre-release versions.")
    update_install_parser.add_argument("--package", help="Package spec to install, defaults to jarvis-line.")
    update_install_parser.add_argument("--repo", help="Git repository URL for --source git.")
    update_install_parser.add_argument("--ref", help="Git ref for --source git.")
    update_install_parser.set_defaults(func=update_install)
    update_config_parser = update_sub.add_parser("configure")
    update_config_parser.add_argument("--enabled", choices=("true", "false"))
    update_config_parser.add_argument("--interval-hours", type=int)
    update_config_parser.add_argument("--index-url")
    update_config_parser.add_argument("--source", choices=("pypi", "git"))
    update_config_parser.add_argument("--git-repo")
    update_config_parser.add_argument("--git-ref")
    update_config_parser.set_defaults(func=update_configure)
    start = sub.add_parser("start", help="Start the watcher and audio worker runtime.")
    start.add_argument("--test", action="store_true")
    start.set_defaults(func=runtime_start)
    sub.add_parser("stop", help="Stop the watcher and audio worker runtime.").set_defaults(func=runtime_stop)
    restart = sub.add_parser("restart", help="Restart the watcher and audio worker runtime.")
    restart.add_argument("--test", action="store_true")
    restart.set_defaults(func=runtime_restart)

    queue = sub.add_parser("queue", help="Inspect or clear queued spoken lines.")
    queue_sub = queue.add_subparsers(dest="queue_command", required=True)
    queue_sub.add_parser("status").set_defaults(func=queue_status)
    queue_sub.add_parser("clear").set_defaults(func=queue_clear)

    logs = sub.add_parser("logs", help="Inspect Jarvis Line logs.")
    logs_sub = logs.add_subparsers(dest="logs_command", required=True)
    tail = logs_sub.add_parser("tail")
    tail.add_argument("target", choices=("all", "watcher", "audio"), nargs="?", default="all")
    tail.add_argument("--lines", type=int, default=80)
    tail.set_defaults(func=logs_tail)

    trace = sub.add_parser("trace", help="Inspect privacy-safe runtime lifecycle events.")
    trace.add_argument("--limit", type=int, default=20)
    trace.add_argument("--json", action="store_true", dest="json_output")
    trace.add_argument("--clear", action="store_true")
    trace.set_defaults(func=trace_command)

    diagnostics_parser = sub.add_parser(
        "diagnostics",
        help="Inspect reliability and run bounded recovery actions.",
    )
    diagnostics_sub = diagnostics_parser.add_subparsers(
        dest="diagnostics_command",
        required=True,
    )
    diagnostics_snapshot_parser = diagnostics_sub.add_parser(
        "snapshot",
        help="Print a privacy-safe runtime snapshot.",
    )
    diagnostics_snapshot_parser.add_argument(
        "--json",
        action="store_true",
        dest="json_output",
    )
    diagnostics_snapshot_parser.set_defaults(func=diagnostics_snapshot_command)
    diagnostics_recover_parser = diagnostics_sub.add_parser(
        "recover",
        help="Run one explicit bounded recovery action.",
    )
    diagnostics_recover_parser.add_argument(
        "action",
        choices=("restart-runtime", "prune-expired", "test-tts"),
    )
    diagnostics_recover_parser.add_argument(
        "--json",
        action="store_true",
        dest="json_output",
    )
    diagnostics_recover_parser.set_defaults(func=diagnostics_recover_command)

    emit = sub.add_parser("emit", help="Submit a normalized event from any agent.")
    emit.add_argument("--stdin", action="store_true", help="Read one versioned JSON event from stdin.")
    emit.add_argument("--source", help="Agent or adapter name, for example claude or gemini.")
    emit.add_argument("--session", help="Stable session identifier from the source agent.")
    emit.add_argument("--phase", help="commentary, final, or attention")
    emit.add_argument(
        "--attention-type",
        choices=("input_required", "permission_request"),
        help="Required for attention events.",
    )
    emit.add_argument("--line", help="Short spoken status line.")
    emit.add_argument("--text", help="Optional longer context retained only in local queue/cache state.")
    emit.set_defaults(func=emit_command)

    kokoro = sub.add_parser("kokoro", help="Manage Kokoro assets, dependencies, and config.")
    piper = sub.add_parser("piper", help="Manage the optional verified English Piper voice.")
    piper_sub = piper.add_subparsers(dest="piper_command", required=True)
    piper_install = piper_sub.add_parser("install", description=piper_backend.DISCLOSURE)
    piper_install.add_argument("--accept-license", action="store_true", help="Accept model and runtime licenses.")
    piper_install.set_defaults(func=piper_cli)
    for name in ("status", "verify"):
        piper_sub.add_parser(name).set_defaults(func=piper_cli)
    kokoro_sub = kokoro.add_subparsers(dest="kokoro_command", required=True)
    kokoro_sub.add_parser("status").set_defaults(func=kokoro_status)
    kokoro_sub.add_parser("verify", help="Verify configured files against pinned official assets.").set_defaults(
        func=kokoro_verify
    )
    kokoro_download_parser = kokoro_sub.add_parser(
        "download",
        help="Download pinned official model files and verify their size and SHA-256.",
    )
    kokoro_download_parser.add_argument(
        "--accept-license",
        action="store_true",
        help="Confirm that you reviewed and accept the upstream Apache-2.0 model license.",
    )
    kokoro_download_parser.add_argument(
        "--force",
        action="store_true",
        help="Replace existing files only after the downloaded replacements pass verification.",
    )
    kokoro_download_parser.set_defaults(func=kokoro_download)
    kokoro_sub.add_parser("install-deps").set_defaults(func=kokoro_install_deps)
    kokoro_config = kokoro_sub.add_parser("configure")
    kokoro_config.add_argument("--model-path")
    kokoro_config.add_argument("--voices-path")
    kokoro_config.add_argument("--voice")
    kokoro_config.add_argument("--lang")
    kokoro_config.set_defaults(func=kokoro_configure)

    report = sub.add_parser("support-report", help="Create redacted Markdown for GitHub issues.")
    report.add_argument("--output")
    report.add_argument("--full", action="store_true", help="Summarize events from the full log instead of its tail; free-form details are omitted.")
    report.add_argument("--max-log-bytes", type=int, default=5_000_000, help="Maximum bytes read per log.")
    report.add_argument("--since", help="Only include log lines since this duration, for example 1h, 30m, or 300s.")
    report.set_defaults(func=support_report)

    install = sub.add_parser("install", help="Install hooks for supported agents.")
    install_sub = install.add_subparsers(dest="install_target", required=True)
    install_codex_parser = install_sub.add_parser("codex")
    install_codex_parser.set_defaults(func=install_codex)

    uninstall = sub.add_parser("uninstall", help="Remove installed hooks.")
    uninstall_sub = uninstall.add_subparsers(dest="uninstall_target", required=True)
    uninstall_codex_parser = uninstall_sub.add_parser("codex")
    uninstall_codex_parser.set_defaults(func=uninstall_codex)

    migrate = sub.add_parser("migrate-config", help="Migrate legacy Jarvis Line config.")
    migrate.add_argument("--remove-legacy", action="store_true")
    migrate.set_defaults(func=migrate_config)

    config = sub.add_parser("config", help="Read, edit, and inspect configuration.")
    config_sub = config.add_subparsers(dest="config_command", required=True)
    config_sub.add_parser("patch", help="Merge a settings object from standard input.").set_defaults(func=config_patch)
    get = config_sub.add_parser("get")
    get.add_argument("key", nargs="?")
    get.set_defaults(func=config_get)
    set_cmd = config_sub.add_parser("set")
    set_cmd.add_argument("key")
    set_cmd.add_argument("value")
    set_cmd.set_defaults(func=config_set)
    defaults = config_sub.add_parser("defaults")
    defaults.add_argument("preset", nargs="?", choices=config_contract.UI_OPTIONS["tts"])
    defaults.set_defaults(func=config_defaults)
    schema = config_sub.add_parser("schema")
    schema.add_argument("preset", nargs="?", choices=config_contract.UI_OPTIONS["tts"])
    schema.set_defaults(func=config_schema)
    config_sub.add_parser("contract", help="Print the versioned CLI/app config contract.").set_defaults(
        func=config_contract_command
    )
    profiles = config_sub.add_parser("profile")
    profile_sub = profiles.add_subparsers(dest="profile_command", required=True)
    profile_sub.add_parser("list").set_defaults(func=profile_list)
    profile_save_cmd = profile_sub.add_parser("save")
    profile_save_cmd.add_argument("name")
    profile_save_cmd.set_defaults(func=profile_save)
    profile_use_cmd = profile_sub.add_parser("use")
    profile_use_cmd.add_argument("name")
    profile_use_cmd.set_defaults(func=profile_use)
    profile_delete_cmd = profile_sub.add_parser("delete")
    profile_delete_cmd.add_argument("name")
    profile_delete_cmd.set_defaults(func=profile_delete)
    prefixes = config_sub.add_parser("prefix")
    prefix_sub = prefixes.add_subparsers(dest="prefix_command", required=True)
    prefix_sub.add_parser("list").set_defaults(func=prefix_list)
    prefix_add_cmd = prefix_sub.add_parser("add")
    prefix_add_cmd.add_argument("prefix")
    prefix_add_cmd.set_defaults(func=prefix_add)
    prefix_remove_cmd = prefix_sub.add_parser("remove")
    prefix_remove_cmd.add_argument("prefix")
    prefix_remove_cmd.set_defaults(func=prefix_remove)

    instructions = sub.add_parser("instructions", help="Print, install, or check agent instructions.")
    instructions_sub = instructions.add_subparsers(dest="instructions_command", required=True)
    inst_print = instructions_sub.add_parser("print")
    inst_print.add_argument("target", choices=tuple(INSTRUCTION_FILES.keys()), nargs="?", default="agents")
    inst_print.add_argument("--language", type=parse_language_arg, default="English")
    inst_print.add_argument("--style", choices=("strict", "minimal"), default="strict")
    inst_print.add_argument("--sync-config", action="store_true")
    inst_print.add_argument("--apply-tts", action="store_true")
    inst_print.set_defaults(func=instructions_print)
    inst_install = instructions_sub.add_parser("install")
    inst_install.add_argument("target", choices=tuple(INSTRUCTION_FILES.keys()), nargs="?", default="agents")
    inst_install.add_argument("--language", type=parse_language_arg, default="English")
    inst_install.add_argument("--style", choices=("strict", "minimal"), default="strict")
    inst_install.add_argument("--no-sync-config", dest="sync_config", action="store_false")
    inst_install.add_argument("--apply-tts", action="store_true")
    inst_install.add_argument("--replace", action="store_true")
    inst_install.add_argument("--path")
    inst_install.set_defaults(sync_config=True)
    inst_install.set_defaults(func=instructions_install)
    inst_doctor = instructions_sub.add_parser("doctor")
    inst_doctor.add_argument("target", choices=tuple(INSTRUCTION_FILES.keys()), nargs="?", default="agents")
    inst_doctor.add_argument("--path")
    inst_doctor.set_defaults(func=instructions_doctor)

    tts = sub.add_parser("tts", help="Select, test, and inspect TTS engines.")
    tts_sub = tts.add_subparsers(dest="tts_command", required=True)
    use = tts_sub.add_parser("use")
    use.add_argument("preset", choices=config_contract.UI_OPTIONS["tts"])
    use.add_argument("--command")
    use.add_argument("--player")
    use.add_argument("--mode", choices=("play", "file"))
    use.set_defaults(func=tts_use)
    test = tts_sub.add_parser("test")
    test.add_argument("--text", default="")
    test.set_defaults(func=tts_test)
    caps = tts_sub.add_parser("capabilities")
    caps.add_argument("preset", nargs="?", choices=config_contract.UI_OPTIONS["tts"])
    caps.set_defaults(func=tts_capabilities)

    return parser


def isolate_process_group_if_requested() -> bool:
    requested = os.environ.pop("JARVIS_LINE_ISOLATE_PROCESS_GROUP", "") == "1"
    if not requested or os.name != "posix":
        return True
    try:
        os.setsid()
        return True
    except OSError:
        try:
            os.setpgrp()
            return True
        except OSError:
            print(
                "Jarvis Line could not isolate its app subprocess group.",
                file=sys.stderr,
            )
            return False


def main() -> int:
    if not isolate_process_group_if_requested():
        return 70
    parser = build_parser()
    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
