#!/usr/bin/env python3
"""Puts the licence texts beside Qt's lists of its parts, and knows before a build whether they are all there.

    licences.py <linux|macos|windows> <the folder of lists> <the folder to fill>
    licences.py --note <linux|macos|windows> <the folder of lists>
    licences.py --check

Qt's lists (SPDX) name each part, its authors and its licence, but the text only of licences that have no name in
SPDX. The others are in licences/spdx, taken from the folder LICENSES of Qt's sources. Which of them each system needs is
noted in licences/needed.txt, for the systems differ: Qt brings its own FreeType and zlib on Windows and macOS, and uses
the system's GLib on Linux.

The first form is part of a build. It stops when the lists name other licences than noted, or one has no text. The third
needs no Qt, so CI asks it at every push: whether each system's note was made with the archives of Qt it is built with
now, and whether every noted text is there and none is of no use. After a new Qt, unpack its archives and run the second
form on their folder sbom.
"""

import hashlib
import re
import shutil
import sys
from pathlib import Path

BUNDLE = Path(__file__).resolve().parent
TEXTS = BUNDLE / "licences" / "spdx"
NOTES = BUNDLE / "licences" / "needed.txt"
# Where each system's archives are listed, and what their addresses there begin with.
PORTS = BUNDLE.parent.parent / ".github" / "ports" / "qt.txt"
ARCHIVES = {"linux": (BUNDLE / "qt.txt", ""), "macos": (PORTS, "mac_x64/"), "windows": (PORTS, "windows_x86/")}
NOT_A_LICENCE = {"AND", "OR", "WITH", "NONE", "NOASSERTION"}
HEAD = """\
# Which texts of the folder spdx each system needs, written by licences.py --note, never by hand.
# <system> <SHA-256 over the checksums of its archives of Qt> <licences>
"""


def needed(lists):
    """The licences these lists name without their text."""
    named, inside = set(), set()
    files = [file for file in sorted(lists.glob("*.spdx")) if not file.name.endswith(".source.spdx")]
    for file in files:
        content = file.read_text(encoding="utf-8")
        for terms in re.findall(r"^PackageLicense(?:Concluded|Declared): (.*)$", content, re.MULTILINE):
            named.update(re.findall(r"[^\s()]+", terms))
        inside.update(re.findall(r"^LicenseID: (\S+)$", content, re.MULTILINE))
    if not named:
        sys.exit(f"{lists}: {len(files)} lists, and no licence in them")
    return named - NOT_A_LICENCE - inside


def archives(system):
    """One checksum for all archives of Qt that a system is built with."""
    file, begin = ARCHIVES[system]
    lines = [line.split() for line in file.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]
    checksums = sorted(checksum for checksum, address, *_ in lines if address.startswith(begin))
    if not checksums:
        sys.exit(f"{file}: no archives for {system}")
    return hashlib.sha256("\n".join(checksums).encode()).hexdigest()


def notes():
    """System -> (checksum, licences)."""
    if not NOTES.exists():
        return {}
    lines = [line.split() for line in NOTES.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]
    return {system: (checksum, set(names)) for system, checksum, *names in lines}


def there():
    return {file.stem for file in TEXTS.glob("*.txt")}


def fill(system, lists, out):
    names, noted = needed(lists), notes()[system][1]
    if names != noted or not names <= there():
        sys.exit(
            f"{system}: no text for {sorted(names - there())}, not noted {sorted(names - noted)}, "
            f"noted and not named {sorted(noted - names)}"
        )
    out.mkdir(parents=True)
    for name in sorted(names):
        shutil.copyfile(TEXTS / f"{name}.txt", out / f"{name}.txt")


def note(system, lists):
    noted = notes()
    noted[system] = (archives(system), needed(lists))
    lines = [" ".join([name, checksum, *sorted(names)]) + "\n" for name, (checksum, names) in sorted(noted.items())]
    NOTES.write_bytes((HEAD + "".join(lines)).encode())


def check():
    noted, faults = notes(), []
    for system in ARCHIVES:
        if system not in noted:
            faults.append(f"{system} is not noted")
        elif noted[system][0] != archives(system):
            faults.append(f"{system} is built with another Qt than its note was made with: licences.py --note {system}")
    used = set().union(*(names for _, names in noted.values()))
    faults += [f"{name} has no text in licences/spdx" for name in sorted(used - there())]
    faults += [f"licences/spdx/{name}.txt is of no use to any system" for name in sorted(there() - used)]
    if faults:
        sys.exit("\n".join(faults))
    print(f"{len(used)} licence texts, all there for {', '.join(ARCHIVES)}")


def main():
    arguments = sys.argv[1:]
    if arguments == ["--check"]:
        check()
    elif len(arguments) == 3 and arguments[0] == "--note" and arguments[1] in ARCHIVES:
        note(arguments[1], Path(arguments[2]))
    elif len(arguments) == 3 and arguments[0] in ARCHIVES:
        fill(arguments[0], Path(arguments[1]), Path(arguments[2]))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
