#!/bin/bash
# Downloads the source of OpenSSL that source.txt names. The only step that uses the network.
#
#   packaging/openssl/fetch.sh <folder>
#
# Prints the archive's path. One that is there already is checked and not downloaded again.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
folder=${1:?usage: $0 <folder>}
read -r sum address < <(grep -v '^#' "$here/source.txt")
mkdir -p "$folder"
archive=$(cd "$folder" && pwd)/$(basename "$address")
if [[ ! -f $archive ]]; then
  # Under another name until it is known to be right.
  new=$(mktemp "$archive.XXXXXX")
  trap 'rm -f "$new"' EXIT
  curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL -o "$new" "$address"
  echo "$sum  $new" | sha256sum --check --quiet
  mv "$new" "$archive"
fi
echo "$sum  $archive" | sha256sum --check --quiet
echo "$archive"
