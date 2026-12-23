#!/bin/bash
# Tests check.sh with made-up lists. Run by hand and in CI; no network.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
cp "$here/check.sh" "$folder/"
cat > "$folder/source.txt" <<'EOF'
# The series is repaired until (check.sh reads this): 2030-04-08
0000 https://example.org/openssl-3.5.10.tar.gz
EOF

failed=0
# <expected status> <a part of what it says> <day> <versions...>
try() {
  local expected=$1 part=$2 day=$3 status=0 said
  shift 3
  printf 'abc\trefs/tags/openssl-%s\n' "$@" > "$folder/tags"
  said=$(TAGS=$folder/tags TODAY=$day "$folder/check.sh" 2>&1) || status=$?
  if [[ $status != "$expected" || $said != *"$part"* ]]; then
    echo "FAILED: $* on $day gave $status: $said" >&2
    failed=1
  fi
}
try 0 "is the newest" 2026-12-23 3.5.10
# Not in the order of letters, and not what is not finished or another series.
try 0 "is the newest" 2026-12-23 3.5.9 3.5.10 3.5.2 3.5.11-beta1 3.6.1 4.1.1 3.50.1
try 1 "OpenSSL 3.5.11 is out" 2026-12-23 3.5.9 3.5.11 3.5.10
try 1 "OpenSSL 3.5.100 is out" 2026-12-23 3.5.99 3.5.100 3.5.10
try 0 "is the newest" 2029-10-08 3.5.10
try 1 "only until 2030-04-08" 2029-10-09 3.5.10
try 1 "only until 2030-04-08" 2031-01-01 3.5.10 3.5.11
try 2 "could not be read" 2026-12-23 ""
try 2 "could not be read" 2026-12-23 3.5.9
try 2 "could not be read" 2026-12-23 3.5.11
echo "0000 https://example.org/something.tar.gz" > "$folder/source.txt"
try 2 "names no version" 2026-12-23 3.5.10
[[ $failed == 0 ]] && echo "check.sh does what it says"
exit "$failed"
