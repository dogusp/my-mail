#!/bin/bash
# Fails when the packages carry an older Qt or Qt WebEngine than there is. Qt WebEngine is Chromium: its repairs are for mail that
# strangers send, and nobody else tells us of them.
#
#   packaging/bundle/check.sh
#
# It reads the folders of Qt's own download server, which needs no account and sends nothing of ours.
# Exit status: 0 in order; 1 there is something to do; 2 the lists could not be read, so nothing is known.
#
# For its test (test-check.sh) LISTS names a folder with `desktop` and `extensions` to read in place of the server's.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
ports=$here/../../.github/ports/qt.txt
server=https://download.qt.io/online/qtsdkrepository/linux_x64

# The Qt and the Qt WebEngine each line with the engine names, such as `6121 61401`.
carried() { sed -nE 's#^[^\#].*extensions/qtwebengine/([0-9]+)/([0-9]+)/.*#\1 \2#p' "$1" | sort -u; }
ours=$(carried "$here/qt.txt")
[[ $ours =~ ^[0-9]+\ [0-9]+$ ]] || { echo "error: qt.txt names no Qt WebEngine, or two" >&2; exit 2; }
status=0
if [[ $(carried "$ports") != "$ours" ]]; then
  echo "error: Windows and macOS carry another Qt or Qt WebEngine than Linux: packaging/bundle/qt.txt, .github/ports/qt.txt" >&2
  status=1
fi

read -r qt engine <<< "$ours"
list() {
  if [[ -n ${LISTS:-} ]]; then cat "$LISTS/$1"; else curl --proto '=https' -fsS --max-time 60 "$server/$2/"; fi
}
# The series is the number without its last figure: 612 of 6121.
series=${qt%?}
versions=$(list desktop desktop | sed -nE "s#.*href=\"qt6_($series[0-9])/\".*#\1#p") || versions=
engines=$(list extensions "extensions/qtwebengine/$qt" | sed -nE 's#.*href="([0-9]+)/".*#\1#p') || engines=
# Our own versions are on every true list. Without them this is some other answer, and says nothing.
if ! grep -qx "$qt" <<< "$versions" || ! grep -qx "$engine" <<< "$engines"; then
  echo "error: Qt's lists of versions could not be read" >&2
  exit 2
fi
# <what> <ours> <all of them>
newest() {
  local last
  last=$(sort -n <<< "$3" | tail -1)
  [[ $last == "$2" ]] && return
  echo "error: $1 $last is out, and the packages carry $2 (written without dots). Change packaging/bundle/qt.txt and sources.txt," \
    ".github/ports/qt.txt and what they say of versions, and prepare a release: it repairs what strangers can reach by mail." >&2
  status=1
}
newest "Qt" "$qt" "$versions"
newest "Qt WebEngine" "$engine" "$engines"
[[ $status != 0 ]] || echo "Qt $qt and Qt WebEngine $engine are the newest of their series"
exit "$status"
