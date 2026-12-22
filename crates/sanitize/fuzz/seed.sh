#!/usr/bin/env bash
# Fills fuzz/corpus/html with the fixtures of tests/corpus: every mail, and every hostile line
# (addresses that never settle and links in links among them).
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpus/html
cp ../tests/corpus/mail/*.html corpus/html/
grep -hv '^##' ../tests/corpus/hostile/*.txt | sed '/^$/d' | split -l 1 -a 4 - corpus/html/hostile-
