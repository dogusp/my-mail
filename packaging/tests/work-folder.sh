#!/bin/bash
# Tries packaging/work-folder.sh: which folders the packaging scripts take for their own, and that they touch no other.
set -euo pipefail

packaging=$(cd "$(dirname "$0")/.." && pwd)
top=$(mktemp -d)
trap 'rm -rf "$top"' EXIT
# An engine that does nothing: no script gets as far as a container here.
export CONTAINER_ENGINE=false

# A folder like someone's home.
mkdir -p "$top/home/src" "$top/home/packages"
echo mine | tee "$top/home/src/file" "$top/home/packages/file" > /dev/null
refused() {
  local said
  if said=$("$@" 2>&1); then echo "error: accepted: $*"; exit 1; fi
  grep -q 'is not a work folder\|no work folder' <<< "$said" || { echo "error: $* failed for another reason: $said"; exit 1; }
  [[ $(cat "$top/home/src/file" "$top/home/packages/file") == $'mine\nmine' ]] || { echo "error: $* deleted files"; exit 1; }
  [[ ! -e $top/home/.my-mail-packages ]]
}
ln -s "$top/home" "$top/link"
ln -s "$top/nowhere" "$top/broken"
for folder in "$top/home" "$top/link" "$top/broken" "$top/home/src/file" /; do
  refused "$packaging/build-packages.sh" --work "$folder"
done
refused "$packaging/build-packages.sh" --work ''
for script in collect-sources.sh test-packages.sh; do refused "$packaging/$script" "$top/home"; done
refused "$packaging/test-packages.sh" --newer "$top/home" "$top/home"

# shellcheck source=packaging/work-folder.sh
source "$packaging/work-folder.sh"
mkdir "$top/empty"
for folder in "$top/new/one" "$top/empty"; do
  [[ $(make_work_folder "$folder") == "$folder" ]]
  touch "$folder/src"
  # Again, now that it is not empty, and for the other scripts.
  [[ $(make_work_folder "$folder") == "$folder" ]]
  [[ $(own_work_folder "$folder") == "$folder" ]]
done
echo "work folder: all as it should be"
