import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock

import pytest

from jarvis_line import audio_worker as worker, cli


@pytest.fixture
def bundle(monkeypatch, tmp_path):
    prefix = tmp_path / "Application Resources" / "runtime"
    (prefix / "lib").mkdir(parents=True)
    (prefix / ".jarvis-line-bundled").touch()
    monkeypatch.setattr(worker.platform, "system", lambda: "Darwin")
    monkeypatch.setattr(worker.sys, "prefix", str(prefix))
    return prefix


@pytest.mark.parametrize(("settings", "voice", "rate"), [
    ({}, "", ""),
    ({"system_voice": "Bad News", "system_rate": 191.9, "volume": 0.21}, "Bad News", "191"),
])
def test_native_bundle_preserves_system_settings_and_stdin(bundle, monkeypatch, settings, voice, rate):
    (bundle / "lib/libjarvis_line_native.dylib").touch()
    run = Mock()
    monkeypatch.setattr(worker.subprocess, "run", run)
    text = "-- a quoted 'sample'\nsecond line"
    worker.speak_system(text, settings)
    run.assert_called_once()
    assert run.call_args.args == ([str(bundle / "bin/jarvis-line"), "native-speech-test",
                                   "--stdin", voice, rate],)
    assert run.call_args.kwargs["input"] == text
    assert run.call_args.kwargs["check"]


def test_older_bundle_keeps_original_say_path(bundle, monkeypatch):
    run = Mock()
    monkeypatch.setattr(worker.subprocess, "run", run)
    worker.speak_system("sample", {"system_voice": "Daniel"})
    run.assert_called_once_with(["say", "-v", "Daniel"], input="sample", text=True, check=True, timeout=60)


def test_macos_voice_uses_its_own_settings(bundle, monkeypatch):
    (bundle / "lib/libjarvis_line_native.dylib").touch()
    run = Mock()
    monkeypatch.setattr(worker.subprocess, "run", run)
    worker.speak_macos("sample", {"macos_voice": "Daniel", "macos_rate": 185, "system_voice": "Other"})
    assert run.call_args.args[0][-3:] == ["--stdin", "Daniel", "185"]


@pytest.mark.skipif(sys.platform != "darwin", reason="macOS bundled CLI")
def test_cli_preview_reaches_native_worker_protocol(bundle, monkeypatch):
    # Run the real isolated CLI child with this checkout and a recording speaker stub.
    bin_dir = bundle / "bin"
    bin_dir.mkdir()
    python = Path(sys.executable).resolve()
    (bin_dir / "python3").symlink_to(python)
    (bundle / "pyvenv.cfg").write_text(f"home = {python.parent}\n")
    site = bundle / f"lib/python{sys.version_info.major}.{sys.version_info.minor}/site-packages"
    site.mkdir(parents=True)
    (site / "jarvis_line").symlink_to(Path(worker.__file__).parent, target_is_directory=True)
    (bundle / "lib/libjarvis_line_native.dylib").touch()
    stub = bin_dir / "jarvis-line"
    stub.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$0.args"\n/bin/cat > "$0.input"\n')
    stub.chmod(0o700)
    monkeypatch.setenv("PATH", str(bin_dir))
    monkeypatch.setattr(cli, "load_effective_config", lambda: {"tts": "system", "system_rate": 186})
    line = "Sample: 'quoted'\n--next"
    assert cli.tts_test(SimpleNamespace(text=line), quiet=True) == 0
    assert stub.with_suffix(".args").read_text().splitlines() == ["native-speech-test", "--stdin", "", "186"]
    assert stub.with_suffix(".input").read_bytes() == line.encode("utf-8")


@pytest.mark.usefixtures("isolated_jarvis_runtime")
@pytest.mark.parametrize("failure", [subprocess.CalledProcessError(1, "sample"),
                                     subprocess.TimeoutExpired("sample", 60)])
def test_native_error_never_falls_through_to_another_voice(bundle, monkeypatch, failure):
    (bundle / "lib/libjarvis_line_native.dylib").touch()
    monkeypatch.setattr(worker.ks, "load_config", lambda: {"tts": "system", "fallback_tts": "macos"})
    run = Mock(side_effect=failure)
    monkeypatch.setattr(worker.subprocess, "run", run)
    with pytest.raises(worker.piper_backend.PlaybackStarted):
        worker.speak_line("sample")
    run.assert_called_once()
