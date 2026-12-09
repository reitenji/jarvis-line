"""Opt-in Windows CLI smoke test; creates its own Wine prefix, never uses a real profile."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


@unittest.skipUnless(os.environ.get("JARVIS_TEST_WINE_CLI"), "needs cross-linked Windows CLI and Wine")
class WindowsAuxiliaryTests(unittest.TestCase):
    def test_private_auxiliary_commands(self):
        exe = str(Path(os.environ["JARVIS_TEST_WINE_CLI"]).resolve(strict=True))
        wine = os.environ.get("JARVIS_TEST_WINE", "wine64")
        with tempfile.TemporaryDirectory() as root:
            env = dict(os.environ, WINEPREFIX=root, WINEDEBUG="-all")

            def call(*args, code=0):
                p = subprocess.run([wine, exe, *args], env=env, cwd=root, capture_output=True,
                                   text=True, errors="replace", timeout=90)
                self.assertEqual(p.returncode, code, (p.stdout, p.stderr))
                self.assertNotIn("PRIVATE", p.stdout + p.stderr)
                return p.stdout.strip()

            self.assertEqual(json.loads(call("trace", "--json")), [])
            users = Path(root) / "drive_c/users"
            home, = [p for p in users.iterdir() if (p / "AppData/Local").is_dir()]
            hooks = home / ".codex/hooks"
            hooks.mkdir(parents=True, exist_ok=True)
            log = hooks / "jarvis_line_watcher.log"
            log.write_text("1234567890123 watch-add PRIVATE\n1 job-done duration_ms=11 line=PRIVATE\n")
            self.assertIn("1234567890123 watch-add", call("logs", "tail", "watcher"))
            (hooks / "jarvis_line_trace.jsonl").write_text(
                '{"event":"queued","ts_ms":1,"phase":"final","line":"PRIVATE"}\n')
            self.assertEqual(json.loads(call("trace", "--json")),
                             [{"event": "queued", "ts_ms": 1, "phase": "final"}])
            call("trace", "--clear")
            self.assertEqual(json.loads(call("trace", "--json")), [])
            (hooks / "jarvis_line_audio_queue.json").write_text('{"jobs":[{"line":"PRIVATE"}]}')
            self.assertIn('"queue_jobs": 1', call("support-report", "--full"))
            call("support-report", "--output", "report.md")
            report = Path(root) / "report.md"
            self.assertNotIn("PRIVATE", report.read_text())
            self.assertIn("1 job-done\n", report.read_text())
            call("support-report", "--output", "report.md", code=1)
            rotated = log.with_suffix(".log.1")
            rotated.write_text("old")
            os.utime(rotated, (1_000_000_000, 1_000_000_000))
            self.assertEqual(json.loads(call("cleanup", "status", "--json"))["eligible_files"], 1)
            self.assertEqual(json.loads(call("cleanup", "run", "--json"))["removed_files"], 1)
            self.assertFalse(rotated.exists())
            self.assertTrue(log.exists())
            self.assertIn("JarvisLine-windows-x86_64.zip", call("update", "apply", code=1))
            call("update", "configure", "--enabled=false")
            cfg = json.loads((hooks / "jarvis_line_config.json").read_text())
            self.assertIs(cfg["update_check_enabled"], False)
            call("update", "check", "--repo", "PRIVATE", code=2)


if __name__ == "__main__":
    unittest.main()
