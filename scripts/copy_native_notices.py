"""Bundle native notices from the locked Cargo cache and build toolchain, offline."""

import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile

try:
    import tomllib
except ModuleNotFoundError:  # Tests on Python 3.10; the packager uses bundled 3.11.
    import tomli as tomllib


def copy_crate(pkg, cache, dest):
    tag = f"{pkg['name']}-{pkg['version']}"
    if pkg.get("source") != "registry+https://github.com/rust-lang/crates.io-index":
        raise ValueError(f"{tag}: unsupported notice source; review the dependency")
    for path in sorted(cache.glob(f"*/{tag}.crate")):
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() == pkg["checksum"]:
            break
    else:
        raise ValueError(f"{tag}: no cached archive matching Cargo.lock; run cargo fetch --locked")

    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as crate:
        manifest = tomllib.load(crate.extractfile(f"{tag}/Cargo.toml"))["package"]
        declared = Path(manifest["license-file"]) if manifest.get("license-file") else None
        copied = set()
        for entry in crate:
            rel = Path(entry.name).relative_to(tag)
            name = rel.name.upper()
            if not (name.startswith(("LICENSE", "COPYING", "COPYRIGHT", "NOTICE"))
                    or name == "UNLICENSE" or rel == declared):
                continue
            if entry.isdir():
                continue
            if ".." in rel.parts or not entry.isfile():
                raise ValueError(f"{tag}: unsafe notice entry {entry.name}")
            target = dest / tag / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(crate.extractfile(entry).read())
            copied.add(rel)
        if declared is not None and declared not in copied:
            raise ValueError(f"{tag}: missing declared license file {declared}")
        if declared is None and not any(
            p.name.upper().startswith(("LICENSE", "COPYING", "UNLICENSE")) for p in copied
        ):
            raise ValueError(f"{tag}: missing upstream license notice")
    return {k: pkg[k] for k in ("name", "version", "source", "checksum")} | {
        k: manifest[k] for k in ("license", "license-file", "repository") if k in manifest
    }


def copy_std(sysroot, revision, dest):
    dest.mkdir(parents=True)
    docs = [sysroot / "share/doc/rustc", sysroot / "share/doc/rust", sysroot]
    for name in ("COPYRIGHT-library.html", "COPYRIGHT", "LICENSE-MIT", "LICENSE-APACHE"):
        src = next((p / name for p in docs if (p / name).is_file()), None)
        if src:
            shutil.copyfile(src, dest / name)
    for directory in docs:
        if (directory / "licenses").is_dir():
            shutil.copytree(directory / "licenses", dest / "licenses")
            break
    repo = "https://github.com/rust-lang/rust"
    return {
        "license": "Apache-2.0 OR MIT (with component-specific exceptions)",
        "source": f"{repo}/tree/{revision}",
        "copyright": f"{repo}/blob/{revision}/COPYRIGHT",
        "license_texts": f"{repo}/tree/{revision}/LICENSES",
        "file_licenses": f"{repo}/blob/{revision}/license-metadata.json",
    }


def main(lock, dest):
    with lock.open("rb") as file:
        packages = tomllib.load(file)["package"]
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/cache"
    dest.mkdir(parents=True)  # A fresh bundle must never retain obsolete notices.
    crates = [copy_crate(pkg, cache, dest) for pkg in packages
              if not (pkg["name"] == "jarvis-line" and "source" not in pkg)]
    rustc = os.environ.get("RUSTC", "rustc")
    sysroot = Path(subprocess.check_output([rustc, "--print", "sysroot"], text=True).strip())
    version = subprocess.check_output([rustc, "-vV"], text=True)
    fields = dict(line.split(": ", 1) for line in version.splitlines() if ": " in line)
    revision = fields["commit-hash"] if fields["commit-hash"] != "unknown" else fields["release"]
    std = copy_std(sysroot, revision, dest / "rust-std")
    index = {"crates": crates, "rust-std": dict(std, version=fields["release"], revision=revision)}
    (dest / "metadata.json").write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
