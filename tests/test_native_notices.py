import hashlib
import io
import runpy
import tarfile
from pathlib import Path

import pytest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/copy_native_notices.py"


def test_locked_crate_notices(tmp_path):
    helper = runpy.run_path(str(SCRIPT))
    cache = tmp_path / "cache/crates.io"
    cache.mkdir(parents=True)
    archive = cache / "example-1.0.0.crate"
    notices = ["LICENSE-MIT", "LICENSE-UNICODE", "COPYING.txt", "UNLICENSE", "legal/terms"]
    with tarfile.open(archive, "w:gz") as crate:
        files = {name: f"{name}: © upstream".encode() for name in notices}
        files["Cargo.toml"] = b'[package]\nlicense-file = "legal/terms"\n'
        files["src/lib.rs"] = b"not shipped"
        for name, data in files.items():
            member = tarfile.TarInfo(f"example-1.0.0/{name}")
            member.size = len(data)
            crate.addfile(member, io.BytesIO(data))
    pkg = dict(name="example", version="1.0.0", checksum=hashlib.sha256(archive.read_bytes()).hexdigest(),
               source="registry+https://github.com/rust-lang/crates.io-index")
    out = tmp_path / "out"
    meta = helper["copy_crate"](pkg, cache.parent, out)
    assert meta["checksum"] == pkg["checksum"]
    assert meta["license-file"] == "legal/terms"
    assert {p.relative_to(out / "example-1.0.0").as_posix(): p.read_bytes()
            for p in out.rglob("*") if p.is_file()} == {name: files[name] for name in notices}
    archive.write_bytes(b"wrong archive")
    with pytest.raises(ValueError, match="example-1.0.0"):
        helper["copy_crate"](pkg, cache.parent, tmp_path / "bad")


def test_std_notices_and_stripped_toolchain(tmp_path):
    helper = runpy.run_path(str(SCRIPT))
    sysroot = tmp_path / "sysroot"
    rev = "a" * 40
    info = helper["copy_std"](sysroot, rev, tmp_path / "stripped")
    assert rev in info["source"]
    assert info["license"] == "Apache-2.0 OR MIT (with component-specific exceptions)"
    docs = sysroot / "share/doc/rustc"
    (docs / "licenses").mkdir(parents=True)
    (docs / "COPYRIGHT-library.html").write_bytes(b"std notice")
    (docs / "licenses/Unicode-3.0.txt").write_bytes(b"unicode")
    helper["copy_std"](sysroot, rev, tmp_path / "complete")
    assert (tmp_path / "complete/COPYRIGHT-library.html").read_bytes() == b"std notice"
    assert (tmp_path / "complete/licenses/Unicode-3.0.txt").read_bytes() == b"unicode"
