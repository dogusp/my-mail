#!/bin/bash
# Puts what a release offers into one folder: every package under its name, the source of the libraries they carry, and
# one list of SHA-256 checksums for all. It publishes nothing.
#
#   packaging/assemble-release.sh [--trial] <folder with the parts> <new folder>
#
# Each folder in the first one is what one job built, with the SHA256SUMS it wrote then: a file that is not in that list, or is
# no longer the same, stops it. The Flatpak alone has no list (`my-mail.flatpak`, from CI). What was built for the tests stands in a folder of
# its own (tests/) and is left behind. A package that is missing, there twice or not known here stops it too.
#
# With --trial the packages may be of a commit between two releases, whose names have more than the version.
set -euo pipefail

usage="usage: $0 [--trial] <folder with the parts> <new folder>"
trial=0
if [[ ${1:-} == --trial ]]; then trial=1; shift; fi
parts=$(cd "${1:?$usage}" && pwd)
out=${2:?$usage}
[[ ! -e $out ]] || { echo "error: $out exists already" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
mkdir -p "$out"
out=$(cd "$out" && pwd)

for part in "$parts"/*/; do
  [[ ! -e $part/my-mail.flatpak ]] || continue
  [[ -s $part/SHA256SUMS ]] || { echo "error: $part has no checksums" >&2; exit 1; }
  # Windows ends its lines in another way.
  (cd "$part" && tr -d '\r' < SHA256SUMS | sha256sum --check --quiet --strict)
  for file in "$part"/*; do
    [[ ! -f $file || ${file##*/} == SHA256SUMS ]] || tr -d '\r' < "$part/SHA256SUMS" | grep -qE "^[0-9a-f]{64} [ *]${file##*/}\$" || {
      echo "error: nobody has a checksum for $file" >&2
      exit 1
    }
  done
done

more=''
if ((trial)); then more='*'; fi
wanted=(
  "my-mail.flatpak"
  "my-mail_$version$more-1_amd64.deb"
  "my-mail-$version$more-x86_64.AppImage"
  "my-mail-$version$more-x86_64.AppImage.zsync"
  "my-mail-$version$more-1.fc*.x86_64.rpm"
  "my-mail-$version$more-x86_64-setup.exe"
  "my-mail-$version$more-universal.dmg"
  "my-mail-$version$more-sources.tar"
)
for name in "${wanted[@]}"; do
  mapfile -t found < <(find "$parts" -mindepth 2 -maxdepth 2 -type f -name "$name" -size +0)
  ((${#found[@]} == 1)) || { echo "error: there are ${#found[@]} of $name, and there has to be one" >&2; exit 1; }
  mv "${found[0]}" "$out/"
done
left=$(find "$parts" -mindepth 2 -maxdepth 2 -type f ! -name SHA256SUMS)
[[ -z $left ]] || { printf 'error: nobody knows what this is:\n%s\n' "$left" >&2; exit 1; }

cd "$out"
mv my-mail.flatpak "my-mail-$version-x86_64.flatpak"
sha256sum -- my-mail* > SHA256SUMS
cat SHA256SUMS
