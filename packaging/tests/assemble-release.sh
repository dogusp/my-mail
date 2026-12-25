#!/bin/bash
# Whether packaging/assemble-release.sh takes every package of a release and nothing else. With small files in the
# packages' place; no network.
set -euo pipefail
export LC_ALL=C.UTF-8

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
mkdir -p "$work/packaging"
cp "$root/packaging/assemble-release.sh" "$work/packaging/"
printf '[workspace.package]\nversion = "1.2.3"\n' > "$work/Cargo.toml"

# The parts as the jobs leave them: `parts <what follows the version>`.
parts() {
  local folder file
  rm -rf "${work:?}/parts" "${work:?}/out"
  mkdir -p "$work"/parts/{flatpak,own-qt,fedora,Windows/tests,macOS/tests}
  echo flatpak > "$work/parts/flatpak/my-mail.flatpak"
  for file in own-qt/my-mail_1.2.3"$1"-1_amd64.deb own-qt/my-mail-1.2.3"$1"-x86_64.AppImage own-qt/my-mail-1.2.3"$1"-x86_64.AppImage.zsync \
    own-qt/my-mail-1.2.3"$1"-sources.tar fedora/my-mail-1.2.3"$1"-1.fc45.x86_64.rpm Windows/my-mail-1.2.3"$1"-x86_64-setup.exe \
    macOS/my-mail-1.2.3"$1"-universal.dmg; do
    echo "$file" > "$work/parts/$file"
  done
  for folder in own-qt fedora Windows macOS; do
    (cd "$work/parts/$folder" && sha256sum -- my-mail* > SHA256SUMS)
  done
  sed -i 's/$/\r/' "$work/parts/Windows/SHA256SUMS"
  echo test > "$work/parts/Windows/tests/my-mail.exe"
}
assemble() { "$work/packaging/assemble-release.sh" "$@" "$work/parts" "$work/out" 2>&1; }
# It has to stop, and to say this: `stops <words> [--trial]`.
stops() {
  local words=$1 said
  shift
  if said=$(assemble "$@"); then echo "error: it does not stop: $words" >&2; exit 1; fi
  [[ $said == *"$words"* ]] || { echo "error: in place of \"$words\" it says: $said" >&2; exit 1; }
}

parts ''
assemble > /dev/null
[[ $(ls "$work/out") == "SHA256SUMS
my-mail-1.2.3-1.fc45.x86_64.rpm
my-mail-1.2.3-sources.tar
my-mail-1.2.3-universal.dmg
my-mail-1.2.3-x86_64-setup.exe
my-mail-1.2.3-x86_64.AppImage
my-mail-1.2.3-x86_64.AppImage.zsync
my-mail-1.2.3-x86_64.flatpak
my-mail_1.2.3-1_amd64.deb" ]] || { ls "$work/out"; exit 1; }
(cd "$work/out" && sha256sum --check --quiet --strict SHA256SUMS && [[ $(wc -l < SHA256SUMS) == 8 ]])
stops "exists already"

# Of a commit between two releases: only as a trial.
parts '~git202612250000.abcdef1'
stops "there are 0 of my-mail_1.2.3-1_amd64.deb"
parts '-git.abcdef1'
assemble --trial > /dev/null

for name in own-qt/my-mail_1.2.3-1_amd64.deb Windows/my-mail-1.2.3-x86_64-setup.exe macOS/my-mail-1.2.3-universal.dmg; do
  parts ''
  echo changed > "$work/parts/$name"
  stops "did NOT match"
  # Gone, in the list too.
  parts ''
  rm "$work/parts/$name"
  sed -i "/${name##*/}/d" "$work/parts/${name%/*}/SHA256SUMS"
  echo more > "$work/parts/${name%/*}/my-mail-other"
  (cd "$work/parts/${name%/*}" && sha256sum my-mail-other >> SHA256SUMS)
  stops "there are 0 of ${name##*/}"
done
parts ''
rm "$work/parts/flatpak/my-mail.flatpak"
stops "has no checksums"
rmdir "$work/parts/flatpak"
stops "exists already"
rm -r "${work:?}/out"
stops "there are 0 of my-mail.flatpak"
parts ''
rm "$work/parts/macOS/SHA256SUMS"
stops "has no checksums"
parts ''
echo own > "$work/parts/fedora/my-mail-debug.rpm"
stops "nobody has a checksum"
(cd "$work/parts/fedora" && sha256sum my-mail-debug.rpm >> SHA256SUMS)
rm -r "${work:?}/out"
stops "nobody knows what this is"
parts ''
cp "$work/parts/fedora/"* "$work/parts/own-qt/"
(cd "$work/parts/own-qt" && sha256sum -- my-mail* > SHA256SUMS)
stops "there are 2 of"
echo "assemble-release.sh passed"
