#!/bin/bash
# Tests check.sh with made-up lists. Run by hand and in CI; no network.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
mkdir -p "$folder/packaging/bundle" "$folder/.github/ports"
cp "$here/check.sh" "$folder/packaging/bundle/"

failed=0
names() { for one in $1; do echo "0000 $2extensions/qtwebengine/${one/-//}/x/engine.7z"; done; }
# <expected status> <a part of what it says> <Linux carries> <the others carry> <versions of Qt> <versions of the engine>
try() {
  local expected=$1 part=$2 status=0 said
  { echo "# extensions/qtwebengine/1/1/"; names "$3" ""; } > "$folder/packaging/bundle/qt.txt"
  { names "$4" mac_x64/; names "$4" windows_x86/; } > "$folder/.github/ports/qt.txt"
  printf '<a href="qt6_%s/">x</a>\n' $5 > "$folder/desktop"
  printf '<a href="%s/">x</a>\n' $6 > "$folder/extensions"
  said=$(LISTS=$folder "$folder/packaging/bundle/check.sh" 2>&1) || status=$?
  if [[ $status != "$expected" || $said != *"$part"* ]]; then
    echo "FAILED: $* gave $status: $said" >&2
    failed=1
  fi
}
try 0 "are the newest" 6121-61401 6121-61401 "612 6120 6121 6130" "61400 61401"
try 1 "Qt WebEngine 61402 is out" 6121-61401 6121-61401 "6121" "61402 61401"
try 1 "Qt 6122 is out" 6121-61401 6121-61401 "6121 6122" "61401"
try 1 "another Qt" 6121-61401 6121-61400 "6121" "61401"
try 2 "could not be read" 6121-61401 6121-61401 "" "61401"
try 2 "could not be read" 6121-61401 6121-61401 "6121" "61400"
try 2 "or two" "6121-61401 6121-61400" 6121-61401 "6121" "61401"
try 2 "or two" "" 6121-61401 "6121" "61401"
[[ $failed == 0 ]] && echo "check.sh does what it says"
exit "$failed"
