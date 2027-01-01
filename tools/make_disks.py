#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Put disks for the PC-98 into one image for the board: Linux and FreeDOS, which it fetches, and the games.

    python3 tools/make_disks.py                 # Linux, DEEPER and FreeDOS
    python3 tools/make_disks.py --deeper-only   # DEEPER alone, nothing is downloaded
    python3 tools/make_disks.py --bentlight     # BENT LIGHT alone, nothing is downloaded

Writes build/pc98_fs.img. Linux and FreeDOS are the work of others under the GPL. They are
downloaded from where their authors publish them, checked, and kept in third_party/. They are not
part of this repository; do not upload the image unless you follow the GPL.
"""

import argparse
import hashlib
import lzma
import os
import subprocess
import sys
import urllib.request
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LINUX = (
    "https://github.com/awemorris/linux-pc98/releases/download/v0.13.0/linux-pc98-i386sx-busybox-ide.img.xz",
    "2714716e1b28599e0c807a111b1d33ad3d11d41fba116d617a65fd1eb5030487",
)
FREEDOS = (
    "https://github.com/lpproj/fdkernel/releases/download/test-20220120-cherrypick/fd98_2hd144_20220123.zip",
    "ad12a889bae25dde5be566fccc44188f21762e241b7ff14ced3d2eac5114f5fa",
)


def path(*parts):
    return os.path.join(ROOT, *parts)


def fetch(source, folder):
    """Download once; stop if it is not the file this was tested with."""
    url, sha256 = source
    os.makedirs(path("third_party", folder), exist_ok=True)
    target = path("third_party", folder, url.rsplit("/", 1)[1])
    if not os.path.exists(target):
        print(f"Downloading {url}")
        try:
            with urllib.request.urlopen(url, timeout=60) as reply:
                data = reply.read()
        except OSError as error:
            sys.exit(f"Could not download it: {error}\nDownload it with a browser and put it at {target}")
        with open(target, "wb") as f:
            f.write(data)
    with open(target, "rb") as f:
        found = hashlib.sha256(f.read()).hexdigest()
    if found != sha256:
        sys.exit(f"{target} is not the expected file (SHA-256 {found}). Delete it and try again.")
    return target


def run(tool, *args):
    subprocess.run([sys.executable, path("tools", tool), *args], check=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--deeper-only", action="store_true", help="leave out Linux and FreeDOS")
    ap.add_argument("--bentlight", action="store_true", help="BENT LIGHT alone: the board starts it in the place of Linux")
    ap.add_argument("-o", "--output", default=path("build", "pc98_fs.img"))
    args = ap.parse_args()
    os.makedirs(path("build"), exist_ok=True)

    disks = ["DEEPER98.IMG=" + path("games", "deeper", "DEEPER98.IMG")]
    if args.bentlight:
        # Too large for the memory of the board, so it is read piece by piece, like the disk of Linux.
        run("make_sparse98.py", path("games", "bentlight", "BENT98.IMG"), "-o", path("build", "BENT98.S98"))
        disks = [path("build", "BENT98.S98")]
    elif not args.deeper_only:
        raw = path("build", "linux.img")
        with lzma.open(fetch(LINUX, "linux-pc98")) as src, open(raw, "wb") as dst:
            dst.write(src.read())
        run("make_sparse98.py", raw, "-o", path("build", "LINUX98.S98"))
        os.remove(raw)
        with zipfile.ZipFile(fetch(FREEDOS, "freedos98")) as z, open(path("build", "FD98.HDM"), "wb") as dst:
            dst.write(z.read("fd98_2hd.img"))
        disks = [path("build", "LINUX98.S98"), *disks, path("build", "FD98.HDM")]
    run("make_flashfs.py", "-o", args.output, *disks)


if __name__ == "__main__":
    main()
