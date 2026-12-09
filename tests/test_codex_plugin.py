import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest


ROOT = Path(__file__).resolve().parents[1]
PLUGIN = ROOT / "plugins/jarvis-line"
MARKET = ROOT / ".agents/plugins/marketplace.json"


def test_discovery_contract():
    entry, = json.loads(MARKET.read_text())["plugins"]
    assert entry["source"] == {"source": "local", "path": "./plugins/jarvis-line"}
    manifest = json.loads((PLUGIN / "plugin.json").read_text())
    assert manifest["name"] == entry["name"] == "jarvis-line"
    from jarvis_line import __version__
    assert manifest["version"] == __version__
    ext = manifest["extensions"]["com.openai"]
    assert (PLUGIN / ext["onboardingSkill"]).is_file()
    hooks = json.loads((PLUGIN / ext["hooks"]).read_text())["hooks"]
    assert set(hooks) == {"SessionStart", "PermissionRequest"}
    assert all(group[0]["hooks"][0]["commandWindows"] == "exit 0" for group in hooks.values())


@pytest.fixture
def sandbox(tmp_path):
    if os.name != "posix":
        pytest.skip("The plugin shell adapter targets POSIX.")
    plugin = tmp_path / "plugin cache with spaces"
    shutil.copytree(PLUGIN, plugin)
    home = tmp_path / "user home"
    codex = home / ".codex"
    codex.mkdir(parents=True)
    cli = tmp_path / "external CLI/bin/jarvis-line"
    cli.parent.mkdir(parents=True)
    cli.write_text("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/seen\"\n"
                   "/bin/cat >> \"$HOME/seen\"\necho private >&2\nexit 37\n")
    cli.chmod(0o755)
    return {"HOME": str(home), "CODEX_HOME": str(codex), "PLUGIN_ROOT": str(plugin),
            "JARVIS_LINE_PLUGIN_CLI": str(cli), "PATH": ""}


def fire(env, event):
    hooks = json.loads((Path(env["PLUGIN_ROOT"]) / "hooks/hooks.json").read_text())["hooks"]
    command = hooks[event][0]["hooks"][0]["command"]
    result = subprocess.run(
        ["/bin/sh", "-c", command], cwd=env["HOME"], env=env, timeout=5,
        input=json.dumps({"hook_event_name": event, "session_id": "fixture",
                          "tool_input": {"command": "private fixture input"}}),
        capture_output=True, text=True,
    )
    assert (result.returncode, result.stdout, result.stderr) == (0, "", "")
    marker = Path(env["HOME"]) / "seen"
    if marker.exists():
        value = marker.read_text()
        marker.unlink()
        return value


def test_native_hook_hides_output_and_never_uses_a_sibling_interpreter(sandbox):
    cli = Path(sandbox["JARVIS_LINE_PLUGIN_CLI"])
    py = cli.with_name("python3")
    py.write_text("#!/bin/sh\nprintf 'interpreter used' > \"$HOME/seen\"\n")
    py.chmod(0o755)
    (cli.parents[1] / ".jarvis-line-bundled").touch()
    assert fire(sandbox, "SessionStart") is None
    (cli.parents[1] / ".jarvis-line-native-plugin-hook").touch()
    assert fire(sandbox, "SessionStart") == "plugin-hook\nSessionStart\n"
    command, event, payload = fire(sandbox, "PermissionRequest").split("\n")
    assert (command, event) == ("plugin-hook", "PermissionRequest")
    assert json.loads(payload)["tool_input"] == {"command": "private fixture input"}


def test_missing_or_invalid_path_is_quiet(sandbox):
    for path in ("./bin/jarvis-line", sandbox["JARVIS_LINE_PLUGIN_CLI"] + "; touch BAD", "/missing/bin/jarvis-line"):
        assert fire({**sandbox, "JARVIS_LINE_PLUGIN_CLI": path}, "PermissionRequest") is None
    assert not (Path(sandbox["HOME"]) / "BAD").exists()


@pytest.mark.skipif(os.name != "posix" or not shutil.which("codex"),
                    reason="requires a local Codex CLI with plugin commands")
def test_installed_codex_can_install_local_marketplace(tmp_path):
    binary = shutil.which("codex")
    repo = tmp_path / "repo with spaces"
    market = repo / MARKET.relative_to(ROOT)
    market.parent.mkdir(parents=True)
    shutil.copy2(MARKET, market)
    shutil.copytree(PLUGIN, repo / PLUGIN.relative_to(ROOT))
    home = tmp_path / "empty home"
    codex = home / ".codex"
    codex.mkdir(parents=True)
    # No inherited credentials, user config, chat launch or hook invocation.
    env = {"HOME": str(home), "CODEX_HOME": str(codex), "PATH": os.defpath,
           "TMPDIR": str(tmp_path), "XDG_CONFIG_HOME": str(home / "config"),
           "XDG_CACHE_HOME": str(home / "cache"), "XDG_DATA_HOME": str(home / "data"),
           "DO_NOT_TRACK": "1", "GIT_CONFIG_NOSYSTEM": "1"}

    def plugin(*args):
        return subprocess.run([binary, "plugin", *args], cwd=home, env=env,
                              capture_output=True, text=True, timeout=30, check=True)

    plugin("marketplace", "add", str(repo))
    result = json.loads(plugin("add", "jarvis-line@jarvis-line", "--json").stdout)
    assert result["version"] == json.loads((PLUGIN / "plugin.json").read_text())["version"]
    installed = Path(result["installedPath"]) / "plugin.json"
    assert installed.is_relative_to(codex.resolve())
    assert installed.read_bytes() == (PLUGIN / "plugin.json").read_bytes()
    assert (installed.parent / "hooks/hooks.json").is_file()
    entry, = json.loads(plugin("list", "--marketplace", "jarvis-line", "--json").stdout)["installed"]
    assert entry["pluginId"] == "jarvis-line@jarvis-line" and entry["enabled"]
    assert not (codex / "hooks.json").exists()
