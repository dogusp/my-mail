#!/usr/bin/env python3
"""Puts the licence texts beside Qt's lists of its parts.

    licences.py [--some] <the folder of lists> <the folder of texts> <the folder to fill>

Qt's lists (SPDX) name each part, its authors and its licence, but the text only of licences that have no name in
SPDX. The others are in packaging/bundle/licences/spdx, taken from the folder LICENSES of Qt's sources. Stops when a
licence that a list names has no text, or a text belongs to none. The texts are those of the Linux packages: with --some,
for the other systems, one that belongs to none is left out in silence.
"""

import re
import shutil
import sys
from pathlib import Path

NOT_A_LICENCE = {"AND", "OR", "WITH", "NONE", "NOASSERTION"}


def main():
    arguments = sys.argv[1:]
    some = arguments[0] == "--some"
    lists, texts, out = map(Path, arguments[some:])
    named, inside = set(), set()
    files = sorted(lists.glob("*.spdx"))
    for file in files:
        content = file.read_text(encoding="utf-8")
        for terms in re.findall(r"^PackageLicense(?:Concluded|Declared): (.*)$", content, re.MULTILINE):
            named.update(re.findall(r"[^\s()]+", terms))
        inside.update(re.findall(r"^LicenseID: (\S+)$", content, re.MULTILINE))
    needed = named - NOT_A_LICENCE - inside
    there = {file.stem for file in texts.glob("*.txt")}
    if not needed or not needed <= there or (needed != there and not some):
        sys.exit(f"{texts}: missing {sorted(needed - there)}, of no use {sorted(there - needed)} ({len(files)} lists)")
    out.mkdir(parents=True)
    for name in sorted(needed):
        shutil.copyfile(texts / f"{name}.txt", out / f"{name}.txt")


if __name__ == "__main__":
    main()
