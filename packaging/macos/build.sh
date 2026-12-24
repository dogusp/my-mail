#!/bin/bash
# Builds the disk image for macOS, for both kinds of Mac in one, on a Mac with Xcode's command line tools and Rust.
#
#   packaging/macos/build.sh [--test-build] <folder>
#
# <folder> must not exist. It receives my-mail-<version>-universal.dmg with its SHA256SUMS, and with --test-build also
# tests/: the test build of my-mail and the tests that packaging/macos/test.sh runs where it is installed.
#
#   QT, QMAKE   Qt with Qt WebEngine for both processors, and its qmake (.github/ports/qt.txt)
#   OPENSSL     a folder with our own OpenSSL in arm64/ and x86_64/ (packaging/openssl/build.sh, OPENSSL_TARGET)
#
# The bundle is laid out by macdeployqt, Qt's own tool. Everything in it is signed "ad hoc", without a certificate:
# Apple silicon starts nothing without a signature, and there is no paid one (CLAUDE.md, 2026-12-23), so the user allows
# my-mail once in System Settings. All its programs run in the hardened runtime; my-mail has the one exception it cannot do
# without (my-mail.entitlements), the browser engine's process those Qt gives it, the two helpers none.
# Nothing is published.
#
# macOS has bash 3.2.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/version.sh
source "$here/../version.sh"
# shellcheck source=packaging/tell-errors.sh
source "$here/../tell-errors.sh"
tests=0
if [[ ${1:-} == --test-build ]]; then tests=1; shift; fi
out=${1:?usage: $0 [--test-build] <folder>}
[[ ! -e $out ]] || { echo "error: $out exists already" >&2; exit 1; }
: "${QT:?}" "${QMAKE:?}" "${OPENSSL:?}"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$root"
export MACOSX_DEPLOYMENT_TARGET=14.4
python=${PYTHON:-python3}

work=$out/work
app=$work/image/my-mail.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# No path of this machine in the programs.
export RUSTFLAGS="--remap-path-prefix=$root=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
rustup target add aarch64-apple-darwin x86_64-apple-darwin

# Cargo for one processor, with its OpenSSL: `for_mac <arm64|x86_64> <arguments of cargo>`.
for_mac() {
  local processor=$1 target=x86_64-apple-darwin
  [[ $processor != arm64 ]] || target=aarch64-apple-darwin
  shift
  OPENSSL_DIR=$OPENSSL/$processor OPENSSL_STATIC=1 OPENSSL_NO_VENDOR=1 cargo "$@" --locked --release --target "$target"
}
# Signs a program without a certificate, in the hardened runtime
# (https://developer.apple.com/documentation/security/hardened-runtime): `harden <program or bundle> [<entitlements>]`.
harden() {
  codesign --force --options runtime ${2:+--entitlements "$2"} --sign - "$1"
}
# One program for both, from <folder>/<target>/release/<name>.
join() {
  lipo -create "$1/aarch64-apple-darwin/release/$2" "$1/x86_64-apple-darwin/release/$2" -output "$3"
}

echo "== licences"
# First, as it takes a second and the rest half an hour.
licences=$app/Contents/Resources/licences
mkdir -p "$licences/qt"
cp LICENSE "$licences/my-mail.txt"
cp app/resources/fonts/LICENCE.txt "$licences/Ubuntu-Sans.txt"
cp packaging/bundle/licences/ICU.txt "$licences/ICU.txt"
cp "$OPENSSL/arm64/LICENSE.txt" "$licences/OpenSSL.txt"
cp "$here/SOURCES.txt" "$licences/SOURCES.txt"
for list in "$QT"/sbom/*.spdx; do
  [[ $list == *.source.spdx ]] || cp "$list" "$licences/qt/"
done
"$python" packaging/bundle/licences.py macos "$licences/qt" "$licences/qt/texts"

echo "== the programs"
export CARGO_TARGET_DIR=$root/target
for processor in arm64 x86_64; do
  for_mac "$processor" build -p my-mail --bin my-mail
  for_mac "$processor" build -p my-mail-pst-helper --bin my-mail-pst
  for_mac "$processor" build -p my-mail-seal-helper --features program --bin my-mail-seal
done
for name in my-mail my-mail-pst my-mail-seal; do
  join "$CARGO_TARGET_DIR" "$name" "$app/Contents/MacOS/$name"
done
"$here/../check-release-binary.sh" "$app"/Contents/MacOS/my-mail{,-pst,-seal}

echo "== the bundle"
"$python" packaging/icons.py --check
sed "s/@VERSION@/$VERSION/" "$here/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp "$here/my-mail.icns" "$app/Contents/Resources/"

echo "== Qt"
# It copies, corrects the places the libraries look for each other, and strips.
"$QT/bin/macdeployqt" "$app" -qmldir="$root/app/qml" -verbose=1 -no-codesign
# Qt never reaches the network in my-mail, Rust does.
rm -rf "${app:?}/Contents/PlugIns/tls"

echo "== signatures"
# Its own would put one set of exceptions on every program. From the inside out, as Apple asks: what is signed holds the
# signatures of what is in it.
find "$app/Contents" -type f -name '*.dylib' -print0 | xargs -0 -n 50 codesign --force --sign -
engine_process=$app/Contents/Frameworks/QtWebEngineCore.framework/Versions/A/Helpers/QtWebEngineProcess.app
# The exceptions Qt says its process needs (https://doc.qt.io/qt-6/qtwebengine-deploying.html), from Qt's own file.
harden "$engine_process" "$engine_process/Contents/Resources/QtWebEngineProcess.entitlements"
for framework in "$app"/Contents/Frameworks/*.framework; do
  codesign --force --sign - "$framework/Versions/A"
done
harden "$app/Contents/MacOS/my-mail-pst"
harden "$app/Contents/MacOS/my-mail-seal"
harden "$app" "$here/my-mail.entitlements"
codesign --verify --deep --strict --verbose=2 "$app"

# A part that is missing gives no error before it is needed.
missing=0
engine=Contents/Frameworks/QtWebEngineCore.framework/Versions/A
for part in Contents/Frameworks/QtCore.framework "$engine/Helpers/QtWebEngineProcess.app" "$engine/Resources/icudtl.dat" \
  "$engine/Resources/qtwebengine_resources.pak" "$engine/Resources/v8_context_snapshot.arm64.bin" \
  "$engine/Resources/v8_context_snapshot.x86_64.bin" Contents/PlugIns/platforms/libqcocoa.dylib \
  Contents/PlugIns/networkinformation/libqapplenetworkinformation.dylib Contents/PlugIns/iconengines/libqsvgicon.dylib \
  Contents/PlugIns/imageformats/libq{gif,ico,jpeg,svg}.dylib Contents/Resources/qml/QtQuick/qmldir \
  Contents/Resources/qml/QtWebEngine/qmldir; do
  [[ -e $app/$part ]] || { echo "error: $part is not in the bundle" >&2; missing=1; }
done
for name in my-mail my-mail-pst my-mail-seal; do
  # otool names the file itself above each part, and that one is in this machine's folders.
  if otool -L -l "$app/Contents/MacOS/$name" | grep -vF "$app/Contents/MacOS/$name (" | grep -F "$HOME"; then
    echo "error: $name looks for libraries in this machine's folders" >&2
    missing=1
  fi
done
((missing == 0)) || { find "$app" -type f | sort; exit 1; }

echo "== the image"
# Dragging one onto the other installs it.
ln -s /Applications "$work/image/Applications"
image=$out/my-mail-$LABEL-universal.dmg
hdiutil create -volname my-mail -srcfolder "$work/image" -fs HFS+ -format ULFO "$image"
(cd "$out" && shasum -a 256 -- *.dmg > SHA256SUMS && cat SHA256SUMS)

if ((tests)); then
  echo "== the tests for the installed one"
  # In a folder of their own: they build the app with its test hooks.
  export CARGO_TARGET_DIR=$root/target/package-tests
  mkdir -p "$out/tests"
  for processor in arm64 x86_64; do
    for_mac "$processor" test -p my-mail --no-run --test tour --message-format=json > "$work/tests.json"
    cp "$("$python" packaging/tests/executable.py tour < "$work/tests.json")" "$work/tour.$processor"
    for_mac "$processor" build -p my-mail-pst-helper --example pst_installed
    for_mac "$processor" build -p my-mail-seal --example seal_installed
  done
  lipo -create "$work/tour.arm64" "$work/tour.x86_64" -output "$out/tests/tour"
  join "$CARGO_TARGET_DIR" my-mail "$out/tests/my-mail"
  join "$CARGO_TARGET_DIR" examples/pst_installed "$out/tests/pst_installed"
  join "$CARGO_TARGET_DIR" examples/seal_installed "$out/tests/seal_installed"
  # These two are linked to Qt and stand in the bundle, beside my-mail.
  for name in tour my-mail; do
    install_name_tool -add_rpath @executable_path/../Frameworks "$out/tests/$name"
  done
  for name in tour pst_installed seal_installed; do
    codesign --force --sign - "$out/tests/$name"
  done
  # As the one it stands for. The second is to show that the exception is needed.
  cp "$out/tests/my-mail" "$out/tests/my-mail-without"
  harden "$out/tests/my-mail" "$here/my-mail.entitlements"
  harden "$out/tests/my-mail-without"
fi
