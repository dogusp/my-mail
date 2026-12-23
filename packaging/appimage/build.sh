#!/bin/bash
# Wraps the prepared folder into the AppImage. Runs inside the image of packaging/Containerfile.wrap.
#
#   /src  the source tree    /packaging  this folder's parent    /out  bundle/ and carried/ (read only)
#   /packages  receives the .AppImage and its .zsync    VERSION, SOURCE_DATE_EPOCH  from build-packages.sh
set -euo pipefail

APP_ID=io.github.dogusp.my-mail
app=$(mktemp -d)/my-mail.AppDir
trap 'rm -rf "$(dirname "$app")"' EXIT

mkdir -p "$app"
cp -a /out/bundle "$app/usr"
cp -a /out/carried/lib/. "$app/usr/lib/"
cp -a /out/carried/licences "$app/usr/licences/system"
install -m644 /out/carried/packages.txt "$app/usr/licences/system/packages.txt"
# The program at the start of the file and what is linked into it: an upstream binary (Containerfile.wrap).
install -Dm644 /packaging/appimage/licences/runtime/*.txt -t "$app/usr/licences/runtime"
# They find each other beside themselves, as Qt's do.
for library in /out/carried/lib/*; do
  patchelf --set-rpath '$ORIGIN' "$app/usr/lib/$(basename "$library")"
done

# Which package this copy came with (packaging/deb/build.sh).
mkdir -p "$app/usr/share/my-mail"
echo AppImage > "$app/usr/share/my-mail/package"

# The program itself, not a script that sets variables: those would reach every program my-mail starts.
# Everything is found from the place of the files.
ln -s usr/bin/my-mail "$app/AppRun"
install -m644 "/src/packaging/flatpak/$APP_ID.desktop" "$app/$APP_ID.desktop"
install -Dm644 "/src/packaging/flatpak/$APP_ID.desktop" -t "$app/usr/share/applications"
install -Dm644 "/src/packaging/flatpak/$APP_ID.metainfo.xml" -t "$app/usr/share/metainfo"
# appimagetool looks for this older name of the same file.
ln -s "$APP_ID.metainfo.xml" "$app/usr/share/metainfo/$APP_ID.appdata.xml"
install -Dm644 "/src/packaging/flatpak/$APP_ID.svg" -t "$app/usr/share/icons/hicolor/scalable/apps"
install -m644 "/src/packaging/flatpak/$APP_ID.svg" "$app/$APP_ID.svg"
ln -s "$APP_ID.svg" "$app/.DirIcon"

desktop-file-validate "$app/$APP_ID.desktop"
appstreamcli validate --no-net "$app/usr/share/metainfo/$APP_ID.metainfo.xml"
/packaging/check-release-binary.sh "$app/usr/bin/my-mail"

find "$app" -type d -exec chmod 755 {} +
find "$app" -exec touch --no-dereference --date="@$SOURCE_DATE_EPOCH" {} +

# `~` has no place in the name of a download.
name=my-mail-${VERSION//\~/-}-x86_64.AppImage
cd /packages
# The address is for tools such as AppImageUpdate, which ask it when the user starts them. my-mail never does.
ARCH=x86_64 /opt/appimagetool --no-appstream --comp zstd \
  --mksquashfs-opt -Xcompression-level --mksquashfs-opt 22 --mksquashfs-opt -b --mksquashfs-opt 1M \
  --runtime-file /opt/appimage-runtime \
  --updateinformation "gh-releases-zsync|dogusp|my-mail|latest|my-mail-*-x86_64.AppImage.zsync" \
  "$app" "$name"
# Made again, for the first one says when it was made.
touch --date="@$SOURCE_DATE_EPOCH" "$name"
zsyncmake -u "$name" -o "$name.zsync" "$name"

# What is inside is what was checked.
unpacked=$(mktemp -d)
(cd "$unpacked" && "/packages/$name" --appimage-extract usr/bin/my-mail > /dev/null)
/packaging/check-release-binary.sh "$unpacked"/*/usr/bin/my-mail
rm -rf "$unpacked"
