#!/bin/bash
# Installs a Flatpak bundle of my-mail into an installation of its own and tries it there: its programs are the right ones,
# and the two for encrypted mail and for Outlook's files are found beside my-mail, are locked in inside Flatpak's own
# sandbox, and work.
#
#   packaging/tests/flatpak.sh <my-mail.flatpak> <the --work folder of build-packages.sh --test-build>
#
# The installation is <work folder>/flatpak: neither the user's nor the system's is touched. What the bundle runs on is
# fetched into it the first time (about 1 GB). Needs flatpak and a session bus; no window is opened.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source=packaging/work-folder.sh
source "$here/work-folder.sh"
usage="usage: $0 <my-mail.flatpak> <folder>"
bundle=$(realpath "${1:?$usage}")
work=$(own_work_folder "${2:?$usage}")
app=io.github.dogusp.my-mail
examples=$work/build/tests/release/examples
[[ -x $examples/seal_installed && -x $examples/pst_installed ]] || {
  echo "error: no test programs in $examples: build-packages.sh --test-build deb makes them" >&2
  exit 2
}

export FLATPAK_USER_DIR=$work/flatpak
flatpak() { command flatpak --user "$@"; }
flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --if-not-exists flathub-beta https://dl.flathub.org/beta-repo/flathub-beta.flatpakrepo
! flatpak info "$app" > /dev/null 2>&1 || flatpak uninstall -y --noninteractive "$app"
flatpak install -y --noninteractive --bundle "$bundle"
trap 'flatpak uninstall -y --noninteractive "$app"' EXIT

files=$(flatpak info --show-location "$app")/files
"$here/check-release-binary.sh" "$files"/bin/my-mail{,-pst,-seal}
test -s "$files/share/licenses/$app/OPENSSL-LICENCE.txt"
[[ ! -e $files/openssl ]] || { echo "error: what OpenSSL is built with was left behind" >&2; exit 1; }

# With the rights of the package and no more, but without the desktop: nothing is to be seen.
in_app() { command flatpak run --user --nosocket=wayland --nosocket=fallback-x11 --command="$1" "$app" "${@:2}"; }
in_app my-mail --version
for one in pst seal; do
  # The deployed folder is ours to write to; inside it is read only.
  cp "$examples/${one}_installed" "$files/bin/"
  in_app "${one}_installed"
  rm "$files/bin/${one}_installed"
done
echo "the Flatpak passed"
