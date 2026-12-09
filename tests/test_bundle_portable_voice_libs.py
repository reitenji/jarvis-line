import hashlib
import importlib.util
import os
from pathlib import Path
import stat
import zipfile

import pytest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/bundle-portable-voice-libs.py"
spec = importlib.util.spec_from_file_location("bundle_portable_voice_libs", SCRIPT)
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


def test_cache_requires_the_pinned_bytes(tmp_path):
    cached = tmp_path / "fixture.zip"
    cached.write_bytes(b"expected")
    digest = hashlib.sha256(b"expected").hexdigest()
    assert bundle.fetch(tmp_path, "https://invalid.example/fixture.zip", digest) == cached
    cached.write_bytes(b"modified")
    with pytest.raises(ValueError, match="SHA-256"):
        bundle.fetch(tmp_path, "https://invalid.example/fixture.zip", digest)


@pytest.mark.parametrize("name", ["../escape", "/absolute", "foo\\escape", "C:escape",
                                  "NUL.txt", "foo/../escape", "name:ads", "ends."])
def test_data_names_must_be_portable(name):
    with pytest.raises(ValueError):
        bundle.data_name(name)


def test_no_symlink_archive_members(tmp_path):
    archive = tmp_path / "input.zip"
    with zipfile.ZipFile(archive, "w") as out:
        info = zipfile.ZipInfo("lib.dll")
        info.external_attr = (stat.S_IFLNK | 0o777) << 16
        out.writestr(info, "elsewhere")
    with zipfile.ZipFile(archive) as z, pytest.raises(ValueError, match="regular"):
        bundle.copy_member(z, "lib.dll", tmp_path / "payload")
    assert not (tmp_path / "payload").exists()


def test_publish_preserves_existing_runtime(tmp_path):
    stage, out = tmp_path / "stage", tmp_path / "runtime"
    (stage / "lib").mkdir(parents=True)
    (out / "lib").mkdir(parents=True)
    (stage / "lib/a.dll").write_bytes(b"new")
    (stage / "lib/z.dll").write_bytes(b"conflict")
    (out / "lib/z.dll").write_bytes(b"old")
    with pytest.raises(FileExistsError):
        bundle.publish(stage, out)
    assert not (out / "lib/a.dll").exists()
    assert (out / "lib/z.dll").read_bytes() == b"old"


@pytest.mark.parametrize("extra", ["extra.DLL", "libextra.so", "libextra.so.1"])
def test_publish_rejects_unpinned_loadable_files(tmp_path, extra):
    stage, out = tmp_path / "stage", tmp_path / "runtime"
    (stage / "lib").mkdir(parents=True)
    (out / "lib").mkdir(parents=True)
    (stage / "lib/voice.so").write_bytes(b"verified")
    (out / "lib" / extra).write_bytes(b"foreign")
    with pytest.raises(FileExistsError, match="pre-existing runtime library"):
        bundle.publish(stage, out)
    assert not (out / "lib/voice.so").exists()


@pytest.mark.parametrize("target", sorted(bundle.PINS["targets"]))
def test_real_pinned_archives(target, tmp_path):
    cache = os.getenv("JARVIS_PORTABLE_VOICE_TEST_CACHE")
    if not cache:
        pytest.skip("set JARVIS_PORTABLE_VOICE_TEST_CACHE for the release artifact checks")
    bundle.stage(tmp_path, Path(cache), target)
    pin = bundle.PINS["targets"][target]
    assert {p.relative_to(tmp_path).as_posix(): bundle.sha256(p)
            for p in (tmp_path / "lib").iterdir()} == pin["libraries"]
    assert not any(p.suffix in {".py", ".whl", ".exe"} for p in tmp_path.rglob("*"))
    assert len([p for p in (tmp_path / "share/espeak-ng-data").rglob("*") if p.is_file()]) == 364
    assert (tmp_path / "licenses/onnxruntime/ThirdPartyNotices.txt").stat().st_size > 0
    assert (tmp_path / "licenses/espeak-ng/COPYING").stat().st_size > 0
