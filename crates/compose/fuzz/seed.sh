#!/usr/bin/env bash
# Fills the corpora from the fixtures: what the editor writes, and the sanitiser's mails.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpus/editor corpus/quote corpus/address_list corpus/mail_link
cp ../tests/corpus/editor/*.html corpus/editor/
cp ../../sanitize/tests/corpus/mail/*.html corpus/quote/
# Drafts of other programs, with their style sheets.
cp ../../sanitize/tests/corpus/mail/*.html corpus/editor/
printf '%s' '"Weber, Mara" <mara@example.com>; Team: a@example.com, b@example.com; (x) mailto:c%2B@example.com?subject=y' \
    > corpus/address_list/list
printf '%s' 'mailto:a@example.com,%22b%2Cc%22@example.com?cc=Mara%20%3Cm@example.com%3E&subject=caf%C3%A9&body=1%0D%0A2&attach=/x' \
    > corpus/mail_link/link
