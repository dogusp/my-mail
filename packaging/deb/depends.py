#!/usr/bin/env python3
"""Prints the Depends field from the libraries the prepared folder is linked to.

    depends.py depends.txt outside.txt

Fails when a library has no package in the list, or the list has one that nothing needs.
"""

import sys
from pathlib import Path


def lines(path):
    texts = (line.strip() for line in Path(path).read_text().splitlines())
    return [text for text in texts if text and not text.startswith("#")]


def main():
    table = dict(line.split(maxsplit=1) for line in lines(sys.argv[1]))
    needed = set(lines(sys.argv[2]))
    unknown, unneeded = needed - table.keys(), table.keys() - needed
    if unknown or unneeded:
        sys.exit(f"{sys.argv[1]}: missing {sorted(unknown)}, not needed {sorted(unneeded)}")
    print(", ".join(sorted(set(table.values()))))


if __name__ == "__main__":
    main()
