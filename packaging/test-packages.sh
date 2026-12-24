#!/bin/bash
# Tries the packages that build-packages.sh made on clean systems, each in a container of its own: installed,
# started without a screen, upgraded, removed, and (after --test-build) a formatted message read from the
# stand-in for Microsoft, with the package's own Qt and engine inside its sandbox; and the two programs for encrypted mail
# and for Outlook's files doing their work, locked in.
#
#   packaging/test-packages.sh [--newer <folder>] <the --work folder of build-packages.sh> [<system>...]
#
# --newer names the work folder of a later build, for the upgrade. Systems: those of the table below, all
# without one. A container shares this computer's kernel, so what AppArmor does on Ubuntu is not seen here
# (docs/DEVELOPMENT.md, "Packages", has the steps for a virtual machine).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
newer=
# shellcheck source=packaging/work-folder.sh
source "$here/work-folder.sh"
if [[ ${1:-} == --newer ]]; then newer=$(own_work_folder "$2"); shift 2; fi
work=$(own_work_folder "${1:?usage: $0 [--newer <folder>] <folder> [<system>...]}")
shift
engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker)}

# Not pinned: what matters is how the packages do on these systems today.
systems="debian12   docker.io/library/debian:12                        deb
debian13   docker.io/library/debian:13                        deb
ubuntu2404 docker.io/library/ubuntu:24.04                     deb
ubuntu2604 docker.io/library/ubuntu:26.04                     deb
fedora45   registry.fedoraproject.org/fedora:45               rpm
debian12-appimage   docker.io/library/debian:12                      AppImage
ubuntu2404-appimage docker.io/library/ubuntu:24.04                   AppImage
fedora45-appimage   registry.fedoraproject.org/fedora:45             AppImage
tumbleweed-appimage registry.opensuse.org/opensuse/tumbleweed:latest AppImage"

failed=()
while read -r name image kind; do
  if (($#)) && [[ " $* " != *" $name "* ]]; then continue; fi
  package=$(basename "$work"/packages/my-mail*."$kind")
  [[ -f $work/packages/$package ]] || continue
  # The engine makes its sandbox with user namespaces, which a container forbids by its own rules.
  options=(--rm --security-opt label=disable --security-opt seccomp=unconfined --security-opt unmask=ALL --shm-size 1g)
  options+=(-v "$here:/packaging:ro" -v "$work/src:/src:ro")
  options+=(-v "$work/packages:/packages:ro")
  arguments=("/packages/$package")
  if [[ -n $newer && $kind != AppImage ]]; then
    options+=(-v "$newer/packages:/newer:ro")
    arguments+=("/newer/$(basename "$newer"/packages/my-mail*."$kind")")
  fi
  built=$work/build
  [[ $kind != rpm ]] || built=$work/build-rpm
  [[ ! -d $built/tests ]] || options+=(-v "$built/tests:/built:ro")
  if ! "$engine" run "${options[@]}" "$image" bash /packaging/tests/package.sh "${arguments[@]}" < /dev/null; then
    failed+=("$name")
  fi
done <<< "$systems"
if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
echo "every system passed"
