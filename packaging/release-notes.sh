#!/usr/bin/env bash
# Prints the CHANGELOG.md section of one version: the notes of its GitHub release.
#
#   packaging/release-notes.sh 0.1.0
#   packaging/release-notes.sh Unreleased     what is not released yet, for a trial
#
# Fails when the version has no section, or when the section is empty, so a release can never go
# out without notes. The release workflow (.github/workflows/release.yml) runs it.

set -euo pipefail

if [[ $# -ne 1 || ! $1 =~ ^([0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?|Unreleased)$ ]]; then
    echo "usage: $0 X.Y.Z|Unreleased" >&2
    exit 64
fi
version="$1"
changelog="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/CHANGELOG.md"

# The section starts after its heading, `## [X.Y.Z] - YYYY-MM-DD`, and ends before the next `## `
# heading or the link definitions at the bottom.
notes="$(awk -v heading="## [${version}]" '
    index($0, heading) == 1 { inside = 1; next }
    inside && (/^## / || /^\[[^]]+\]: /) { exit }
    inside { print }
' "$changelog")"

# Drop leading and trailing blank lines.
notes="$(printf '%s\n' "$notes" | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}')"

if [[ -z "$notes" ]]; then
    echo "CHANGELOG.md has no notes for version $version." >&2
    exit 1
fi
printf '%s\n' "$notes"
