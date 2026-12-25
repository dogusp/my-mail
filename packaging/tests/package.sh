#!/bin/bash
# Installs, starts, upgrades and removes a package on a clean system. Runs as root in a container of the
# distribution (packaging/test-packages.sh starts it).
#
#   package.sh <package> [<a newer one>]
#
# It installs, deletes and purges as root, so it runs only in a container, or on a machine that can be thrown away
# with MY_MAIL_THROWAWAY_MACHINE=yes.
#
#   /packaging  the folder above this one    /src  the source tree
#   /built      the end-to-end tests, when they were built (--test-build)
set -euo pipefail

package=$1 newer=${2:-}
if [[ ! -e /run/.containerenv && ! -e /.dockerenv && ${MY_MAIL_THROWAWAY_MACHINE:-} != yes ]]; then
  echo "error: this is not a container; see the top of $0" >&2
  exit 2
fi
# shellcheck disable=SC1091 # the system's
source /etc/os-release
say() { printf '\n== %s: %s\n' "$PRETTY_NAME" "$*"; }
tests=/packaging/tests
check=/packaging/check-release-binary.sh
export DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8

case $package in
  *.deb)
    program=/opt/my-mail/bin/my-mail
    apt-get update -qq
    add() { apt-get install -y -qq "$@" > /tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; }
    take_away() { apt-get purge -y -qq my-mail > /dev/null; } ;;
  *.rpm)
    program=/usr/bin/my-mail
    add() { dnf -y -q install "$@" > /tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; }
    take_away() { dnf -y -q remove my-mail > /dev/null; }
    # For this script.
    add util-linux findutils ;;
  *.AppImage)
    # Nothing to install. What every desktop has is put there (`system` in packaging/appimage/carried.txt), and
    # nothing of what it carries: what is forgotten there shows here.
    program=$package
    if command -v apt-get > /dev/null; then
      apt-get update -qq
      add() { apt-get install -y -qq "$@" > /tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; }
      desktop=(libgl1 libegl1 libgbm1 libfontconfig1 libx11-6 libx11-xcb1 libxcb1
        libxcb-dri3-0 libxcb-glx0 libxcb-randr0 libxcb-shm0 libxcb-sync1 libxcb-xfixes0 libwayland-client0
        libdbus-1-3 libudev1 libgssapi-krb5-2 fonts-dejavu-core ca-certificates tzdata)
      apt-cache show libasound2t64 > /dev/null 2>&1 && desktop+=(libasound2t64 libglib2.0-0t64) || desktop+=(libasound2 libglib2.0-0)
    elif command -v zypper > /dev/null; then
      # It rolls: an image of last month and packages of today do not go together.
      zypper --non-interactive --quiet refresh
      zypper --non-interactive --quiet dup > /dev/null
      add() { zypper --non-interactive install "$@" > /tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; }
      desktop=(Mesa-libGL1 Mesa-libEGL1 libgbm1 libfontconfig1 libX11-6 libX11-xcb1 libxcb1 libasound2 libglib-2_0-0 libgthread-2_0-0 libxcb-dri3-0
        libxcb-glx0 libxcb-randr0 libxcb-shm0 libxcb-sync1 libxcb-xfixes0 libwayland-client0 libdbus-1-3 libudev1
        krb5 libbrotlidec1 dejavu-fonts ca-certificates-mozilla timezone)
    else
      add() { dnf -y -q install "$@" > /tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; }
      desktop=(mesa-libGL mesa-libEGL mesa-libgbm fontconfig libX11 libX11-xcb libxcb alsa-lib glib2 libwayland-client dbus-libs
        systemd-libs krb5-libs dejavu-sans-fonts util-linux ca-certificates tzdata)
    fi
    add "${desktop[@]}"
    # A container has no FUSE.
    export APPIMAGE_EXTRACT_AND_RUN=1 ;;
esac
if command -v zypper > /dev/null; then add findutils util-linux gawk gzip; fi
id tester > /dev/null 2>&1 || useradd --create-home tester
as_user() { setpriv --reuid=tester --regid="$(id -g tester)" --init-groups env HOME=/home/tester "$@"; }

# The folders of a listing like that of ls: everybody may enter them, and only root may write.
folders_open() {
  local folders
  folders=$(grep '^d')
  if grep -v '^drwxr-xr-x' <<< "$folders"; then echo "error: a folder of the package is not 0755"; exit 1; fi
}

# The licence texts of what the folder carries.
licences_there() {
  local file
  for file in my-mail Ubuntu-Sans ICU OpenSSL SOURCES qt/texts/LGPL-3.0-only qt/texts/MIT "${@:2}"; do
    test -s "$1/$file.txt" || { echo "error: no $file.txt in $1"; exit 1; }
  done
}

# `look <folder>...`: that of the programs, and that of everything else if there is one.
look() {
  "$check" "$1"/my-mail{,-pst,-seal}
  as_user "$program" --version
  say "every library is there"
  local files=() missing
  files=("$1"/my-mail{,-pst,-seal})
  (($# == 1)) || mapfile -t -O 3 files < <(find "${@:2}" -type f \( -name '*.so*' -o -name QtWebEngineProcess \))
  missing=$(ldd "${files[@]}" | grep 'not found' || true)
  [[ -z $missing ]] || { echo "$missing"; exit 1; }
  say "starts and closes"
  as_user sh "$tests/start.sh" "$program"
}

if [[ $package == *.AppImage ]]; then
  (cd /tmp && "$package" --appimage-extract > /dev/null)
  # shellcheck disable=SC2012 # a listing is what is looked at
  ls -lR /tmp/squashfs-root | folders_open
  [[ $(stat -c %a /tmp/squashfs-root) == 755 ]]
  licences_there /tmp/squashfs-root/usr/licences runtime/{type2-runtime,libfuse,squashfuse,zstd,zlib,mimalloc,musl}
  program=/tmp/squashfs-root/AppRun
  look /tmp/squashfs-root/usr/bin /tmp/squashfs-root
  say "the file itself starts and closes"
  as_user sh "$tests/start.sh" "$package"
else
  if [[ $package == *.deb ]]; then
    dpkg-deb --contents "$package" | folders_open
  else
    rpm -qplv "$package" | folders_open
  fi
  add "$package"
  say "installed"
  [[ $package != *.deb ]] || licences_there /opt/my-mail/licences
  if [[ $program == /opt/* ]]; then look /opt/my-mail/bin /opt/my-mail; else look /usr/bin; fi
  # The user's own: made by hand, for start.sh removes its folder.
  kept=/home/tester/.local/share/my-mail/mail.db
  as_user mkdir -p "$(dirname "$kept")"
  as_user sh -c "echo mail > '$kept'"

  say "the desktop knows it"
  entry=/usr/share/applications/io.github.dogusp.my-mail.desktop
  grep -q '^MimeType=x-scheme-handler/mailto;message/rfc822;$' "$entry"
  test -s /usr/share/metainfo/io.github.dogusp.my-mail.metainfo.xml
  test -s /usr/share/icons/hicolor/scalable/apps/io.github.dogusp.my-mail.svg
  test -x "$(command -v my-mail)"

  if [[ -n $newer ]]; then
    before=$(my-mail --version; stat -c %i "$(readlink -f "$(command -v my-mail)")")
    add "$newer"
    after=$(my-mail --version; stat -c %i "$(readlink -f "$(command -v my-mail)")")
    [[ $before != "$after" ]] || { echo "error: nothing was replaced"; exit 1; }
    say "upgraded"
    as_user sh "$tests/start.sh" my-mail
  fi
fi

if [[ -d /built ]]; then
  say "the two programs without rights are found beside my-mail, are locked in and work"
  place=$program
  [[ $package != *.AppImage ]] || place=/tmp/squashfs-root/usr/bin/my-mail
  for one in pst seal; do
    beside=$(dirname "$place")/${one}_installed
    cp "/built/release/examples/${one}_installed" "$beside"
    as_user "$beside"
    rm "$beside"
  done

  say "reads a formatted message from the stand-in for Microsoft"
  # The test build takes the program's place: the package's libraries, plugins and engine, and the end-to-end
  # test's own program on them.
  if command -v apt-get > /dev/null; then
    add xvfb dbus gnome-keyring util-linux xauth
  elif command -v zypper > /dev/null; then
    add xorg-x11-server-Xvfb dbus-1-daemon gnome-keyring util-linux || add xvfb-run dbus-1 gnome-keyring util-linux
  else
    add xorg-x11-server-Xvfb dbus-daemon gnome-keyring util-linux
  fi
  mkdir -p /run/dbus
  dbus-daemon --system --fork --nopidfile
  cp "$place" /tmp/shipped
  rm "$place"
  cp /built/release/my-mail "$place"
  # The test starts it by the path it was built at; the program and its engine find their parts from where
  # the file really is.
  mkdir -p /build/tests/release /build/tests/tmp
  ln -s "$place" /build/tests/release/my-mail
  chown tester /build/tests/tmp
  test_program=$(find /built/release -name 'reading-*' -type f -perm -100 -printf '%T@ %p\n' | sort -n | tail -n 1 | cut -d' ' -f2)
  # It is linked to Qt as my-mail is, so it stands beside it.
  beside=$(dirname "$place")/reading-test
  cp "$test_program" "$beside"
  (cd /src/app && as_user env CI=1 "$beside" --test-threads=1 text_pictures_links_and_a_conversation)
  rm "$place" "$beside"
  cp /tmp/shipped "$place"
fi

if [[ $package != *.AppImage ]]; then
  take_away
  say "removed"
  left=$(find /opt/my-mail /usr/bin /usr/share /etc/apparmor.d -name '*my-mail*' 2> /dev/null || true)
  [[ -z $left ]] || { echo "error: left behind: $left"; exit 1; }
  [[ $(cat "$kept") == mail ]]
  echo "the user's mail is still there"
fi
