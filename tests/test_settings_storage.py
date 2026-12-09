import json
import io
import runpy
import stat
import sys
from argparse import Namespace
from pathlib import Path

import pytest

from jarvis_line import audio_worker, cli, codex_hook, kokoro_say, storage, watcher


@pytest.fixture
def settings(tmp_path, monkeypatch):
    hooks = tmp_path / ".codex/hooks"
    support = tmp_path / "Library/Application Support/Jarvis Line"
    monkeypatch.setattr(storage, "SUPPORT", support)
    monkeypatch.setattr(storage, "HOOKS", hooks)
    for module in (storage, cli, kokoro_say):
        monkeypatch.setattr(module, "CONFIG_PATH", support / "config.json")
        monkeypatch.setattr(module, "LEGACY_CONFIG_PATH", hooks / "kokoro_tts_config.json")
    monkeypatch.setattr(storage, "PROFILES_PATH", support / "profiles.json")
    monkeypatch.setattr(cli, "CONFIG_PROFILES_PATH", storage.PROFILES_PATH)
    monkeypatch.setattr(storage.runtime, "bundled", lambda: True)
    return hooks, support


@pytest.mark.parametrize("platform", ["darwin", "linux", "win32"])
def test_platform_locations_are_independent_of_install_method(tmp_path, monkeypatch, platform):
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    monkeypatch.setattr(sys, "platform", platform)
    paths = runpy.run_path(storage.__file__)
    if platform == "darwin":
        assert paths["CONFIG_PATH"] == tmp_path / "Library/Application Support/Jarvis Line/config.json"
        assert paths["PROFILES_PATH"] == paths["CONFIG_PATH"].with_name("profiles.json")
    else:
        assert paths["CONFIG_PATH"] == tmp_path / ".codex/hooks/jarvis_line_config.json"
        assert paths["PROFILES_PATH"] == tmp_path / ".codex/hooks/jarvis_line_profiles.json"
    assert not list(tmp_path.iterdir())


mac = pytest.mark.skipif(sys.platform != "darwin", reason="macOS migration and uninstall")


@mac
@pytest.mark.parametrize(("bundled", "expected"), [(True, "system"), (False, "kokoro")])
def test_patch_creation_defaults_only_apply_to_new_settings(settings, monkeypatch, bundled, expected):
    monkeypatch.setattr(storage.runtime, "bundled", lambda: bundled)
    monkeypatch.setattr(sys, "stdin", Namespace(buffer=io.BytesIO(b'{"volume":0.35}')))
    cli.config_patch(None)
    assert cli.load_effective_config()["tts"] == expected
    cli.save_json(cli.CONFIG_PATH, {"tts": "kokoro", "voice": "custom"})
    monkeypatch.setattr(sys, "stdin", Namespace(buffer=io.BytesIO(b'{"volume":0.5}')))
    cli.config_patch(None)
    assert cli.load_effective_config() == {"tts": "kokoro", "voice": "custom", "volume": 0.5}


@mac
def test_native_settings_patch_keeps_unknown_cli_fields(settings, monkeypatch):
    hooks, _ = settings
    hooks.mkdir(parents=True)
    old = hooks / "jarvis_line_config.json"
    old.write_text('{"tts":"command","command":["piper","{text}"],"custom_voice":"original"}')
    monkeypatch.setattr(sys, "stdin", Namespace(buffer=io.BytesIO(b'{"volume":0.35}')))
    assert cli.build_parser().parse_args(["config", "patch"]).func(None) == 0
    assert cli.load_effective_config()["custom_voice"] == "original"
    assert json.loads(old.read_text())["volume"] == 0.35
    assert codex_hook.load_config()["command"] == ["piper", "{text}"]


@mac
def test_migration_keeps_settings_mute_saved_before_it_acquires_lock(settings, monkeypatch):
    hooks, _ = settings
    hooks.mkdir(parents=True)
    old = hooks / "jarvis_line_config.json"
    old.write_text('{"speech_enabled":true,"config_version":7,"custom_voice":"mine"}')
    lock = storage._locked_support

    def mute_then_lock(*, create):
        monkeypatch.setattr(storage, "_locked_support", lock)
        monkeypatch.setattr(sys, "stdin", Namespace(buffer=io.BytesIO(b'{"speech_enabled":false}')))
        assert cli.config_patch(None) == 0
        return lock(create=create)

    monkeypatch.setattr(storage, "_locked_support", mute_then_lock)
    assert cli.migrate_config(Namespace(remove_legacy=False)) == 0
    saved = cli.load_effective_config({})
    assert saved["speech_enabled"] is False
    assert saved["config_version"] == 7 and saved["custom_voice"] == "mine"
    assert "speak_mode" in saved and json.loads(old.read_text()) == saved


@mac
def test_legacy_wrapper_and_profiles_follow_private_canonical_settings(settings, capsys, monkeypatch):
    hooks, support = settings
    hooks.mkdir(parents=True)
    old = hooks / "jarvis_line_config.json"
    wrapper = {"tts": "command", "command": ["piper", "{text}"], "command_env": {"VOICE": "custom"}}
    original = json.dumps(wrapper).encode()
    old.write_bytes(original)
    cli.LEGACY_CONFIG_PATH.write_text('{"tts":"kokoro"}')
    profiles = hooks / "jarvis_line_profiles.json"
    profiles.write_text(json.dumps({"custom": wrapper}))
    for load in (cli.load_effective_config, codex_hook.load_config, watcher.runtime_config, audio_worker.ks.load_config):
        assert load()["command"] == wrapper["command"]
    cli.config_contract_command(None)
    assert json.loads(capsys.readouterr().out)["config_paths"] == [str(cli.CONFIG_PATH), str(old)]
    cli.profile_list(None)
    assert not support.exists() and old.read_bytes() == original and not old.is_symlink()
    assert cli.migrate_config(Namespace(remove_legacy=False)) == 0
    monkeypatch.setattr(storage.runtime, "bundled", lambda: False)
    assert cli.config_set(Namespace(key="volume", value="0.35")) == 0
    for path in (old, cli.CONFIG_PATH):
        value = json.loads(path.read_bytes())
        assert value["volume"] == 0.35 and value["command_env"] == wrapper["command_env"]
        assert value["command"] == wrapper["command"]
    assert old.with_suffix(".json.migrated.bak").read_bytes() == original
    assert json.loads(cli.LEGACY_CONFIG_PATH.read_bytes()) == {"tts": "kokoro"}
    assert json.loads(profiles.read_bytes()) == {"custom": wrapper}
    assert profiles.resolve() == storage.PROFILES_PATH
    for path in (cli.CONFIG_PATH, storage.PROFILES_PATH, old.with_suffix(".json.migrated.bak")):
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
    monkeypatch.setattr(storage.runtime, "bundled", lambda: True)
    assert storage.cleanup_owned_installation() == []
    assert cli.CONFIG_PATH.exists() and storage.PROFILES_PATH.exists()
    cli.CONFIG_PATH.unlink()
    assert storage.source(cli._config_paths()) is None  # Do not replay stale Kokoro settings.


@mac
def test_fresh_app_settings_backup_and_profiles_are_removable(settings):
    hooks, support = settings
    storage.prepare_app_support()  # Voice setup can create this directory first.
    cli.save_json(cli.CONFIG_PATH, {"tts": "system"})
    backup = cli._setup_backup_path()
    storage.backup_setup(cli.CONFIG_PATH, backup)
    cli.save_json(cli.CONFIG_PATH, {"tts": "macos"})
    cli.profile_save(Namespace(name="test"))
    assert stat.S_IMODE(support.stat().st_mode) == 0o700
    assert storage.cleanup_owned_installation(keep_config=True) == ["profiles.json"]
    assert cli.CONFIG_PATH.exists() and backup.exists()
    assert set(storage.cleanup_owned_installation()) == {"config.json", "config.json.setup.bak"}
    assert not support.exists() and not hooks.exists()
    assert storage.cleanup_owned_installation() == []


@mac
@pytest.mark.parametrize("kind", ["preexisting-cli", "later-cli", "external-edit", "later-legacy"])
def test_uninstall_preserves_unproven_or_shared_settings(settings, monkeypatch, kind):
    hooks, support = settings
    support.mkdir(parents=True)  # Pre-existing support directory is not app-owned.
    path = cli.CONFIG_PATH
    if kind == "preexisting-cli":
        path.write_text('{"tts":"system"}')
    cli.save_json(path, {"tts": "system", "custom": "preserved"})
    if kind == "later-cli":
        monkeypatch.setattr(storage.runtime, "bundled", lambda: False)
        cli.save_json(path, {"tts": "system", "custom": "shared"})
        monkeypatch.setattr(storage.runtime, "bundled", lambda: True)
    elif kind == "external-edit":
        path.write_text('{"custom":"user-edited"}')
    elif kind == "later-legacy":
        hooks.mkdir(parents=True)
        cli.LEGACY_CONFIG_PATH.write_text('{"tts":"kokoro"}')
    before = path.read_bytes()
    assert storage.cleanup_owned_installation() == []
    assert path.read_bytes() == before
    assert list(support.iterdir()) == [path]


@mac
def test_corrupt_canonical_and_conflicting_backup_never_replaced(settings):
    hooks, support = settings
    hooks.mkdir(parents=True)
    old = hooks / "jarvis_line_config.json"
    old.write_text('{"tts":"command"}')
    support.mkdir(parents=True)
    cli.CONFIG_PATH.write_text("broken")
    with pytest.raises(ValueError):
        cli.migrate_config(Namespace(remove_legacy=False))
    assert cli.CONFIG_PATH.read_text() == "broken"
    cli.CONFIG_PATH.unlink()
    old.with_suffix(".json.migrated.bak").write_text("other backup")
    with pytest.raises(ValueError, match="backup differs"):
        cli.migrate_config(Namespace(remove_legacy=False))
    assert not cli.CONFIG_PATH.exists() and not old.is_symlink()


@mac
def test_redirected_support_does_not_delete_or_write_target(settings, tmp_path):
    _, support = settings
    other = tmp_path / "outside"
    other.mkdir()
    support.parent.mkdir(parents=True)
    support.symlink_to(other, target_is_directory=True)
    with pytest.raises(OSError, match="redirected"):
        storage.cleanup_owned_installation()
    with pytest.raises(OSError, match="redirected"):
        cli.save_json(cli.CONFIG_PATH, {})
    assert not list(other.iterdir())
