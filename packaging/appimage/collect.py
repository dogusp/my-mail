#!/usr/bin/env python3
"""Collects the libraries of the system that the AppImage carries.

    collect.py carried.txt outside.txt <folder>

Runs in the image the program was built in (packaging/bundle/Containerfile). Copies every library that
carried.txt says to carry, and what those need in turn, into <folder>/lib, their licences into
<folder>/licences, and writes into <folder>/packages.txt which source packages they are from. A library that
carried.txt does not name stops the build: whether to carry it has to be decided, not guessed.
"""

import re
import shutil
import subprocess
import sys
from pathlib import Path

FOLDER = Path("/usr/lib64")
# They have no licence to print.
PUBLIC_DOMAIN = {"sqlite-libs"}


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def lines(path):
    texts = (line.strip() for line in Path(path).read_text().splitlines())
    return [text for text in texts if text and not text.startswith("#")]


def licence_texts(package):
    """The licence files of an installed package; the older ones have theirs among the documentation."""
    files = output("rpm", "-q", "--licensefiles", "--docfiles", package).splitlines()
    named = re.compile(r"/(LICEN[CS]E|COPYING|COPYRIGHT|MPL)[^/]*$", re.IGNORECASE)
    return sorted({Path(line) for line in files if named.search(line) and Path(line).is_file()})


def main():
    where = dict(reversed(line.split(maxsplit=1)) for line in lines(sys.argv[1]))
    out = Path(sys.argv[3])
    (out / "lib").mkdir(parents=True)
    # What is loaded by its name is not in outside.txt.
    queue = lines(sys.argv[2]) + [name for name, how in where.items() if how == "carry"]
    seen, unknown, packages = set(), set(), {}
    while queue:
        name = queue.pop()
        if name in seen:
            continue
        seen.add(name)
        if name not in where:
            unknown.add(name)
        elif where[name] == "carry":
            library = FOLDER / name
            shutil.copyfile(library.resolve(), out / "lib" / name)
            (out / "lib" / name).chmod(0o755)
            package, source = output(
                "rpm", "-qf", "--qf", "%{NAME} %{SOURCERPM}", str(library.resolve())
            ).split()
            packages[package] = source
            queue += re.findall(r"\(NEEDED\).*\[(.+)\]", output("readelf", "-dW", str(library)))
    unneeded = where.keys() - seen
    if unknown or unneeded:
        sys.exit(f"{sys.argv[1]}: missing {sorted(unknown)}, not needed {sorted(unneeded)}")
    without = []
    for package, source in sorted(packages.items()):
        texts = licence_texts(package)
        if not texts:
            # The text is in another package of the same source.
            installed = output("rpm", "-qa", "--qf", "%{NAME} %{SOURCERPM}\n").splitlines()
            for sibling in sorted(line.split()[0] for line in installed if line.split()[1] == source):
                texts = texts or licence_texts(sibling)
        ours = Path(__file__).parent / "licences" / f"{package}.txt"
        if not texts and ours.is_file():
            # Rocky Linux leaves it out; this is the one in the source.
            texts = [ours]
        if not texts and package not in PUBLIC_DOMAIN:
            without.append(f"{package} ({source})")
        for text in texts:
            target = out / "licences" / package / text.name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(text, target)
    if without:
        sys.exit(f"no licence text: {without}")
    (out / "packages.txt").write_text("".join(f"{one}\n" for one in sorted(set(packages.values()))))


if __name__ == "__main__":
    main()
