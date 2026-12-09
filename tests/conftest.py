from pathlib import Path

import pytest


@pytest.fixture
def isolated_jarvis_runtime(tmp_path, monkeypatch):
    from jarvis_line import audio_worker, cli, diagnostics, watcher

    # These paths were bound at import, before pytest provided a private HOME.
    home = Path.home()
    for module, names in (
        (watcher, "CODEX_HOME JARVIS_HOME SESSIONS_ROOT STATE_PATH LATEST_MESSAGES_PATH AUDIO_QUEUE_PATH LOG_PATH LOCK_PATH KOKORO_PY"),
        (audio_worker, "CODEX_HOME JARVIS_HOME HOOKS_DIR TTS_HOME STATE_PATH QUEUE_PATH LOG_PATH LOCK_PATH AUDIO_LOCK_PATH"),
        (audio_worker.ks, "CONFIG_PATH LEGACY_CONFIG_PATH"),
        (diagnostics, "CODEX_HOME TRACE_PATH TRACE_LOCK_PATH"),
        (cli, "CODEX_HOME JARVIS_HOME HOOKS_DIR CONFIG_PATH CONFIG_PROFILES_PATH LEGACY_CONFIG_PATH "
              "HOOKS_JSON STATE_PATH QUEUE_PATH LATEST_PATH WATCHER_LOG_PATH AUDIO_WORKER_LOG_PATH "
              "RUNTIME_LOCK_PATH TTS_HOME KOKORO_VENV KOKORO_PY KOKORO_MODEL KOKORO_VOICES"),
    ):
        for name in names.split():
            monkeypatch.setattr(module, name, tmp_path / getattr(module, name).relative_to(home))
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("USERPROFILE", str(tmp_path))
    monkeypatch.delenv("CODEX_THREAD_ID", raising=False)
    monkeypatch.delenv(audio_worker.INSTANCE_ENV, raising=False)
