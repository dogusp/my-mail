#!/bin/bash
# Collects the source of what the .deb, the AppImage and the packages for Windows and macOS carry into one archive, which a release
# publishes beside them (Qt is the same version in all of them): whoever ships Qt has to offer its source too (LGPL-3.0, section 4; GPL-3.0, section 6d).
#
#   packaging/collect-sources.sh <folder>
#
# Run it after build-packages.sh with the same --work folder. It writes
# <folder>/packages/my-mail-<version>-sources.tar (about 1 GB) and adds it to SHA256SUMS.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/work-folder.sh
source "$here/work-folder.sh"
work=$(own_work_folder "${1:?usage: $0 <the --work folder of build-packages.sh>}")
engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker)}
appimage=$(basename "$work"/packages/my-mail-*-x86_64.AppImage)
version=${appimage#my-mail-} version=${version%-x86_64.AppImage}
folder=my-mail-$version-sources
sources=$work/sources/$folder

mkdir -p "$sources/rocky-linux"
grep -v '^#' "$here/sources.txt" | while read -r sum address name; do
  file=$sources/${name:-$(basename "$address")}
  [[ -f $file ]] || curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL -o "$file" "$address"
  echo "$sum  $file" | sha256sum --check --quiet
done

# The source packages are signed by Rocky Linux; dnf checks nothing when it only downloads.
cp "$work/bundle/carried/packages.txt" "$sources/rocky-linux/"
"$engine" run --rm --security-opt label=disable -v "$sources/rocky-linux:/sources" -v "$here/bundle:/scripts:ro" \
  my-mail-packages-bundle bash -euo pipefail -c '
  cd /sources
  sed "s/\.src\.rpm$//" packages.txt | xargs dnf -q download --source --enablerepo="*-source"
  xargs /scripts/check-signatures.sh /etc/pki/rpm-gpg/RPM-GPG-KEY-Rocky-9 < packages.txt'

# Nothing in it is compressed again: it is all compressed already.
epoch=$(stat -c %Y "$work/packages/$appimage")
tar --sort=name --mtime="@$epoch" --owner=0 --group=0 --numeric-owner \
  -cf "$work/packages/$folder.tar" -C "$work/sources" "$folder"
cd "$work/packages"
rm -f SHA256SUMS
sha256sum -- * > SHA256SUMS
