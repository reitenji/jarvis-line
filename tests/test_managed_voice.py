import json
import sys

import pytest

from jarvis_line import cli, managed_voice as voices
from jarvis_line import storage


pytestmark = pytest.mark.skipif(sys.platform != "darwin", reason="macOS app storage")


@pytest.fixture(autouse=True)
def isolated(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setattr(cli, "CONFIG_PATH", tmp_path / "Library/Application Support/Jarvis Line/config.json")
    monkeypatch.setattr(cli, "LEGACY_CONFIG_PATH", tmp_path / ".codex/hooks/kokoro_tts_config.json")
    monkeypatch.setattr(storage, "CONFIG_PATH", cli.CONFIG_PATH)
    monkeypatch.setattr(storage, "SUPPORT", cli.CONFIG_PATH.parent)
    monkeypatch.setattr(storage, "PROFILES_PATH", cli.CONFIG_PATH.with_name("profiles.json"))
    monkeypatch.setattr(storage, "LEGACY_CONFIG_PATH", cli.LEGACY_CONFIG_PATH)
    monkeypatch.setattr(storage, "HOOKS", cli.LEGACY_CONFIG_PATH.parent)
    monkeypatch.setattr(cli, "HOOKS_JSON", tmp_path / ".codex/hooks.json")
    monkeypatch.setattr(cli, "STATE_PATH", tmp_path / ".codex/hooks/state.json")
    monkeypatch.setattr(cli, "RUNTIME_LOCK_PATH", tmp_path / ".codex/hooks/lock")
    monkeypatch.setattr(voices, "_processes", lambda: {})


def command(capsys, *args):
    options = cli.build_parser().parse_args(["voice", *args, "--json"])
    code = options.func(options)
    return code, json.loads(capsys.readouterr().out)


def test_clean_list_install_and_remove(capsys, tmp_path):
    assert not any(row["installed"] for row in command(capsys, "list")[1]["models"])
    root = voices.prepare_voice("kokoro")
    assert root == tmp_path / "Library/Application Support/Jarvis Line/Voices/Kokoro"
    assert voices.prepare_voice("kokoro") == root
    external = tmp_path / ".jarvis-line/tts"
    external.mkdir(parents=True)
    sample = external / "keep"
    sample.write_bytes(b"mine")
    (root / "venv/link").symlink_to(external, target_is_directory=True)
    assert command(capsys, "uninstall", "kokoro")[0] != 0
    assert command(capsys, "uninstall", "kokoro", "--yes")[0] == 0
    assert not root.exists() and not root.parent.exists()
    assert sample.read_bytes() == b"mine"


@pytest.mark.parametrize("component", ["Library", "Voices", "Piper", ".jarvis-line-owned"])
def test_never_adopt_or_follow_links(component, capsys, tmp_path):
    path = voices.voice_path("piper")
    link = next((p for p in [path, *path.parents] if p.name == component), None)
    if link is None:
        voices.prepare_voice("piper")
        link = path / component
        link.unlink()
    link.parent.mkdir(parents=True, exist_ok=True)
    external = tmp_path / "mine"
    external.mkdir()
    link.symlink_to(external, target_is_directory=True)
    with pytest.raises((ValueError, OSError)):
        voices.prepare_voice("piper")
    assert command(capsys, "uninstall", "piper", "--yes")[0] != 0
    assert link.is_symlink() and not list(external.iterdir())


def test_not_adopt_existing_even_empty(tmp_path, capsys):
    path = voices.voice_path("piper")
    path.mkdir(parents=True)
    with pytest.raises((OSError, ValueError)):
        voices.prepare_voice("piper")
    assert command(capsys, "uninstall", "piper", "--yes")[0] != 0
    assert path.is_dir()


def test_active_managed_voice_refused(capsys):
    root = voices.prepare_voice("piper")
    cli.save_json(cli.CONFIG_PATH, {"tts": "piper", "piper_managed": True})
    code, result = command(capsys, "uninstall", "piper", "--yes")
    assert code and "system" in result["detail"].lower()
    assert root.exists()


def test_unbundled_app_uninstall_is_refused(capsys):
    root = voices.prepare_voice("kokoro")
    assert command(capsys, "uninstall-app", "--yes")[0] != 0
    assert root.exists()


@pytest.fixture
def bundle(tmp_path, monkeypatch):
    runtime = tmp_path / "Example.app/Contents/Resources/runtime"
    runtime.mkdir(parents=True)
    (runtime / ".jarvis-line-bundled").touch()
    monkeypatch.setattr(sys, "prefix", str(runtime))
    monkeypatch.setattr(voices, "require_bundle", lambda: None)
    return runtime


@pytest.mark.parametrize("keep", [False, True])
def test_whole_app_exact_hooks_and_active_voice(bundle, capsys, keep):
    root = voices.prepare_voice("piper")
    config = {"tts": "piper", "piper_managed": True, "other": "preserved"}
    storage.atomic_json(cli.CONFIG_PATH, config)  # Existing shared config, not claimed by the app.
    external = {"type": "command", "command": "/usr/bin/python3 -m jarvis_line.watcher --launch"}
    plugin = {"type": "command", "command": "plugin jarvis-line"}
    mixed = {"hooks": [external, plugin]}
    hooks = {"SessionStart": [mixed], "OtherEvent": ["ignore me"]}
    cli._upsert_codex_hook(hooks, "SessionStart", cli.hook_command_string(), 30)
    cli._upsert_codex_hook(hooks, "PermissionRequest", cli.permission_hook_command_string(), 5)
    assert mixed["hooks"] == [external, plugin] and len(hooks["SessionStart"]) == 2
    cli.save_json(cli.HOOKS_JSON, {"hooks": hooks, "other": 1})
    code, result = command(capsys, "uninstall-app", "--yes", *(["--keep-voices"] if keep else []))
    assert code == 0, result
    assert cli.load_json(cli.HOOKS_JSON, {}) == {
        "hooks": {"SessionStart": [mixed], "OtherEvent": ["ignore me"]}, "other": 1}
    assert root.exists() == keep
    assert cli.load_effective_config({})["other"] == "preserved"
    assert cli.load_effective_config({})["tts"] == ("piper" if keep else "system")


def test_retirement_uses_only_this_home_record_and_bundle_argv(bundle, monkeypatch, capsys):
    active = {"pid": 42, "mode": "supervisor", "instance": "a" * 32}
    foreign = {"pid": 51, "instance": "b" * 32}
    cli.save_json(cli.STATE_PATH, {"__watcher__": active, "__audio_worker__": foreign, "sentinel": True})
    processes = {42: f"{bundle}/bin/python3 -I -B {cli.WATCHER_PATH} --watch-sessions",
                 51: "/some/cli/python -m jarvis_line.audio_worker"}
    monkeypatch.setattr(voices, "_processes", lambda: processes)

    def acknowledge(_interval):
        state = cli.load_json(cli.STATE_PATH, {})
        assert state["__watcher__"] == {**active, "retiring": True}
        assert state["__audio_worker__"] == foreign and "__runtime__" not in state
        del state["__watcher__"]
        del processes[42]
        cli.save_json(cli.STATE_PATH, state)

    monkeypatch.setattr(voices.time, "sleep", acknowledge)
    assert command(capsys, "uninstall-app", "--yes")[0] == 0
    assert cli.load_json(cli.STATE_PATH, {}) == {"__audio_worker__": foreign, "sentinel": True}


def test_preserve_custom_command_and_cannot_remove_model_it_references(bundle, tmp_path, capsys):
    root = voices.prepare_voice("piper")
    config = {"tts": "command", "command": [str(root / "venv/bin/python"), "custom.py"]}
    storage.atomic_json(cli.CONFIG_PATH, config)
    assert command(capsys, "uninstall-app", "--yes")[0] != 0
    assert root.is_dir() and cli.load_effective_config({}) == config
    config["command"] = [str(tmp_path / ".jarvis-line/tts/piper"), "custom.py"]
    cli.save_json(cli.CONFIG_PATH, config)
    assert command(capsys, "uninstall-app", "--yes")[0] == 0
    assert not root.exists() and cli.load_effective_config({}) == config


def test_fresh_app_removal_leaves_no_support_directory(bundle, capsys):
    root = voices.prepare_voice("kokoro")
    voices.prepare_voice("piper")
    model, styles = voices.kokoro_models()
    cli.save_json(cli.CONFIG_PATH, {"tts": "kokoro", "model_path": str(model), "voices_path": str(styles)})
    storage.save(storage.profile_candidates(), {"my-app-profile": {"tts": "system"}})
    storage.backup_setup(cli.CONFIG_PATH, cli.CONFIG_PATH.with_suffix(".json.setup.bak"))
    code, result = command(capsys, "uninstall-app", "--yes")
    assert code == 0 and "Switched to System" in result["detail"]
    assert not root.exists() and not storage.SUPPORT.exists()
    assert not cli.HOOKS_JSON.exists()


@pytest.mark.parametrize("ownership,managed", [({}, False), ({"piper_managed": False}, False),
                                               ({"piper_managed": "true"}, False),
                                               ({"piper_managed": True}, True)])
def test_piper_playback_inventory_and_removal_agree(bundle, monkeypatch, capsys, ownership, managed):
    root = voices.prepare_voice("piper")
    receipt = root / "venv/.jarvis-piper-ready.json"
    receipt.write_text("[]")
    cfg = {"tts": "piper", **ownership}
    storage.atomic_json(cli.CONFIG_PATH, cfg)
    observed = []
    monkeypatch.setattr(cli.piper_backend, "synthesize",
                        lambda *_, managed, **kw: observed.append(managed) or True)
    assert cli.audio_worker.speak_with_backend("test", cfg, "piper", lambda: False)
    assert observed == [managed]
    row = next(r for r in command(capsys, "list")[1]["models"] if r["id"] == "piper")
    assert row["removable"] is not managed
    assert (command(capsys, "uninstall", "piper", "--yes")[0] != 0) is managed
    assert command(capsys, "uninstall-app", "--yes")[0] == 0
    assert not root.exists() and not receipt.exists()
    assert cli.load_effective_config({})["tts"] == ("system" if managed else "piper")


def test_do_not_remove_replaced_dirs_or_extra_models(capsys):
    root = voices.prepare_voice("piper")
    extra = root / "models/my-custom-model.onnx"
    extra.write_bytes(b"custom")
    assert command(capsys, "uninstall", "piper", "--yes")[0] != 0
    assert extra.read_bytes() == b"custom"
    extra.unlink()
    (root / "venv").rename(root.parent / "my-saved-venv")
    (root / "venv").mkdir()
    (root / "venv/my-file").touch()
    assert command(capsys, "uninstall", "piper", "--yes")[0] != 0
    assert (root / "venv/my-file").is_file()


def test_managed_kokoro_installer_and_playback_use_same_paths(monkeypatch, capsys):
    downloads = []

    def download(spec, destination, **_):
        destination.write_bytes(b"fixture")
        downloads.append(destination)

    monkeypatch.setattr(cli.kokoro_assets, "download_verified_asset", download)
    monkeypatch.setattr(cli, "kokoro_install_deps", lambda args, quiet: 0 if args.managed else 1)
    monkeypatch.setattr(cli, "managed_kokoro_ready", lambda layout: (layout.model in downloads, "ok"))
    assert cli.run_setup_kokoro_install(managed=True) == 0
    model, styles = voices.kokoro_models()
    assert downloads == [model, styles]
    cfg = {"tts": "kokoro", "model_path": str(model), "voices_path": str(styles)}
    cli.save_json(cli.CONFIG_PATH, cfg)
    assert cli.selected_kokoro_layout(cfg).python == voices.voice_path("kokoro") / "venv/bin/python"
    assert not cli.selected_kokoro_layout({"model_path": "/custom/model.onnx"}).python.is_relative_to(voices.voice_path("kokoro"))
    assert command(capsys, "uninstall", "kokoro", "--yes")[0] != 0
