#!/usr/bin/env python3
import json
import os
import platform
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import weakref
import uuid
from collections.abc import Callable
from contextlib import contextmanager
from pathlib import Path
from typing import Any

if __name__ == "__main__" and not __package__:
    # Use the launching installation's code even if the audio venv contains an older CLI.
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from jarvis_line import cleanup, completion_chime, diagnostics, kokoro_say as ks, piper_backend
from jarvis_line import native_core, runtime
from jarvis_line.queue_policy import (
    attention_cancellation_key,
    dequeue_next,
    is_attention_phase,
    is_final_phase,
    prune_attention_cancellations,
)


CODEX_HOME = Path.home() / ".codex"
JARVIS_HOME = Path.home() / ".jarvis-line"
HOOKS_DIR = CODEX_HOME / "hooks"
TTS_HOME = JARVIS_HOME / "tts"
QUEUE_PATH = HOOKS_DIR / "jarvis_line_audio_queue.json"
STATE_PATH = HOOKS_DIR / ".jarvis_line_state.json"
LOG_PATH = HOOKS_DIR / "jarvis_line_audio_worker.log"
LOCK_PATH = HOOKS_DIR / ".jarvis_line.lock"
AUDIO_LOCK_PATH = HOOKS_DIR / ".jarvis_line_audio.lock"

QUEUE_STALE_SECONDS = 90
ATTENTION_CANCELLATION_MAX_ENTRIES = 64
WORKER_HEARTBEAT_SECONDS = 5.0
IDLE_SLEEP_SECONDS = 0.2
LOG_ROTATE_BYTES = 2 * 1024 * 1024
_SPEAKER = None
_PROCESS_LOCKS_GUARD = threading.Lock()
_PROCESS_LOCKS = weakref.WeakValueDictionary()


try:
    import fcntl
except Exception:
    fcntl = None

try:
    import msvcrt
except Exception:
    msvcrt = None


def _prepare_windows_lock_file(lock_file) -> None:
    lock_file.seek(0, os.SEEK_END)
    if lock_file.tell() == 0:
        lock_file.write(b"\0")
        lock_file.flush()
    lock_file.seek(0)


def _try_windows_file_lock(lock_file) -> bool:
    _prepare_windows_lock_file(lock_file)
    try:
        msvcrt.locking(lock_file.fileno(), msvcrt.LK_NBLCK, 1)
    except OSError:
        return False
    return True


def _release_windows_file_lock(lock_file) -> None:
    lock_file.seek(0)
    msvcrt.locking(lock_file.fileno(), msvcrt.LK_UNLCK, 1)


def _process_lock_for(path: Path):
    key = path.expanduser().resolve()
    with _PROCESS_LOCKS_GUARD:
        lock = _PROCESS_LOCKS.get(key)
        if lock is None:
            lock = threading.Lock()
            _PROCESS_LOCKS[key] = lock
        return lock


def rotate_log_if_needed() -> None:
    try:
        if not LOG_PATH.exists() or LOG_PATH.stat().st_size < LOG_ROTATE_BYTES:
            return
        rotated = LOG_PATH.with_suffix(LOG_PATH.suffix + ".1")
        rotated.unlink(missing_ok=True)
        os.replace(LOG_PATH, rotated)
    except Exception:
        pass


def append_log(message: str) -> None:
    try:
        HOOKS_DIR.mkdir(parents=True, exist_ok=True)
        rotate_log_if_needed()
        with LOG_PATH.open("a", encoding="utf-8") as f:
            f.write(f"{time.time():.3f} {message}\n")
    except Exception:
        pass


@contextmanager
def file_lock(path: Path):
    with _process_lock_for(path):
        with _file_lock_without_process_guard(path):
            yield


@contextmanager
def _file_lock_without_process_guard(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    if fcntl is None and msvcrt is not None:
        with path.open("a+b") as lock_file:
            while not _try_windows_file_lock(lock_file):
                time.sleep(0.05)
            try:
                yield
            finally:
                _release_windows_file_lock(lock_file)
        return
    if fcntl is None:
        lock_dir = path.with_name(path.name + ".d")
        while True:
            try:
                lock_dir.mkdir()
                break
            except FileExistsError:
                time.sleep(0.05)
        try:
            yield
        finally:
            try:
                lock_dir.rmdir()
            except OSError:
                pass
        return
    with path.open("a+", encoding="utf-8") as lock_file:
        if fcntl is not None:
            fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
        try:
            yield
        finally:
            if fcntl is not None:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_UN)


@contextmanager
def try_file_lock(path: Path):
    """Acquire a runtime lock once and report contention without waiting."""
    process_lock = _process_lock_for(path)
    if not process_lock.acquire(blocking=False):
        yield False
        return
    try:
        with _try_file_lock_without_process_guard(path) as acquired:
            yield acquired
    finally:
        process_lock.release()


@contextmanager
def _try_file_lock_without_process_guard(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    if fcntl is None and msvcrt is not None:
        with path.open("a+b") as lock_file:
            if not _try_windows_file_lock(lock_file):
                yield False
                return
            try:
                yield True
            finally:
                _release_windows_file_lock(lock_file)
        return
    if fcntl is None:
        lock_dir = path.with_name(path.name + ".d")
        try:
            lock_dir.mkdir()
        except FileExistsError:
            yield False
            return
        try:
            yield True
        finally:
            try:
                lock_dir.rmdir()
            except OSError:
                pass
        return

    with path.open("a+", encoding="utf-8") as lock_file:
        try:
            fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield False
            return
        try:
            yield True
        finally:
            fcntl.flock(lock_file.fileno(), fcntl.LOCK_UN)


def load_json(path: Path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return default


def save_json_unlocked(path: Path, data) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(data, ensure_ascii=False, indent=2)
    tmp_name = ""
    try:
        with tempfile.NamedTemporaryFile(
            "w",
            encoding="utf-8",
            dir=path.parent,
            prefix=f".{path.name}.",
            suffix=".tmp",
            delete=False,
        ) as f:
            f.write(payload)
            f.write("\n")
            tmp_name = f.name
        os.replace(tmp_name, path)
    except Exception:
        if tmp_name:
            Path(tmp_name).unlink(missing_ok=True)
        raise


def update_json(path: Path, default, mutator, lock_path: Path | None = None) -> Any:
    with file_lock(lock_path or LOCK_PATH):
        data = load_json(path, default)
        result = mutator(data)
        save_json_unlocked(path, data)
        return result


def drop_stale_jobs(jobs: list[dict[str, Any]], now_ms: int) -> list[dict[str, Any]]:
    stale_before = now_ms - QUEUE_STALE_SECONDS * 1000
    return [
        job
        for job in jobs
        if int(job.get("enqueued_ts_ms") or 0) >= stale_before
        and (
            not int(job.get("expires_ts_ms") or 0)
            or int(job.get("expires_ts_ms") or 0) > now_ms
        )
    ]


class RuntimeRevoked(Exception):
    pass


def dequeue_audio_job(instance: str | None = None) -> dict[str, Any] | None:
    """Claim one job under the runtime lock; later revocation applies to the next claim."""
    now_ms = int(time.time() * 1000)

    def mutate(queue):
        if instance is not None and not owns_instance(load_json(STATE_PATH, {}), "__audio_worker__", instance):
            raise RuntimeRevoked
        jobs = drop_stale_jobs(list(queue.get("jobs") or []), now_ms)
        job, remaining, last_session_key = dequeue_next(
            jobs,
            str(queue.get("last_session_key") or ""),
            now_ms=now_ms,
        )
        queue["jobs"] = remaining
        queue["last_session_key"] = last_session_key
        queue["updated_ts_ms"] = now_ms
        return job

    return update_json(QUEUE_PATH, {"jobs": []}, mutate)


def prepare_worker_exit_if_queue_empty(instance: str) -> bool:
    """Release the worker slot under the same lock that confirms the queue is empty."""
    now_ms = int(time.time() * 1000)
    with file_lock(LOCK_PATH):
        state = load_json(STATE_PATH, {})
        if not owns_instance(state, "__audio_worker__", instance):
            return True
        queue = load_json(QUEUE_PATH, {"jobs": []})
        if not isinstance(queue, dict):
            queue = {"jobs": []}
        jobs = drop_stale_jobs(list(queue.get("jobs") or []), now_ms)
        queue["jobs"] = jobs
        queue["updated_ts_ms"] = now_ms
        save_json_unlocked(QUEUE_PATH, queue)
        if jobs:
            return False

        del state["__audio_worker__"]
        save_json_unlocked(STATE_PATH, state)
        return True


def attention_job_is_cancelled(job: dict[str, Any]) -> bool:
    if not is_attention_phase(str(job.get("phase") or "")):
        return False
    cancellation_key = attention_cancellation_key(
        job.get("session_key"),
        job.get("attention_type"),
        job.get("correlation_token"),
    )
    if not cancellation_key:
        return False
    now_ms = int(time.time() * 1000)
    try:
        with file_lock(LOCK_PATH):
            queue = load_json(QUEUE_PATH, {"jobs": []})
            if not isinstance(queue, dict):
                return False
            stored = queue.get("attention_cancellations")
            cancellations = prune_attention_cancellations(
                stored,
                now_ms - QUEUE_STALE_SECONDS * 1000,
                ATTENTION_CANCELLATION_MAX_ENTRIES,
            )
            if cancellations != stored:
                queue["attention_cancellations"] = cancellations
                queue["updated_ts_ms"] = now_ms
                save_json_unlocked(QUEUE_PATH, queue)
            return cancellation_key in cancellations
    except Exception as exc:
        append_log(f"cancel-check-error reason={exc.__class__.__name__}")
        return False


INSTANCE_ENV = "JARVIS_LINE_INSTANCE"


def instance_record(pid: int, mode: str, instance: str) -> dict:
    now = time.time()
    return {"pid": pid, "mode": mode, "instance": instance,
            "started_ts": int(now), "heartbeat_ts_ms": int(now * 1000)}


def owns_instance(state: dict, key: str, instance: str) -> bool:
    record = state.get(key) if isinstance(state, dict) else None
    return (isinstance(record, dict) and record.get("pid") == os.getpid()
            and record.get("instance") == instance and not record.get("retiring")
            and not (state.get("__runtime__") or {}).get("stopped"))


def enter_instance(key: str, mode: str, path: Path, lock: Path) -> str | None:
    expected = os.environ.pop(INSTANCE_ENV, None)
    with file_lock(lock):
        state = load_json(path, {})
        if expected is not None:
            # The launcher publishes the child PID and nonce under this same lock.
            return expected if owns_instance(state, key, expected) else None
        if not isinstance(state, dict) or (state.get("__runtime__") or {}).get("stopped"):
            return None
        record = state.get(key)
        if isinstance(record, dict) and cleanup.process_liveness(record.get("pid")) is not False:
            return None
        instance = uuid.uuid4().hex
        state[key] = instance_record(os.getpid(), mode, instance)
        save_json_unlocked(path, state)
        return instance


def refresh_instance(key: str, instance: str, path: Path, lock: Path) -> bool:
    with file_lock(lock):
        state = load_json(path, {})
        if not owns_instance(state, key, instance):
            return False
        state[key]["heartbeat_ts_ms"] = int(time.time() * 1000)
        save_json_unlocked(path, state)
        return True


def release_instance(key: str, instance: str, path: Path, lock: Path) -> None:
    with file_lock(lock):
        state = load_json(path, {})
        record = state.get(key)
        if isinstance(record, dict) and record.get("pid") == os.getpid() and record.get("instance") == instance:
            del state[key]
            save_json_unlocked(path, state)


def run_instance(key, mode, path, lock, run, *args) -> int:
    instance = enter_instance(key, mode, path, lock)
    if instance is None:
        return 0
    try:
        return run(instance, *args)
    finally:
        release_instance(key, instance, path, lock)


def current_rss_mb() -> float | None:
    if os.name == "nt":
        return None
    measured = native_core.resident_mb(os.getpid())
    if measured is not None:
        return measured
    try:
        out = subprocess.check_output(
            ["ps", "-o", "rss=", "-p", str(os.getpid())],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip()
        return int(out) / 1024 if out else None
    except Exception:
        return None


def configured_positive_float(cfg: dict[str, Any], key: str, default: float) -> float:
    try:
        value = float(cfg.get(key, default))
    except Exception:
        return default
    return value if value > 0 else 0.0


def worker_idle_exit_seconds(cfg: dict[str, Any] | None = None) -> float:
    return configured_positive_float(cfg or ks.load_config(), "audio_worker_idle_exit_seconds", 300.0)


def worker_max_rss_mb(cfg: dict[str, Any] | None = None) -> float:
    return configured_positive_float(cfg or ks.load_config(), "audio_worker_max_rss_mb", 768.0)


def rss_limit_exceeded(cfg: dict[str, Any] | None = None) -> tuple[bool, float | None, float]:
    limit_mb = worker_max_rss_mb(cfg)
    rss_mb = current_rss_mb()
    return bool(limit_mb and rss_mb is not None and rss_mb > limit_mb), rss_mb, limit_mb


def ensure_speaker(preload_voice: bool = False):
    cfg = ks.load_config()
    global _SPEAKER
    if _SPEAKER is None:
        started = time.perf_counter()
        model_path = Path(cfg.get("model_path", ""))
        voices_path = Path(cfg.get("voices_path", ""))
        engine = ks.Kokoro(str(model_path), str(voices_path))
        _SPEAKER = {"config": cfg, "engine": engine, "voice_cache": {}}
        append_log(f"speaker-init duration_ms={(time.perf_counter() - started) * 1000:.0f}")
    if preload_voice:
        speaker = _SPEAKER
        voice_spec = str(speaker["config"].get("voice", "bm_george:70,bm_lewis:30"))
        voice_cache = speaker["voice_cache"]
        if voice_spec not in voice_cache:
            started = time.perf_counter()
            voice_cache[voice_spec] = ks.build_voice_tensor(speaker["engine"], voice_spec)
            append_log(f"voice-warm voice={voice_spec} duration_ms={(time.perf_counter() - started) * 1000:.0f}")
    return _SPEAKER


def warm_tts_if_configured() -> None:
    cfg = ks.load_config()
    if cfg.get("speech_enabled") is False:
        return
    if cfg.get("warm_tts") is False:
        return
    backend = str(cfg.get("tts") or "kokoro").strip().lower()
    if backend != "kokoro":
        return
    try:
        speaker = ensure_speaker(preload_voice=True)
        voice_spec = str(speaker["config"].get("voice", "bm_george:70,bm_lewis:30"))
        voice = speaker["voice_cache"][voice_spec]
        warm_text = str(cfg.get("warm_tts_text") or "Ready.").strip() or "Ready."
        lang = str(cfg.get("lang", "en-gb"))
        speed = float(cfg.get("speed", 1.08))
        metrics = ks.warm_stream(speaker["engine"], warm_text, voice, lang, speed)
        first_chunk_ms = metrics.get("first_chunk_ms") if isinstance(metrics, dict) else None
        if first_chunk_ms is not None:
            append_log(f"stream-warm first_chunk_ms={float(first_chunk_ms):.0f}")
        append_log("tts-warm-ready backend=kokoro")
    except Exception as exc:
        append_log(f"tts-warm-error backend=kokoro reason={exc.__class__.__name__}")


def cancellation_requested(check: Callable[[], bool] | None) -> bool:
    if check is None:
        return False
    try:
        return bool(check())
    except Exception as exc:
        append_log(f"cancel-check-error reason={exc.__class__.__name__}")
        return False


def play_final_chime(cfg: dict[str, Any]) -> bool:
    path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            prefix="jarvis_line_final_",
            suffix=".wav",
            delete=False,
        ) as output:
            path = Path(output.name)
            output.write(
                completion_chime.wav_bytes(cfg.get("final_chime_volume", 1.0))
            )
        current = ks.load_config()
        require_playback(current, "final")
        if current.get("final_chime_enabled", True) is False:
            return False
        if not ks.spawn_player(path, 1.0):
            raise RuntimeError("final chime playback failed")
        return True
    finally:
        if path is not None:
            path.unlink(missing_ok=True)


class PlaybackSkipped(Exception):
    """Current preferences no longer permit this queued job."""


def require_playback(cfg: dict[str, Any], phase: str) -> None:
    # The watcher imports the worker; reuse its enqueue policy after module initialization.
    from jarvis_line.watcher import quiet_day_active, quiet_hours_active, speak_mode_allows

    if cfg.get("speech_enabled") is False:
        raise PlaybackSkipped("speech_disabled")
    if is_attention_phase(phase) and not cfg.get("attention_enabled", False):
        raise PlaybackSkipped("attention_disabled")
    if not speak_mode_allows(phase or "final", cfg):
        raise PlaybackSkipped("speak_mode")
    if quiet_day_active(cfg):
        raise PlaybackSkipped("quiet_day")
    if quiet_hours_active(cfg):
        raise PlaybackSkipped("quiet_hours")


def speak_line(
    line: str,
    should_cancel: Callable[[], bool] | None = None,
    *,
    phase: str = "",
    on_start: Callable[[dict[str, Any]], None] | None = None,
) -> bool:
    if not line:
        return False

    def recheck() -> bool:
        require_playback(ks.load_config(), phase)
        return cancellation_requested(should_cancel)

    with file_lock(AUDIO_LOCK_PATH):
        if cancellation_requested(should_cancel):
            return False
        started = time.perf_counter()
        cfg = ks.load_config()
        require_playback(cfg, phase)
        backend = str(cfg.get("tts") or "kokoro").strip().lower()
        if on_start:
            on_start(cfg)
        if is_final_phase(phase) and cfg.get("final_chime_enabled", True) is not False:
            chime_started = time.perf_counter()
            try:
                if play_final_chime(cfg):
                    append_log(
                        "final-chime-done "
                        f"duration_ms={(time.perf_counter() - chime_started) * 1000:.0f}"
                    )
            except PlaybackSkipped:
                raise
            except Exception as exc:
                append_log(f"final-chime-error reason={exc.__class__.__name__}")
        try:
            if not speak_with_backend(line, cfg, backend, recheck):
                return False
            append_log(
                f"backend-done backend={backend} "
                f"duration_ms={(time.perf_counter() - started) * 1000:.0f}"
            )
            return True
        except (piper_backend.PlaybackStarted, PlaybackSkipped):
            raise
        except Exception as exc:
            cfg = ks.load_config()
            require_playback(cfg, phase)
            fallback = str(cfg.get("fallback_tts") or "").strip().lower()
            if not fallback or fallback == backend:
                raise
            append_log(f"backend-fallback from={backend} to={fallback} reason={exc.__class__.__name__}")
            if cancellation_requested(should_cancel):
                return False
            fallback_cfg = dict(cfg)
            fallback_cfg["tts"] = fallback
            if not speak_with_backend(line, fallback_cfg, fallback, recheck):
                return False
            append_log(
                f"backend-done backend={fallback} fallback_from={backend} "
                f"duration_ms={(time.perf_counter() - started) * 1000:.0f}"
            )
            return True


def speak_with_backend(
    line: str,
    cfg: dict[str, Any],
    backend: str,
    should_cancel: Callable[[], bool],
) -> bool:
    if backend == "piper":
        if should_cancel():
            return False
        managed = piper_backend.uses_managed(cfg)
        volume = float(cfg.get("volume", 0.7))
        if not 0 < volume <= 1:
            return False

        if sys.platform == "darwin":
            if piper_backend.synthesize(line, None, volume, managed=managed, cancel=should_cancel):
                return True
            if should_cancel():
                return False
        temp_dir = Path(cfg.get("temp_dir", TTS_HOME / "generated"))
        temp_dir.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(prefix="piper_", suffix=".wav", dir=temp_dir, delete=False) as wav:
            path = Path(wav.name)
        played = False
        try:
            piper_backend.synthesize(line, path, volume, managed=managed)
            if should_cancel():
                return False
            if not ks.spawn_player(path, 1.0):
                raise piper_backend.PlaybackStarted("Piper WAV playback failed; not replaying")
            played = True
            return True
        finally:
            if not played or cfg.get("delete_after_play", True):
                path.unlink(missing_ok=True)
    if backend == "command":
        return speak_command(line, cfg, should_cancel)
    if backend == "system":
        if should_cancel():
            return False
        speak_system(line, cfg)
        return True
    if backend == "macos":
        if should_cancel():
            return False
        speak_macos(line, cfg)
        return True
    speaker = ensure_speaker()
    voice_spec = str(speaker["config"].get("voice", "bm_george:70,bm_lewis:30"))
    voice_cache = speaker["voice_cache"]
    if voice_spec not in voice_cache:
        voice_cache[voice_spec] = ks.build_voice_tensor(speaker["engine"], voice_spec)
    if should_cancel():
        return False

    playback_mode = str(speaker["config"].get("playback_mode", "stream")).strip().lower()
    volume = float(speaker["config"].get("volume", 0.7))
    lang = str(speaker["config"].get("lang", "en-gb"))
    speed = float(speaker["config"].get("speed", 1.08))
    voice = voice_cache[voice_spec]

    if playback_mode == "stream":
        try:
            metrics = ks.play_stream(
                speaker["engine"], line, voice, lang, speed, volume
            ) or {}
            first_chunk_ms = (
                metrics.get("first_chunk_ms") if isinstance(metrics, dict) else None
            )
            if first_chunk_ms is not None:
                append_log(f"stream-played first_chunk_ms={float(first_chunk_ms):.0f}")
            return True
        except Exception as exc:
            append_log(f"stream-fallback reason={exc.__class__.__name__}")
            fallback_mode = str(
                speaker["config"].get("fallback_playback_mode", "tempfile")
            ).strip().lower()
            if fallback_mode != "tempfile":
                raise
            if should_cancel():
                return False

    temp_dir = Path(speaker["config"].get("temp_dir", str(TTS_HOME / "generated")))
    filename = f"kokoro_{int(time.time() * 1000)}.wav"
    out_path = temp_dir / filename
    ks.synthesize_to_file(speaker["engine"], line, voice, lang, speed, out_path)
    keep_file = False
    try:
        if should_cancel():
            return False
        keep_file = not speaker["config"].get("delete_after_play", True)
        ks.spawn_player(out_path, volume)
    finally:
        if not keep_file:
            out_path.unlink(missing_ok=True)
    return True


def format_command_parts(parts: list[str], line: str, output_path: Path | None = None) -> list[str]:
    output = str(output_path or "")
    return [
        str(part)
        .replace("{text}", line)
        .replace("{text_json}", json.dumps(line, ensure_ascii=False))
        .replace("{output}", output)
        for part in parts
    ]


def command_parts(value: Any) -> list[str]:
    if isinstance(value, list):
        return [str(part) for part in value]
    if isinstance(value, str):
        return shlex.split(value)
    return []


def speak_command(line: str, cfg: dict[str, Any], should_cancel: Callable[[], bool]) -> bool:
    mode = str(cfg.get("command_mode") or "play").strip().lower()
    timeout = float(cfg.get("command_timeout_seconds") or 60)
    retries = int(cfg.get("command_retries") or 0)
    cwd = str(cfg.get("command_cwd") or "") or None
    env = os.environ.copy()
    extra_env = cfg.get("command_env") or {}
    if isinstance(extra_env, dict):
        env.update({str(key): str(value) for key, value in extra_env.items()})
    command = command_parts(cfg.get("command"))
    if not command:
        raise RuntimeError("command backend requires command")
    attempts = max(1, retries + 1)
    last_error: Exception | None = None
    for attempt in range(attempts):
        if should_cancel():
            return False
        try:
            return run_command_backend(line, cfg, command, mode, timeout, cwd, env, should_cancel)
        except PlaybackSkipped:
            raise
        except Exception as exc:
            last_error = exc
            append_log(f"command-attempt-error attempt={attempt + 1} reason={exc.__class__.__name__}")
            if attempt + 1 < attempts:
                time.sleep(0.25)
    if last_error:
        raise last_error
    return False


def run_command_backend(
    line: str,
    cfg: dict[str, Any],
    command: list[str],
    mode: str,
    timeout: float,
    cwd: str | None,
    env: dict[str, str],
    should_cancel: Callable[[], bool],
) -> bool:
    if mode == "file":
        temp_dir = Path(cfg.get("temp_dir", str(TTS_HOME / "generated")))
        temp_dir.mkdir(parents=True, exist_ok=True)
        suffix = str(cfg.get("command_output_suffix") or ".wav")
        output_path = temp_dir / f"jarvis_line_{int(time.time() * 1000)}{suffix}"
        subprocess.run(format_command_parts(command, line, output_path), check=True, timeout=timeout, cwd=cwd, env=env)
        player = command_parts(cfg.get("player"))
        try:
            if player:
                if should_cancel():
                    return False
                subprocess.run(format_command_parts(player, line, output_path), check=True, timeout=timeout, cwd=cwd, env=env)
        finally:
            if cfg.get("delete_after_play", True):
                output_path.unlink(missing_ok=True)
        return True
    subprocess.run(format_command_parts(command, line), check=True, timeout=timeout, cwd=cwd, env=env)
    return True


def native_say(line: str, voice: str, rate: str) -> bool:
    prefix = Path(sys.prefix)
    if not runtime.bundled() or not (prefix / "lib/libjarvis_line_native.dylib").is_file():
        return False
    cmd = [str(prefix / "bin/jarvis-line"), "native-speech-test", "--stdin", voice, rate]
    try:
        # Allow the native deadline to reap say before timing out the wrapper.
        subprocess.run(cmd, input=line, encoding="utf-8", check=True, timeout=65)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        raise piper_backend.PlaybackStarted("native system speech failed; not replaying") from exc
    return True


def speak_macos(line: str, cfg: dict[str, Any]) -> None:
    voice = str(cfg.get("macos_voice") or "Daniel")
    rate = str(cfg.get("macos_rate") or 185)
    if native_say(line, voice, rate):
        return
    subprocess.run(["say", "-v", voice, "-r", rate], input=line, text=True, check=True, timeout=60)


def speak_system(line: str, cfg: dict[str, Any]) -> None:
    system = platform.system()
    rate = cfg.get("system_rate")
    voice = cfg.get("system_voice")
    volume = int(float(cfg.get("volume", 0.7)) * 100)
    parsed_rate = int(float(rate)) if rate is not None else None
    if system == "Darwin":
        if native_say(line, str(voice or ""), "" if parsed_rate is None else str(parsed_rate)):
            return
        cmd = ["say"]
        if voice:
            cmd.extend(["-v", str(voice)])
        if parsed_rate is not None:
            cmd.extend(["-r", str(parsed_rate)])
        subprocess.run(cmd, input=line, text=True, check=True, timeout=60)
        return
    if system == "Windows":
        shell = shutil.which("powershell") or shutil.which("pwsh")
        if not shell:
            raise RuntimeError("system TTS requires PowerShell on Windows")
        script = (
            "Add-Type -AssemblyName System.Speech; "
            "$s=New-Object System.Speech.Synthesis.SpeechSynthesizer; "
            f"$s.Volume={volume}; "
            f"$s.Rate={parsed_rate if parsed_rate is not None else 0}; "
            "$s.Speak([Console]::In.ReadToEnd())"
        )
        subprocess.run([shell, "-NoProfile", "-Command", script], input=line, text=True, check=True, timeout=60)
        return
    for name in ("spd-say", "espeak-ng", "espeak"):
        path = shutil.which(name)
        if not path:
            continue
        if name == "spd-say":
            cmd = [path]
            if voice:
                cmd.extend(["-o", str(voice)])
            if parsed_rate is not None:
                cmd.extend(["-r", str(parsed_rate)])
            # spd-say accepts a positional message; pipe mode is not a plain-text channel.
            subprocess.run([*cmd, "--", line], check=True, timeout=60)
        else:
            cmd = [path]
            if voice:
                cmd.extend(["-v", str(voice)])
            if parsed_rate is not None:
                cmd.extend(["-s", str(parsed_rate)])
            subprocess.run([*cmd, "--stdin"], input=line, text=True, check=True, timeout=60)
        return
    raise RuntimeError("system TTS requires spd-say, espeak-ng, or espeak on Linux")


def run_worker() -> int:
    return run_instance("__audio_worker__", "audio", STATE_PATH, LOCK_PATH, _run_worker)


def _run_worker(instance: str) -> int:
    key = "__audio_worker__"
    append_log("worker-start")
    diagnostics.record_event("worker_started", pid=os.getpid())
    warm_tts_if_configured()
    exceeded, rss_mb, limit_mb = rss_limit_exceeded()
    rss_exit_details: tuple[float | None, float] | None = (
        (rss_mb, limit_mb) if exceeded else None
    )
    last_heartbeat = 0.0
    idle_since = time.time()
    while True:
        now = time.time()
        if now - last_heartbeat >= WORKER_HEARTBEAT_SECONDS:
            if not refresh_instance(key, instance, STATE_PATH, LOCK_PATH):
                return 0
            last_heartbeat = now

        try:
            job = dequeue_audio_job(instance)
        except RuntimeRevoked:
            return 0
        if not job:
            if rss_exit_details is not None:
                if not prepare_worker_exit_if_queue_empty(instance):
                    continue
                rss_mb, limit_mb = rss_exit_details
                append_log(f"worker-rss-drained-exit rss_mb={rss_mb:.0f} limit_mb={limit_mb:.0f}")
                diagnostics.record_event("worker_rss_exit", rss_mb=rss_mb, limit_mb=limit_mb)
                return 0
            idle_exit_seconds = worker_idle_exit_seconds()
            if idle_exit_seconds and now - idle_since >= idle_exit_seconds:
                if not prepare_worker_exit_if_queue_empty(instance):
                    continue
                append_log(f"worker-idle-exit idle_seconds={now - idle_since:.0f}")
                diagnostics.record_event("worker_idle_exit", idle_seconds=round(now - idle_since, 1))
                return 0
            time.sleep(IDLE_SLEEP_SECONDS)
            continue

        idle_since = time.time()
        line = str(job.get("jarvis_line") or "").strip()
        phase = str(job.get("phase") or "")
        session_key = str(job.get("session_key") or "")
        message_id = str(job.get("message_id") or "")
        enqueued_ts_ms = int(job.get("enqueued_ts_ms") or 0)
        expires_ts_ms = int(job.get("expires_ts_ms") or 0)
        queue_delay_ms = max(0, int(time.time() * 1000) - enqueued_ts_ms) if enqueued_ts_ms else 0
        if not line:
            append_log("job-skip empty-line")
            continue
        if expires_ts_ms and expires_ts_ms <= int(time.time() * 1000):
            append_log(f"job-skip expired phase={phase}")
            diagnostics.record_event(
                "expired",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                attention_type=job.get("attention_type"),
            )
            continue
        if attention_job_is_cancelled(job):
            append_log(f"job-skip cancelled phase={phase}")
            diagnostics.record_event(
                "cancelled",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                attention_type=job.get("attention_type"),
            )
            continue
        def record_start(cfg):
            context = diagnostics.runtime_log_context(
                session_key=session_key,
                line=line,
                include_content=bool(cfg.get("debug_content_logging", False)),
            )
            append_log(f"job-speak phase={phase} queue_delay_ms={queue_delay_ms} {context}".rstrip())
            diagnostics.record_event(
                "speaking",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                queue_delay_ms=queue_delay_ms,
                backend=str(cfg.get("tts") or "kokoro"),
            )

        started = time.perf_counter()
        try:
            played = speak_line(
                line,
                (lambda: attention_job_is_cancelled(job)) if is_attention_phase(phase) else None,
                phase=phase,
                on_start=record_start,
            )
            if played is False:
                append_log(f"job-skip cancelled-before-play phase={phase}")
                diagnostics.record_event(
                    "cancelled",
                    session_key=session_key,
                    message_id=message_id,
                    phase=phase,
                    attention_type=job.get("attention_type"),
                )
                continue
            duration_ms = (time.perf_counter() - started) * 1000
            append_log(f"job-done phase={phase} duration_ms={duration_ms:.0f}")
            diagnostics.record_event(
                "completed",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                duration_ms=round(duration_ms),
            )
        except PlaybackSkipped as exc:
            append_log(f"job-skip reason={exc} phase={phase}")
            diagnostics.record_event(
                "skipped",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                attention_type=job.get("attention_type"),
                reason=str(exc),
            )
        except Exception as exc:
            append_log(f"job-error reason={exc.__class__.__name__}")
            diagnostics.record_event(
                "failed",
                session_key=session_key,
                message_id=message_id,
                phase=phase,
                reason=exc.__class__.__name__,
            )
        finally:
            refresh_instance(key, instance, STATE_PATH, LOCK_PATH)
            exceeded, rss_mb, limit_mb = rss_limit_exceeded()
            if exceeded:
                rss_exit_details = (rss_mb, limit_mb)
            idle_since = time.time()


if __name__ == "__main__":
    raise SystemExit(run_worker())
