"""Stage the original optional Hongguo module for the Windows installer."""
import argparse
import hashlib
import os
from pathlib import Path
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "src-tauri/crates/hpp/bundled/hongguo.zip"
RELEASE = "https://github.com/Xanerix/guoapp/releases/download/app-v2.0.6-118/guoapp-2.0.6%2B118-windows-x64.zip"
ARCHIVE_SHA = "0cfdc984c93be0c0170055fefeb46e6bfc7c9ce0907a9f236c3ee80db305b698"
MODULE_SHA = {
    "manifest.json": "6eaa89a6b2834b66636bd19fbf93d25d5d5d8227bb6f4dc6f3cb7fd285715370",
    "main.js": "b080de7d167beef2cb0c507d20e9a04c8eb7e0d1bd7826cd604a6ff931a3772e",
}


def stage(files):
    contents = {}
    for name, expected in MODULE_SHA.items():
        data = files[name].replace(b"\r\n", b"\n")
        if hashlib.sha256(data).hexdigest() != expected:
            raise ValueError(f"Unexpected Hongguo 1.0.9 {name}")
        contents[name] = data
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=OUTPUT.parent, delete=False) as tmp:
        temporary = Path(tmp.name)
    try:
        with zipfile.ZipFile(temporary, "w") as package:
            for name, data in contents.items():
                package.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)
        os.replace(temporary, OUTPUT)
    finally:
        temporary.unlink(missing_ok=True)


# Byte ranges of the two original go:embed resources in this exact public release.
# They were matched to the files the official client installs on first launch.
# Verify the whole archive before trusting the offsets, then verify each file.
RESOURCE_RANGES = {"manifest.json": (15662752, 1211), "main.js": (15701568, 157813)}


def stage_archive(archive):
    with archive.open("rb") as file:
        if hashlib.file_digest(file, "sha256").hexdigest() != ARCHIVE_SHA:
            raise ValueError("Unexpected official Guo Windows portable archive")
        with zipfile.ZipFile(file) as package, package.open("duanju_core.dll") as resources:
            files = {}
            for name, (offset, size) in RESOURCE_RANGES.items():
                resources.seek(offset)
                files[name] = resources.read(size)
    stage(files)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--module-dir", type=Path, help="Module folder from an official installation")
    mode.add_argument("--archive", type=Path, help="Previously downloaded official Windows portable ZIP")
    options = parser.parse_args()
    if options.module_dir:
        stage({name: (options.module_dir / name).read_bytes() for name in MODULE_SHA})
    elif options.archive:
        stage_archive(options.archive)
    else:
        with tempfile.TemporaryDirectory() as work:
            archive = Path(work) / "guo-windows.zip"
            urllib.request.urlretrieve(RELEASE, archive)
            stage_archive(archive)
