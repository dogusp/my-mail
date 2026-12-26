#!/bin/bash
# Wraps the prepared folder into the .deb. Runs inside the image of packaging/Containerfile.wrap.
#
#   /src  the source tree    /packaging  this folder's parent    /out  bundle/ and outside.txt (read only)
#   /packages  receives the .deb    VERSION, SOURCE_DATE_EPOCH  from packaging/build-packages.sh
set -euo pipefail

APP_ID=io.github.dogusp.my-mail
MAINTAINER="dogusp <dogusp@users.noreply.github.com>"
HERE=/packaging/deb
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
# mktemp's folder is for its owner alone, and this one is the package's `./`.
chmod 755 "$root"

# What the package depends on, from what the files are really linked to; and the certificates that servers are
# checked against, without which my-mail does not start, and the time zones.
depends=$(python3 "$HERE/depends.py" "$HERE/depends.txt" /out/outside.txt)

mkdir -p "$root"/{DEBIAN,opt,usr/bin,usr/share/doc/my-mail}
cp -a /out/bundle "$root/opt/my-mail"
ln -s /opt/my-mail/bin/my-mail "$root/usr/bin/my-mail"
install -Dm644 /packaging/apparmor/my-mail "$root/opt/my-mail/share/apparmor/my-mail"
# Which package this copy came with, for whoever asks: one word, at the same place in every package.
mkdir -p "$root/opt/my-mail/share/my-mail"
echo deb > "$root/opt/my-mail/share/my-mail/package"
install -Dm644 "/src/packaging/flatpak/$APP_ID.desktop" -t "$root/usr/share/applications"
install -Dm644 "/src/packaging/flatpak/$APP_ID.metainfo.xml" -t "$root/usr/share/metainfo"
install -Dm644 "/src/packaging/flatpak/$APP_ID.svg" -t "$root/usr/share/icons/hicolor/scalable/apps"
# Inside the program for the interface; here for the engine's page process, which finds fonts through
# fontconfig only.
install -Dm644 /src/app/resources/fonts/*.ttf -t "$root/usr/share/fonts/truetype/my-mail"
install -m644 "$HERE/copyright" "$root/usr/share/doc/my-mail/copyright"
gzip -9n < /src/CHANGELOG.md > "$root/usr/share/doc/my-mail/changelog.gz"
gzip -9n > "$root/usr/share/doc/my-mail/changelog.Debian.gz" <<CHANGES
my-mail ($VERSION-1) stable; urgency=medium

  * What is new in this version: changelog.gz.

 -- $MAINTAINER  $(date --utc --date="@$SOURCE_DATE_EPOCH" --rfc-email)
CHANGES

desktop-file-validate "$root/usr/share/applications/$APP_ID.desktop"
appstreamcli validate --no-net "$root/usr/share/metainfo/$APP_ID.metainfo.xml"
/packaging/check-release-binary.sh "$root"/opt/my-mail/bin/*

find "$root/usr" "$root/opt" -type d -exec chmod 755 {} +
size=$(du --apparent-size -sk "$root/usr" "$root/opt" | awk '{ sum += $1 } END { print sum }')
cat > "$root/DEBIAN/control" <<CONTROL
Package: my-mail
Version: $VERSION-1
Architecture: amd64
Maintainer: $MAINTAINER
Installed-Size: $size
Depends: ca-certificates, tzdata, $depends
Recommends: hunspell-en-us | hunspell-dictionary, gnome-keyring | org.freedesktop.secrets, xdg-desktop-portal
Section: mail
Priority: optional
Homepage: https://github.com/dogusp/my-mail
Description: mail, calendar and contacts
 A native mail client written in Rust with a Qt Quick interface. It looks and
 works the same on every desktop, on Wayland and on X11. It works with Microsoft
 365 and Outlook.com, Gmail and Google Workspace, Yahoo, iCloud, Fastmail, and
 any other server with IMAP and SMTP.
 .
 my-mail talks to your mail provider directly: no server of ours, no telemetry,
 no ads. Your sign-in stays in your system's keyring. Formatted mail is cleaned
 before it is shown, and shown inside a sandbox.
 .
 This package brings its own Qt in /opt/my-mail, because Debian and Ubuntu
 have older ones. It does not update itself: look for a new version from time
 to time.
CONTROL
for script in postinst prerm postrm; do install -m755 "$HERE/$script" "$root/DEBIAN/$script"; done
(cd "$root" && find usr opt -type f -print0 | sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"

find "$root" -exec touch --no-dereference --date="@$SOURCE_DATE_EPOCH" {} +
package=/packages/my-mail_${VERSION}-1_amd64.deb
# xz, which every dpkg reads.
dpkg-deb --root-owner-group -Zxz --build "$root" "$package"

# What is inside is what was checked.
unpacked=$(mktemp -d)
dpkg-deb --extract "$package" "$unpacked"
/packaging/check-release-binary.sh "$unpacked"/opt/my-mail/bin/*
rm -rf "$unpacked"

# Not ours to change: what lintian says of a package that keeps its libraries in /opt.
lintian --suppress-tags-from-file "$HERE/lintian-accepted.txt" --fail-on error,warning "$package"
