import argparse
import subprocess
import sys
import venv
from pathlib import Path
from types import SimpleNamespace

import pytest

from jarvis_line import cli, watcher


@pytest.fixture
def bundle(tmp_path, monkeypatch):
    root = tmp_path / "Jarvis Line.app" / "Contents" / "Resources" / "runtime"
    (root / "bin").mkdir(parents=True)
    (root / ".jarvis-line-bundled").touch()
    monkeypatch.setattr(sys, "prefix", str(root))
    return root


def test_bundled_hooks_use_current_runtime_not_existing_kokoro(bundle, tmp_path, monkeypatch):
    stale = tmp_path / "python"
    stale.touch()
    monkeypatch.setattr(cli, "KOKORO_PY", stale)
    for hook, target in ((cli.hook_command_string(), ["jarvis_line.watcher", "--launch"]),
                         (cli.permission_hook_command_string(), ["jarvis_line.codex_hook"])):
        assert hook == cli._format_codex_hook([str(bundle / "bin/python3"), "-I", "-B", "-m", *target])


@pytest.mark.parametrize("command", ["install", "apply"])
def test_bundle_updates_never_reach_pip_or_network(command, bundle, monkeypatch, capsys):
    monkeypatch.setattr(cli, "load_effective_config", lambda: pytest.fail("must stop before update"))
    args = cli.build_parser().parse_args(["update", command])
    assert args.func(args) != 0
    assert "DMG" in capsys.readouterr().out


def test_setup_waits_only_for_an_installed_hook_with_no_sessions_or_work(tmp_path, monkeypatch):
    monkeypatch.setattr(cli, "CONFIG_PATH", tmp_path / "config.json")
    monkeypatch.setattr(cli, "HOOKS_JSON", tmp_path / "hooks.json")
    monkeypatch.setattr(cli, "QUEUE_PATH", tmp_path / "queue.json")
    monkeypatch.setattr(watcher, "SESSIONS_ROOT", tmp_path / "sessions")
    monkeypatch.setattr(cli, "launch_runtime", lambda *_: 0)
    monkeypatch.setattr(cli, "system_tts_ready", lambda: (True, "system"))
    plan = cli.setup_flow.SetupPlan.from_mapping(dict(version=1, language="English",
        tts="system", speak_mode="final_only", agent_target="codex", instruction_scope="global"))
    assert not cli.apply_setup_plan(plan, json_mode=True)["ok"]
    cli.save_json(cli.HOOKS_JSON, {"hooks": {"SessionStart": [{"hooks": [{"type": "command",
        "command": cli.hook_command_string()}]}]}})
    result = cli.apply_setup_plan(plan, json_mode=True)
    assert result["ok"]
    step = result["steps"][-1]
    assert step["status"] == "waiting-for-codex-session"
    assert step["result"]["runtime_ok"] is False
    cli.save_json(cli.QUEUE_PATH, {"jobs": [{}]})
    assert not cli.apply_setup_plan(plan, json_mode=True)["ok"]
    cli.save_json(cli.QUEUE_PATH, {"jobs": []})
    watcher.SESSIONS_ROOT.mkdir()
    (watcher.SESSIONS_ROOT / "session.jsonl").touch()
    assert not cli.apply_setup_plan(plan, json_mode=True)["ok"]


def test_bind_managed_venv_imports_current_package_without_pythonpath(tmp_path, monkeypatch):
    root = tmp_path / "managed"
    venv.EnvBuilder(with_pip=False).create(root)
    python = root / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    monkeypatch.setattr(cli, "KOKORO_VENV", root)
    monkeypatch.setattr(cli, "KOKORO_PY", python)
    cli.bind_kokoro_package()
    result = subprocess.check_output([str(python), "-IB", "-c",
        "import jarvis_line; print(jarvis_line.__file__)"], cwd=tmp_path, text=True)
    assert Path(result.strip()).resolve().parent == cli.PACKAGE_DIR


@pytest.mark.parametrize("backend", ["kokoro", "system", "command"])
def test_worker_uses_bundle_code_and_only_needs_venv_for_kokoro(bundle, tmp_path, monkeypatch, backend):
    python = tmp_path / "venv-python"
    python.touch()
    monkeypatch.setattr(watcher, "KOKORO_PY", python)
    monkeypatch.setattr(watcher, "runtime_config", lambda: {"tts": backend})
    monkeypatch.setattr(watcher, "STATE_PATH", tmp_path / "state.json")
    monkeypatch.setattr(watcher, "LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(watcher, "LOG_PATH", tmp_path / "worker.log")
    calls = []
    monkeypatch.setattr(subprocess, "Popen",
                        lambda cmd, **kw: calls.append(cmd) or SimpleNamespace(pid=42))
    watcher.launch_audio_worker()
    interpreter = python if backend == "kokoro" else bundle / "bin/python3"
    assert calls == [[str(interpreter), "-I", "-B", str(watcher.WORKER_PATH)]]


def test_external_voice_test_keeps_installed_module_entry(monkeypatch):
    monkeypatch.setattr(cli, "load_effective_config", lambda: {"tts": "kokoro"})
    calls = []
    monkeypatch.setattr(subprocess, "run",
                        lambda cmd, **kw: calls.append(cmd) or SimpleNamespace(returncode=0))
    assert cli.tts_test(argparse.Namespace(text="test"), quiet=True) == 0
    assert calls == [[str(cli.KOKORO_PY), "-m", "jarvis_line.kokoro_say", "--text", "test", "--play"]]


def test_existing_piper_legacy_config_is_not_a_fresh_install(tmp_path, monkeypatch):
    monkeypatch.setattr(cli, "LEGACY_CONFIG_PATH", tmp_path / "legacy.json")
    monkeypatch.setattr(cli, "CONFIG_PATH", tmp_path / "new.json")
    piper = {"tts": "command", "command": ["/opt/local/piper", "{text}"],
             "command_env": {"VOICE": "custom"}, "command_cwd": "/opt/local"}
    cli.save_json(cli.LEGACY_CONFIG_PATH, piper)
    assert cli.detect_setup_environment().config_exists
    plan = cli.setup_flow.SetupPlan.from_mapping(dict(version=1, language="English",
        tts="command", speak_mode="final_only", agent_target="agents",
        instruction_scope="global", start_runtime=False))
    result = cli.apply_setup_plan(plan, json_mode=True)
    assert result["ok"]
    assert {k: cli.load_effective_config()[k] for k in piper} == piper


def test_no_codex_reports_manual_step_in_setup_json(tmp_path, monkeypatch):
    monkeypatch.setattr(cli, "CONFIG_PATH", tmp_path / "config.json")
    monkeypatch.setattr(cli, "HOOKS_JSON", tmp_path / "hooks.json")
    monkeypatch.setattr(cli, "codex_executable", lambda: None)
    monkeypatch.setattr(cli, "system_tts_ready", lambda: (True, "system"))
    plan = cli.setup_flow.SetupPlan.from_mapping(dict(version=1, language="English",
        tts="system", speak_mode="final_only", agent_target="codex", instruction_scope="global",
        install_codex_hook=True, start_runtime=False))
    result = cli.apply_setup_plan(plan, json_mode=True)
    assert not result["ok"] and not cli.HOOKS_JSON.exists()
    assert "Install the Codex desktop app or CLI" in result["error"]


def test_bundled_watcher_spawns_isolated_supervisor(bundle, tmp_path, monkeypatch):
    monkeypatch.setattr(watcher, "record_active_thread_id", lambda: None)
    monkeypatch.setattr(watcher, "current_session_candidates", lambda: [tmp_path / "session.jsonl"])
    monkeypatch.setattr(watcher, "STATE_PATH", tmp_path / "state.json")
    monkeypatch.setattr(watcher, "LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(watcher, "LOG_PATH", tmp_path / "watcher.log")
    calls = []
    monkeypatch.setattr(subprocess, "Popen",
                        lambda cmd, **kw: calls.append(cmd) or SimpleNamespace(pid=42))
    assert watcher.launch_watcher() == 0
    assert calls == [[str(bundle / "bin/python3"), "-I", "-B", watcher.__file__, "--watch-sessions"]]
