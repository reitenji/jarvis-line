"""Exercise the graphical setup contract without using the developer's installation."""

import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

def main(cli: str) -> None:
    with tempfile.TemporaryDirectory(prefix="jarvis-dmg-home-") as home:
        env = {"HOME": home, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "TMPDIR": home}
        commands = ("setup init voice install uninstall start stop restart status queue config "
                    "tts kokoro piper instructions emit logs trace cleanup diagnostics doctor "
                    "support-report migrate-config update").split()
        for command in commands:
            subprocess.run([cli, command, "--help"], cwd=home, env=env, check=True,
                           stdout=subprocess.DEVNULL, timeout=30)

        def run(*args: str, plan: dict | None = None) -> dict:
            result = subprocess.run(
                [cli, *args], input=json.dumps(plan) if plan else None, text=True,
                capture_output=True, cwd=home, env=env, timeout=60,
            )
            assert result.returncode == 0, (args, result.stdout, result.stderr)
            return json.loads(result.stdout)

        inspection = run("setup", "inspect", "--json")
        assert inspection["needs_setup"]
        assert inspection["environment"]["system_tts_ready"]
        assert not inspection["environment"]["kokoro_ready"]
        piper = next(o for o in inspection["backend_options"] if o["id"] == "piper")
        assert piper["available"] and piper["requires_install"] and not piper["ready"]
        plan = dict(version=1, language="English", tts="system", speak_mode="final_only",
                    agent_target="agents", instruction_scope="global", start_runtime=False,
                    test_voice=False)
        denied = subprocess.run([cli, "setup", "apply", "--stdin", "--json"],
                                input=json.dumps({**plan, "tts": "piper", "install_piper": True}),
                                cwd=home, env=env, text=True, capture_output=True, timeout=30)
        assert denied.returncode != 0 and not json.loads(denied.stdout)["ok"]
        support = Path(home) / "Library/Application Support/Jarvis Line"
        assert not (support / "Voices").exists() and not (support / "config.json").exists()
        applied = run("setup", "apply", "--stdin", "--json", plan=plan)
        assert applied["ok"] and applied["instruction"]["text"]
        assert not list(Path(home).rglob("AGENTS.md"))
        assert not (Path(home) / ".codex" / "hooks.json").exists()
        inspection = run("setup", "inspect", "--json")
        assert not inspection["needs_setup"] and inspection["current"]["tts"] == "system"
        assert not inspection["environment"]["kokoro_ready"]
        assert (support / "config.json").is_file() and not (support / "Voices").exists()
        print("macos_clean_home_setup_ok")
        # A hosted macOS runner need not have Codex. Exercise its actual binary when available.
        if any(Path(app).is_file() for app in (
            "/Applications/Codex.app/Contents/Resources/codex",
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
        )):
            applied = run("setup", "apply", "--stdin", "--json",
                          plan={**plan, "agent_target": "codex", "install_codex_hook": True,
                                "start_runtime": True})
            doctor = next(step for step in applied["steps"] if step["name"] == "doctor")
            assert doctor["status"] == "waiting-for-codex-session"
            hooks = json.loads((Path(home) / ".codex/hooks.json").read_text())["hooks"]
            command = shlex.split(hooks["SessionStart"][0]["hooks"][0]["command"])
            assert Path(command[0]).parent == Path(cli).parent
            subprocess.run(command, cwd=home, env=env, input="{}", text=True,
                           check=True, timeout=30, capture_output=True)
            assert not list(Path(home).rglob("AGENTS.md"))
            print("macos_codex_connection_ok")
        # A user's own instructions and hooks must outlive the managed install.
        codex = Path(home) / ".codex"
        codex.mkdir(exist_ok=True)
        instructions = codex / "AGENTS.md"
        instructions.write_text("My instructions\n")
        hook_file = codex / "hooks.json"
        prior = json.loads(hook_file.read_text()) if hook_file.exists() else {"hooks": {}}
        foreign = {"hooks": [{"type": "command", "command": "/usr/bin/true"}]}
        prior["hooks"].setdefault("SessionStart", []).append(foreign)
        hook_file.write_text(json.dumps(prior))
        assert run("voice", "uninstall-app", "--yes", "--json")["ok"]
        assert instructions.read_text() == "My instructions\n"
        assert json.loads(hook_file.read_text())["hooks"]["SessionStart"] == [foreign]
        assert not (support / "config.json").exists()
        print("macos_clean_uninstall_ok")


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve()))
