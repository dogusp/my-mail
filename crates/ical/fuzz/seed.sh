#!/usr/bin/env bash
# Fills the corpora from the made-up files of the tests.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpus/calendar corpus/contact corpus/invitation
cp ../tests/corpus/*/*.ics corpus/calendar/
cp ../tests/corpus/cards/*.vcf corpus/contact/
# Two files, one after the other: what the calendar has, and what comes.
for file in ../tests/corpus/rfc/rfc5546-*.ics; do
    { cat "$file"; printf '\n\001\n'; cat "$file"; } > "corpus/invitation/$(basename "$file")"
done
number=0
while IFS='|' read -r start rule _; do
    printf 'BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nDTSTART:%s\nRRULE:%s\nEND:VEVENT\nEND:VCALENDAR\n' "$start" "$rule" \
        > "corpus/calendar/rule-$((number += 1)).ics"
done < <(head -n 100 ../tests/oracle/rules.txt)
