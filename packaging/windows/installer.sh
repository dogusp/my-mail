#!/bin/bash
# The part of build.sh that makes the installer, in Git's bash on Windows.
#
#   packaging/windows/installer.sh get <folder>                    fetches Inno Setup (inno.txt) into <folder>/inno
#   packaging/windows/installer.sh make <folder> <bundle> <out>    makes the installer of what is in <bundle> into <out>
#   packaging/windows/installer.sh try <folder>                    both, with a small stand-in for my-mail; on a machine that is
#                                                                  thrown away (MY_MAIL_THROWAWAY_MACHINE=yes) it also
#                                                                  installs and removes it
#
# GitHub's machines have an Inno Setup, but an older one, which my-mail.iss is not written for.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/version.sh
source "$here/../version.sh"
# shellcheck source=packaging/tell-errors.sh
source "$here/../tell-errors.sh"
# Windows has a sort, a find and a timeout of its own.
export PATH=/usr/bin:$PATH
# Options that begin with one slash stay as they are.
export MSYS2_ARG_CONV_EXCL='*'
windows() { cygpath -w "$1"; }

# Runs a Setup without a window. It fails without a word, so its log is printed then. `quietly <its log> <program> ...`
quietly() {
  local log=$1 code=0
  shift
  timeout 300 "$@" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/LOG=$(windows "$log")" || code=$?
  ((code != 0)) || return 0
  echo "error: $(basename "$1") ended with $code (124: it was still running after five minutes)" >&2
  if [[ -s $log ]]; then cat "$log" >&2; else echo "It wrote no log." >&2; fi
  return "$code"
}

get() {
  local folder=$1 sum address
  read -r sum address < <(grep -v '^#' "$here/inno.txt" | tr -d '\r')
  # Not inno.exe: cygpath would take the folder "inno", which is not there yet, for that program and add its ".exe".
  # In the folder: curl is a program of Windows, which cannot read our paths where nothing translates them (called by build.sh).
  (cd "$folder" && curl --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 5 --retry-all-errors -fsSL -o get-inno.exe "$address")
  echo "$sum *$folder/get-inno.exe" | sha256sum --check --quiet
  # For this user and "portable", its own word for: the files, and nothing in the registry or the Start menu.
  quietly "$folder/inno.log" "$folder/get-inno.exe" /CURRENTUSER /PORTABLE=1 "/DIR=$(windows "$folder/inno")"
  [[ -s $folder/inno/ISCC.exe ]] || { cat "$folder/inno.log" >&2; echo "error: no compiler in $folder/inno" >&2; return 1; }
}

make() {
  local folder=$1 bundle=$2 out=$3
  # What is ours, for the installer that comes after this one (my-mail.iss).
  (cd "$bundle" && { echo io.github.dogusp.my-mail; { find . -type f -printf '%P\n'; echo my-mail.files; } | LC_ALL=C sort | tr / '\134'; }) \
    > "$folder/my-mail.files"
  mv "$folder/my-mail.files" "$bundle/"
  "$folder/inno/ISCC.exe" /Qp "/DVersion=$LABEL" "/DNumbers=$VERSION.0" "/DBundle=$(windows "$bundle")" \
    "/O$(windows "$out")" "$(windows "$here/my-mail.iss")"
  (cd "$out" && sha256sum -- *-setup.exe > SHA256SUMS && cat SHA256SUMS)
}

try() {
  local folder=$1 bundle=$1/bundle place setup
  mkdir -p "$bundle/plugins/platforms" "$folder/out"
  # Any program does: it is never started.
  cp "$(cygpath -u "${SYSTEMROOT:?}")/System32/where.exe" "$bundle/my-mail.exe"
  cp "$here/my-mail.png" "$here/qt.conf" "$bundle/"
  echo "in a folder" > "$bundle/plugins/platforms/one.txt"
  echo "== Inno Setup"
  get "$folder"
  echo "== the installer"
  make "$folder" "$bundle" "$folder/out"
  [[ ${MY_MAIL_THROWAWAY_MACHINE:-} == yes ]] || return 0

  echo "== installs and removes the stand-in"
  setup=$(echo "$folder"/out/*-setup.exe)
  place=$(cygpath -u "${LOCALAPPDATA:?}")/Programs/my-mail
  [[ ! -e $place ]] || { echo "error: my-mail is here already" >&2; return 1; }
  quietly "$folder/install.log" "$setup"
  diff -r -x 'unins000.*' "$bundle" "$place"
  quietly "$folder/again.log" "$setup"
  diff -r -x 'unins000.*' "$bundle" "$place"
  quietly "$folder/remove.log" "$place/unins000.exe"
  # It goes on in a copy of itself, and deletes the one here last.
  for _ in $(seq 60); do
    [[ -e $place ]] || return 0
    sleep 1
  done
  find "$place" >&2
  echo "error: this was left behind" >&2
  return 1
}

folder=${2:?see the top of $0}
mkdir -p "$folder"
folder=$(cd "$folder" && pwd)
case $1 in
  get) get "$folder" ;;
  make) make "$folder" "${3:?}" "${4:?}" ;;
  try) try "$folder" ;;
  *) echo "error: see the top of $0" >&2; exit 2 ;;
esac
