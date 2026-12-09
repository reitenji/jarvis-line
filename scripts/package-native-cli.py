"""Build a relocatable native CLI archive on its target OS (maintainers only)."""
import argparse
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    system = platform.system().lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    target = f"{system}-{arch}"
    if target not in {"windows-x86_64", "linux-x86_64", "linux-aarch64"}:
        parser.error("Use the macOS DMG build, or a supported native Windows/Linux build host.")
    args.output.mkdir(parents=True, exist_ok=True)
    manifest = ["--locked", "--manifest-path", str(ROOT / "native/Cargo.toml")]
    subprocess.run(["cargo", "fetch", *manifest], check=True)
    subprocess.run(["cargo", "build", "--release", "--bin", "jarvis-line", *manifest], check=True)
    cargo_target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "native/target"))
    exe = "jarvis-line.exe" if system == "windows" else "jarvis-line"
    name = f"JarvisLine-{target}"
    with tempfile.TemporaryDirectory(prefix="jarvis-cli-build-") as temp:
        stage = Path(temp) / name
        (stage / "bin").mkdir(parents=True)
        shutil.copy2(cargo_target / "release" / exe, stage / "bin")
        subprocess.run([sys.executable, str(ROOT / "scripts/bundle-portable-voice-libs.py"),
                        "--target", target, "--output", str(stage)], check=True)
        (stage / "licenses").mkdir(exist_ok=True)
        shutil.copy2(ROOT / "THIRD_PARTY_NOTICES.md", stage / "licenses")
        shutil.copy2(ROOT / "LICENSE", stage / "LICENSE")
        subprocess.run([sys.executable, str(ROOT / "scripts/copy_native_notices.py"),
                        str(ROOT / "native/Cargo.lock"), str(stage / "licenses/native")], check=True)
        (stage / ".jarvis-line-native-plugin-hook").touch()
        deps = ["onnxruntime.dll", "libespeak-ng.dll"] if system == "windows" else [
            "libonnxruntime.so", "libespeak-ng.so"]
        for file in [*(stage / "lib" / lib for lib in deps), stage / "share/espeak-ng-data/phondata"]:
            if not file.is_file() or not file.stat().st_size:
                raise ValueError(f"Missing native dependency: {file.name}")
        fmt = "zip" if system == "windows" else "gztar"
        print(shutil.make_archive(str(args.output.resolve() / name), fmt, temp, name))


if __name__ == "__main__":
    main()
