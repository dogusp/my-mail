#!/usr/bin/env python3
"""Puts the licence texts beside Qt's lists of its parts.

    licences.py <the folder of lists> <the folder of texts> <the folder to fill>

Qt's lists (SPDX) name each part, its authors and its licence, but the text only of licences that have no name in
SPDX. The others are in packaging/bundle/licences/spdx, taken from the folder LICENSES of Qt's sources. Stops when a
licence that a list names has no text, or a text belongs to none.
"""

import re
import shutil
import sys
from pathlib import Path

NOT_A_LICENCE = {"AND", "OR", "WITH", "NONE", "NOASSERTION"}


def main():
    lists, texts, out = map(Path, sys.argv[1:])
    named, inside = set(), set()
    files = sorted(lists.glob("*.spdx"))
    for file in files:
        content = file.read_text(encoding="utf-8")
        for terms in re.findall(r"^PackageLicense(?:Concluded|Declared): (.*)$", content, re.MULTILINE):
            named.update(re.findall(r"[^\s()]+", terms))
        inside.update(re.findall(r"^LicenseID: (\S+)$", content, re.MULTILINE))
    needed = named - NOT_A_LICENCE - inside
    there = {file.stem for file in texts.glob("*.txt")}
    if not needed or needed != there:
        sys.exit(f"{texts}: missing {sorted(needed - there)}, of no use {sorted(there - needed)} ({len(files)} lists)")
    out.mkdir(parents=True)
    for name in sorted(needed):
        shutil.copyfile(texts / f"{name}.txt", out / f"{name}.txt")


if __name__ == "__main__":
    main()
