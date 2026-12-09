"""Build-time only. Stage CPU speech libraries into a fresh portable runtime.

Other runtime components may already exist; lib/ is reserved for the pinned
voice libraries. Owned files/directories must not already exist.
No wheel is imported or installed. No target executable is run by this tool.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tarfile
import tempfile
from urllib.parse import urlsplit
from urllib.request import Request, urlopen
import zipfile


PINS = json.loads(Path(__file__).with_suffix(".json").read_text(encoding="utf-8"))
MAX_DOWNLOAD = 128 * 1024 * 1024
MAX_MEMBER = 64 * 1024 * 1024


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for block in iter(lambda: src.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def check(path, expected):
    if sha256(path) != expected:
        raise ValueError(f"SHA-256 mismatch: {path.name}")


def fetch(cache, url, expected, name=None):
    dest = cache / (name or urlsplit(url).path.rsplit("/", 1)[-1])
    if dest.exists():
        check(dest, expected)
        return dest
    if urlsplit(url).scheme != "https":
        raise ValueError("artifact downloads require HTTPS")
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        candidate = Path(tmp) / "artifact"
        with urlopen(Request(url, headers={"User-Agent": "jarvis-line-packager"}), timeout=90) as src:
            if urlsplit(src.geturl()).scheme != "https":
                raise ValueError("insecure artifact redirect")
            with candidate.open("xb") as out:
                for block in iter(lambda: src.read(1024 * 1024), b""):
                    if out.tell() + len(block) > MAX_DOWNLOAD:
                        raise ValueError(f"oversized archive: {dest.name}")
                    out.write(block)
        check(candidate, expected)
        candidate.replace(dest)
    return dest


def data_name(name):
    parts = name.split("/")
    if any(not re.fullmatch(r"[A-Za-z0-9_! .+-]+", p) or p in (".", "..") or
           p.endswith((" ", ".")) or re.fullmatch(r"CON|PRN|NUL|AUX|(?:COM|LPT)[0-9]",
           p.split(".")[0].rstrip().upper()) for p in parts):
        raise ValueError(f"unsafe dictionary path: {name!r}")
    return Path(*parts)


def relocate_espeak(path):
    # Both digest-pinned ELFs contain exactly this DT_RUNPATH. Preserve .dynstr
    # offsets and size. The final payload digest covers the complete modified ELF.
    old = b"/home/runner/work/espeakng-loader/espeakng-loader/espeak-ng/_dynamic/lib\0"
    data = path.read_bytes()
    if not data.startswith(b"\x7fELF") or data.count(old) != 1:
        raise ValueError("unexpected eSpeak ELF RUNPATH")
    path.write_bytes(data.replace(old, b"$ORIGIN\0".ljust(len(old), b"\0")))


def copy_member(archive, name, dest):
    if isinstance(archive, zipfile.ZipFile):
        info = archive.getinfo(name)
        if info.is_dir() or stat.S_IFMT(info.external_attr >> 16) not in (0, stat.S_IFREG):
            raise ValueError(f"not a regular archive member: {name}")
        size = info.file_size
        opener = archive.open
    else:
        info = archive.getmember(name)
        if not info.isfile():
            raise ValueError(f"not a regular archive member: {name}")
        size = info.size
        opener = archive.extractfile
    if not 0 <= size <= MAX_MEMBER:
        raise ValueError(f"oversized member: {name}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with opener(info) as src, dest.open("xb") as out:
        shutil.copyfileobj(src, out)
        if out.tell() != size:
            raise ValueError(f"incomplete member: {name}")


def stage(stage_dir, cache, target):
    t = PINS["targets"][target]
    win = target.startswith("windows-")
    version = PINS["ort_version"]
    ort_url = f"https://github.com/microsoft/onnxruntime/releases/download/v{version}/{t['ort']}"
    ort = fetch(cache, ort_url, t["ort_sha256"])
    licenses = stage_dir / "licenses"
    lib = stage_dir / "lib"
    root = ort.stem
    with (zipfile.ZipFile(ort) if win else tarfile.open(ort, "r:gz")) as archive:
        primary = "onnxruntime.dll" if win else "libonnxruntime.so"
        member = primary if win else f"{primary}.{version}"
        copy_member(archive, f"{root}/lib/{member}", lib / primary)
        provider = "onnxruntime_providers_shared.dll" if win else "libonnxruntime_providers_shared.so"
        copy_member(archive, f"{root}/lib/{provider}", lib / provider)
        for name in ("LICENSE", "ThirdPartyNotices.txt", "Privacy.md", "GIT_COMMIT_ID"):
            copy_member(archive, f"{root}/{name}", licenses / "onnxruntime" / name)

    wheel = fetch(cache, t["wheel"], t["wheel_sha256"])
    with zipfile.ZipFile(wheel) as archive:
        espeak = "espeak-ng.dll" if win else "libespeak-ng.so"
        copy_member(archive, "espeakng_loader/" + espeak, lib / ("libespeak-ng.dll" if win else espeak))
        prefix = "espeakng_loader/espeak-ng-data/"
        dest = stage_dir / "share/espeak-ng-data"
        seen = set()
        for info in archive.infolist():
            if not info.filename.startswith(prefix) or info.is_dir():
                continue
            rel = data_name(info.filename[len(prefix):])
            if rel.as_posix().casefold() in seen:
                raise ValueError(f"duplicate dictionary: {rel}")
            seen.add(rel.as_posix().casefold())
            copy_member(archive, info.filename, dest / rel)
        if len(seen) != 364 or not {"phondata", "phonindex", "phontab", "en_dict", "lang/gmw/en"} <= seen:
            raise ValueError("incomplete pinned eSpeak dictionary set")
    if not win:
        relocate_espeak(lib / "libespeak-ng.so")

    sources = {}
    for key, notices in (("espeak_source", ("COPYING", "COPYING.UCD", "COPYING.BSD2", "COPYING.APACHE")),
                         ("sonic_source", ("LICENSE",)), ("loader_source", ())):
        pin = PINS[key]
        url = f"https://codeload.github.com/{pin['repo']}/tar.gz/{pin['revision']}"
        root = pin["repo"].split("/")[-1] + "-" + pin["revision"]
        src = fetch(cache, url, pin["sha256"], root + ".tar.gz")
        notice_dir = licenses / ("sonic" if key == "sonic_source" else "espeak-ng")
        notice_dir.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, notice_dir / src.name)
        with tarfile.open(src, "r:gz") as archive:
            for name in notices:
                copy_member(archive, f"{root}/{name}", notice_dir / name)
        sources[key] = dict(pin, url=url)

    # Supply the build/postprocessing recipe with the corresponding eSpeak source.
    for recipe in (Path(__file__), Path(__file__).with_suffix(".json")):
        shutil.copyfile(recipe, licenses / "espeak-ng" / (recipe.name + ".txt"))
    (licenses / "espeak-ng/BUILD-NOTICE.txt").write_text(
        "The wheel is used only as a native binary/data container, never installed.\n"
        "The included loader source contains the upstream build recipe; the eSpeak NG and\n"
        "Sonic archives contain its pinned sources. Linux modification: replace the upstream\n"
        "runner-specific DT_RUNPATH with $ORIGIN. See the adjacent .py.txt and .json.txt.\n"
        "Windows modification: rename espeak-ng.dll to libespeak-ng.dll; bytes unchanged.\n",
        encoding="utf-8")

    if win:
        pin = PINS["vc_redist"]
        with zipfile.ZipFile(fetch(cache, pin["url"], pin["sha256"])) as archive:
            for name in ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"):
                copy_member(archive, pin["prefix"] + name, lib / name)
        vc = licenses / "msvc"
        vc.mkdir()
        (vc / "NOTICE.txt").write_text(
            "Microsoft Visual C++ v143 x64 Redistributable, Copyright Microsoft Corporation.\n"
            "Unmodified release DLLs from the Visual Studio 2022 CRT Redist X64 package.\n"
            "Distribution is subject to the publisher's applicable Visual Studio license terms.\n"
            "License terms: https://visualstudio.microsoft.com/license-terms/\n"
            "Distributable list: https://learn.microsoft.com/visualstudio/releases/2022/redistribution\n",
            encoding="utf-8")
        sources["vc_redist"] = pin

    staged = {p.relative_to(stage_dir).as_posix(): sha256(p) for p in lib.iterdir()}
    if staged != t["libraries"]:
        raise ValueError("staged library set or payload SHA-256 differs from the target manifest")
    provenance = dict(target=target, onnxruntime=ort_url, **t, sources=sources)
    (licenses / "voice-libs.json").write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8")


def link(path):
    return path.is_symlink() or (path.exists() and
        getattr(path.lstat(), "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def publish(stage_dir, output):
    # Preflight all owned entries before merging into another worker's runtime.
    moves = []
    for folder in stage_dir.iterdir():
        parent = output / folder.name
        if link(output) or link(parent) or (parent.exists() and not parent.is_dir()):
            raise ValueError(f"unsafe output directory: {parent}")
        if folder.name == "lib" and parent.is_dir():
            for existing in parent.iterdir():
                name = existing.name.lower()
                if name.endswith((".dll", ".so")) or ".so." in name:
                    raise FileExistsError(f"unexpected pre-existing runtime library: {existing}")
        for src in folder.iterdir():
            dest = parent / src.name
            if dest.exists() or link(dest):
                raise FileExistsError(f"use a clean voice staging directory: {dest}")
            moves.append((src, dest))
    for src, dest in moves:
        dest.parent.mkdir(parents=True, exist_ok=True)
        src.rename(dest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=sorted(PINS["targets"]))
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--cache", type=Path, help="Optional verified build download cache (outside output)")
    args = parser.parse_args()
    output = args.output.absolute()
    if args.cache and args.cache.resolve().is_relative_to(output.resolve()):
        parser.error("--cache must be outside --output")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".jl-voice-", dir=output.parent) as tmp:
        temp = Path(tmp)
        stage(temp / "stage", args.cache or temp / "cache", args.target)
        publish(temp / "stage", output)
    print(f"Verified and staged {args.target} native voice libraries, dictionaries and notices in {output}")


if __name__ == "__main__":
    main()
