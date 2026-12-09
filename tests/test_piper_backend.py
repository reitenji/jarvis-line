import argparse
import json

import pytest

from jarvis_line import audio_worker, cli, piper_backend, setup_flow


def test_packaged_piper_uses_slower_pace_without_configuration(monkeypatch, tmp_path):
    import sys
    from unittest.mock import MagicMock
    from jarvis_line import piper_say

    engine = MagicMock()
    engine.PiperVoice.return_value.config.sample_rate = 22050
    monkeypatch.setitem(sys.modules, "piper_tts", engine)
    for module in ("onnxruntime", "numpy", "sounddevice"):
        monkeypatch.setitem(sys.modules, module, MagicMock())
    model = tmp_path / "voice.onnx"
    model.with_suffix(".onnx.json").write_text("{}")

    assert piper_say.render(model, 0.4, None, "Test") == 0
    engine.SynthesisConfig.assert_called_once_with(length_scale=1.25)
    engine.PiperVoice.return_value.synthesize.assert_called_once_with("Test", engine.SynthesisConfig.return_value)


def test_live_output_never_waits_for_synthesis_between_sentences():
    from array import array
    from types import SimpleNamespace
    from jarvis_line import piper_say

    observed = []
    def buffers():
        observed.append("synthesized")
        yield array("f", [0.0, 0.25])
        observed.append("next")
        yield array("f", [0.5])
    def start(audio, rate, **kwargs):
        observed.append("opened")
        observed.append(audio)
    device = SimpleNamespace(play=start, wait=lambda **_: observed.append("drained"))

    assert piper_say.play_chunks(buffers(), 22050, device) == 0
    assert observed == ["synthesized", "next", "opened", array("f", [0.0, 0.25, 0.5]), "drained"]
    assert piper_say.play_chunks(iter(()), 22050, device) == 0
    assert observed.count("opened") == 1
    with pytest.raises(ValueError, match="one-minute"):
        piper_say.play_chunks(iter([bytes(61)]), 1, device)
    assert observed.count("opened") == 1


def plan(**changes):
    return setup_flow.SetupPlan.from_mapping({
        "version": 1, "language": "English", "tts": "piper", "speak_mode": "final_only",
        "agent_target": "agents", "instruction_scope": "project", "start_runtime": False,
        **changes,
    })


def test_ready_piper_setup_keeps_volume_and_custom_command():
    env = setup_flow.SetupEnvironment("Darwin", False, False, "missing", True, "say", True,
                                      piper_ready=True, piper_detail="ready")
    current = {"volume": 0.25, "command": ["custom-piper", "{text}"]}
    setup_flow.preflight_backend(plan(), env, current)
    cfg = setup_flow.build_config(plan(), current)
    assert cfg["tts"] == "piper" and cfg["volume"] == 0.25
    assert cfg["command"] == current["command"]
    assert "voice" not in cfg and "model_path" not in cfg
    options = setup_flow.build_inspection(env, cfg, "Turkish")["backend_options"]
    assert not next(o for o in options if o["id"] == "piper")["available"]


@pytest.mark.parametrize("changes", [
    {"install_piper": True}, {"accept_piper_license": True}, {"install_piper": 1},
    {"tts": "system", "install_piper": True, "accept_piper_license": True},
    {"language": "French", "install_piper": True, "accept_piper_license": True},
])
def test_setup_rejects_invalid_piper_consent(changes):
    with pytest.raises(setup_flow.SetupContractError, match="(?i)piper"):
        plan(**changes)


def test_worker_renders_at_config_volume_then_cleans_private_wav(monkeypatch, tmp_path):
    rendered = []
    played = []

    def render(text, output, volume, *, managed, cancel=None):
        if output is None:
            return False
        assert output.exists()
        rendered.append((text, output, volume, managed))
        output.write_bytes(b"audio")
    monkeypatch.setattr(piper_backend, "synthesize", render)
    monkeypatch.setattr(audio_worker.ks, "spawn_player",
                        lambda path, gain: played.append((path.read_bytes(), gain)) or True)
    assert audio_worker.speak_with_backend("hello", {"volume": 0.37, "temp_dir": str(tmp_path),
                                                     "piper_managed": True}, "piper", lambda: False)
    assert rendered == [("hello", rendered[0][1], 0.37, True)]
    assert played == [(b"audio", 1.0)] and list(tmp_path.iterdir()) == []


def test_cli_install_requires_acceptance_before_any_io(monkeypatch):
    monkeypatch.setattr(piper_backend, "install", lambda **kw: pytest.fail("no install"))
    args = cli.build_parser().parse_args(["piper", "install"])
    assert args.func(args) != 0


def test_voice_test_reports_missing_synthesis_without_kokoro(monkeypatch, tmp_path):
    monkeypatch.setattr(piper_backend, "paths", lambda managed: (tmp_path / "model", tmp_path / "venv"))
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(cli, "load_effective_config", lambda: {"tts": "piper", "temp_dir": str(tmp_path)})
    assert cli.tts_test(argparse.Namespace(text="test"), quiet=True) == 1
    assert list(tmp_path.glob("*.wav")) == []


@pytest.mark.parametrize("failure,expect_fallback", [
    (ValueError("missing model"), True), (piper_backend.PlaybackStarted("interrupted"), False),
])
def test_worker_fallback_never_replays_partial_audio(monkeypatch, tmp_path, failure, expect_fallback):
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(audio_worker.ks, "load_config", lambda: {
        "tts": "piper", "fallback_tts": "system", "temp_dir": str(tmp_path),
    })
    monkeypatch.setattr(audio_worker, "append_log", lambda _: None)
    monkeypatch.setattr(audio_worker.sys, "platform", "darwin")
    calls = []

    def fail(line, path, volume, **kw):
        assert path is None
        calls.append("stream")
        raise failure

    monkeypatch.setattr(piper_backend, "synthesize", fail)
    monkeypatch.setattr(audio_worker, "speak_system", lambda *a: calls.append("fallback"))
    if expect_fallback:
        assert audio_worker.speak_line("hello")
        assert calls == ["stream", "fallback"]
    else:
        with pytest.raises(piper_backend.PlaybackStarted):
            audio_worker.speak_line("hello")
        assert calls == ["stream"]
    assert not list(tmp_path.glob("*.wav"))


def test_piper_voice_test_honors_quiet_without_opening_device(monkeypatch, tmp_path):
    monkeypatch.setattr(audio_worker, "AUDIO_LOCK_PATH", tmp_path / "lock")
    monkeypatch.setattr(cli, "load_effective_config", lambda: {"tts": "piper", "speech_enabled": False})
    monkeypatch.setattr(piper_backend, "synthesize", lambda *a, **k: pytest.fail("must stay silent"))
    assert cli.tts_test(argparse.Namespace(text="test"), quiet=True) == 1


def test_failed_opt_in_install_leaves_existing_config_untouched(monkeypatch, tmp_path):
    cfg = tmp_path / "config.json"
    cfg.write_text('{"tts":"command","command":["piper"]}')
    monkeypatch.setattr(cli, "CONFIG_PATH", cfg)
    monkeypatch.setattr(cli, "detect_setup_environment", lambda: setup_flow.SetupEnvironment(
        "Darwin", True, False, "missing", True, "say", True))
    calls = []

    def fail_install(*, accept_license, managed):
        calls.append(accept_license)
        raise ValueError("model digest mismatch")

    monkeypatch.setattr(piper_backend, "install", fail_install)
    result = cli.apply_setup_plan(plan(install_piper=True, accept_piper_license=True), json_mode=True)
    assert calls == [True] and not result["ok"]
    assert result["steps"] == [{"name": "piper_install", "ok": False, "error": "model digest mismatch"}]
    assert json.loads(cfg.read_text()) == {"tts": "command", "command": ["piper"]}
    assert list(tmp_path.iterdir()) == [cfg]
