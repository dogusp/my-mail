#!/usr/bin/env bash
# Fills the corpora from the made-up messages of the tests.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpus/read corpus/write corpus/mbox
cp ../tests/corpus/*.eml corpus/read/
for file in ../tests/corpus/*.eml; do
    {
        printf 'From mara@example.com Wed Jan  3 01:05:34 1996\n'
        cat "$file"
        printf '\nFrom - Wed Jan  3 01:05:34 1996\nContent-Length: 2\n\na\n\n'
    } > "corpus/mbox/$(basename "$file" .eml).mbox"
done
printf 'Weber, M\u00e4ra\001Gr\u00fc\u00dfe =?x\001Hello \nFrom me\n.\n-- \n\001<p>\u65e5\u672c</p>\001\u00fcber uns.pdf\001bytes\001B\u00e9n\001keydata= bWFyYQ==' \
    > corpus/write/all
