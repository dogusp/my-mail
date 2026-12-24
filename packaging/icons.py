#!/usr/bin/env python3
"""Draws the icons for Windows and macOS from the one drawing, packaging/flatpak/io.github.dogusp.my-mail.svg.

    icons.py            writes windows/my-mail.ico, windows/my-mail.png and macos/my-mail.icns
    icons.py --check    fails when one of them was drawn from another drawing

Both kinds are containers of PNG pictures. The drawing is done by ImageMagick with librsvg, which GitHub's machines for
the two systems don't have, so the results are in git. As every version of librsvg draws a little differently, --check
compares the drawing's checksum, which every picture carries as a text.
"""

import hashlib
import struct
import subprocess
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
DRAWING = HERE / "flatpak" / "io.github.dogusp.my-mail.svg"
# Windows draws the sizes between these itself.
ICO = [16, 20, 24, 32, 40, 48, 64, 256]
# The kinds of an ICNS that hold a PNG, with their size in pixels: 16 to 512 points, each once more for screens with twice
# as many.
ICNS = [("icp4", 16), ("icp5", 32), ("ic11", 32), ("ic12", 64), ("ic07", 128), ("ic13", 256), ("ic08", 256)]
ICNS += [("ic14", 512), ("ic09", 512), ("ic10", 1024)]
FILES = [HERE / "windows/my-mail.ico", HERE / "windows/my-mail.png", HERE / "macos/my-mail.icns"]


def draw(size, mark):
    command = ["magick", "-background", "none", "-density", str(96 * size / 128), str(DRAWING), "-resize", f"{size}x{size}"]
    command += ["-depth", "8", "-strip", "-define", "png:exclude-chunks=date,time", "png32:-"]
    png = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout
    chunk = b"tEXtdrawing\0" + mark.encode()
    chunk = struct.pack(">I", len(chunk) - 4) + chunk + struct.pack(">I", zlib.crc32(chunk))
    # Before the last chunk, which has no content.
    return png[:-12] + chunk + png[-12:]


def ico(pictures):
    head, body, at = struct.pack("<HHH", 0, 1, len(pictures)), b"", 6 + 16 * len(pictures)
    for size, png in pictures:
        # 0 stands for 256.
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), at + len(body))
        body += png
    return head + body


def icns(pictures):
    body = b"".join(kind.encode() + struct.pack(">I", 8 + len(png)) + png for kind, png in pictures)
    return b"icns" + struct.pack(">I", 8 + len(body)) + body


def main():
    mark = hashlib.sha256(DRAWING.read_bytes()).hexdigest()
    if sys.argv[1:] == ["--check"]:
        old = [str(file) for file in FILES if mark.encode() not in file.read_bytes()]
        if old:
            sys.exit(f"drawn from another drawing, run packaging/icons.py: {', '.join(old)}")
        return
    pictures = {size: draw(size, mark) for size in {*ICO, *(size for _, size in ICNS)}}
    FILES[0].write_bytes(ico([(size, pictures[size]) for size in ICO]))
    FILES[1].write_bytes(pictures[256])
    FILES[2].write_bytes(icns([(kind, pictures[size]) for kind, size in ICNS]))


if __name__ == "__main__":
    main()
