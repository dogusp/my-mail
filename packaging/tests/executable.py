#!/usr/bin/env python3
"""Reads what `cargo test --no-run --message-format=json` says, and prints where the test of this name is."""

import json
import sys

found = None
for line in sys.stdin:
    made = json.loads(line) if line.startswith("{") else {}
    if made.get("executable") and made["target"]["name"] == sys.argv[1]:
        found = made["executable"]
if not found:
    sys.exit(f"cargo built no test {sys.argv[1]}")
print(found)
