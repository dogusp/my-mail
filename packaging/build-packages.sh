#!/bin/bash
# Builds the Linux packages for direct download: .deb, .AppImage and .rpm (docs/DEVELOPMENT.md, "Packages").
#
#   packaging/build-packages.sh [--ref <commit>] [--jobs <n>] [--work <folder>] [--test-build] [deb] [appimage] [rpm]
#
# Without a kind all three are built. What is built is the commit (HEAD without --ref), never the working
# tree; the scripts are those beside this one. Every step runs in a container of a pinned image, with podman
# or docker (CONTAINER_ENGINE chooses), and only the one that fetches (fetch.sh) has the network. The packages land in <folder>/packages with their SHA256SUMS; the
# folder is target/packages unless --work says otherwise, and may be deleted at any time. It has to be new, empty
# or made by this script before: any other is refused (work-folder.sh).
#
# --test-build also builds the app's own end-to-end tests, for packaging/test-packages.sh. The packages are the
# same with and without it: a test build never gets into one (packaging/check-release-binary.sh).
#
# Nothing is published and nothing is tagged here.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
# shellcheck source=packaging/work-folder.sh
source "$here/work-folder.sh"
ref=HEAD jobs=$(nproc) work=$root/target/packages tests=0 kinds=()
while (($#)); do
  case $1 in
    --ref) ref=$2; shift ;;
    --jobs) jobs=$2; shift ;;
    --work) work=$2; shift ;;
    --test-build) tests=1 ;;
    deb | appimage | rpm) kinds+=("$1") ;;
    *) sed -n '2,/^set /{/^#/s/^# \{0,1\}//p}' "$0" >&2; exit 2 ;;
  esac
  shift
done
((${#kinds[@]})) || kinds=(deb appimage rpm)
wants() { [[ " ${kinds[*]} " == *" $1 "* ]]; }

engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker)} || {
  echo "error: podman or docker is needed" >&2
  exit 2
}

commit=$(git -C "$root" rev-parse --verify "$ref^{commit}")
# Everything that carries a time carries the commit's.
SOURCE_DATE_EPOCH=$(git -C "$root" log -1 --format=%ct "$commit")
VERSION=$(git -C "$root" show "$commit:Cargo.toml" | sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p')
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
# A build between releases sorts before the release it leads to, for dpkg and for rpm.
if [[ -z $(git -C "$root" tag --points-at "$commit" --list "v$VERSION") ]]; then
  VERSION+="~git$(date --utc --date="@$SOURCE_DATE_EPOCH" +%Y%m%d%H%M).${commit:0:7}"
fi

work=$(make_work_folder "$work")
rm -rf "$work/src" "$work/packages"
mkdir -p "$work"/{src,build,build-rpm,bundle,packages}
git -C "$root" archive --format=tar "$commit" > "$work/my-mail.tar"
tar -xf "$work/my-mail.tar" -C "$work/src"

# The source is a copy, for cxx-qt writes a file for editors into it. `label=disable` and the user: the
# folders are the caller's, and what is written there stays the caller's.
run() {
  local options=(--rm --security-opt label=disable --cpus "$jobs")
  [[ $(basename "$engine") == podman ]] || options+=(--user "$(id -u):$(id -g)" -e HOME=/tmp)
  "$engine" run "${options[@]}" \
    -e VERSION="$VERSION" -e SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" -e CARGO_BUILD_JOBS="$jobs" \
    -v "$here:/packaging:ro" -v "$work/src:/src" "$@"
}
offline() { run --network none "$@"; }
image() { "$engine" build --tag "$1" --file "$2" "$here/$3" >&2; }

echo "my-mail $VERSION from $commit: ${kinds[*]}"
if wants deb || wants appimage; then
  image my-mail-packages-bundle "$here/bundle/Containerfile" bundle
  image my-mail-packages-wrap "$here/Containerfile.wrap" bundle
  rm -rf "$work/bundle"
  mkdir "$work/bundle"
  run -v "$work/build:/build" my-mail-packages-bundle /packaging/fetch.sh
  offline -v "$work/build:/build" -v "$work/bundle:/out" -e WITH_TESTS="$tests" \
    my-mail-packages-bundle /packaging/bundle/build.sh
  for kind in deb appimage; do
    if wants "$kind"; then
      offline -v "$work/bundle:/out:ro" -v "$work/packages:/packages" \
        my-mail-packages-wrap "/packaging/$kind/build.sh"
    fi
  done
fi
if wants rpm; then
  image my-mail-packages-rpm "$here/rpm/Containerfile" rpm
  run -v "$work/build-rpm:/build" my-mail-packages-rpm /packaging/fetch.sh
  offline -v "$work/build-rpm:/build" -v "$work/my-mail.tar:/my-mail.tar:ro" -v "$work/packages:/packages" \
    -e WITH_TESTS="$tests" my-mail-packages-rpm /packaging/rpm/build.sh
fi

cd "$work/packages"
rm -f SHA256SUMS
sha256sum -- * > SHA256SUMS
ls -l
