#!/bin/bash
# Builds my-mail and lays out the folder that the .deb and the AppImage wrap. Runs inside the image of
# Containerfile (packaging/build-packages.sh starts it).
#
#   /src     the source tree, a copy         /packaging  this folder's parent (read only)
#   /build   Cargo's folders, kept between runs
#   /out     receives bundle/, outside.txt and carried/
#
# bundle/ is laid out as Qt is, so that Qt finds everything from the place of its own libraries and the
# folder can stand anywhere: bin, lib, plugins, qml, libexec, resources, translations, licences.
set -euo pipefail

# shellcheck disable=SC1091 # part of the image
source /opt/rh/gcc-toolset-14/enable
QT=/opt/qt
OUT=/out/bundle

export QMAKE=$QT/bin/qmake
export CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target CARGO_INCREMENTAL=0
# The program finds the libraries beside it. Rust's own linker, for cxx-qt would take this system's gold,
# which leaves its start-up code out. The other two make the program's bytes the same wherever it is built.
export RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-Wl,-rpath,\$ORIGIN/../lib --remap-path-prefix=/src=. --remap-path-prefix=/build/cargo=cargo"
cd /src
cargo build --release --locked -p my-mail

/packaging/check-release-binary.sh "$CARGO_TARGET_DIR/release/my-mail"

if [[ ${WITH_TESTS:-0} == 1 ]]; then
  # In a folder of their own: they build the app with its test hooks (packaging/test-packages.sh).
  CARGO_TARGET_DIR=/build/tests cargo test --release --locked -p my-mail --no-run --test app --test reading
fi

rm -rf "$OUT"
mkdir -p "$OUT"
python3 /packaging/bundle/lay_out.py --qt "$QT" --app "$CARGO_TARGET_DIR/release/my-mail" \
  --qml /src/app/qml --out "$OUT"

strip --strip-all "$OUT/bin/my-mail"

licences=$OUT/licences
mkdir -p "$licences/qt"
install -m644 /src/LICENSE "$licences/my-mail.txt"
install -m644 /src/app/resources/fonts/LICENCE.txt "$licences/Ubuntu-Sans.txt"
install -m644 /packaging/bundle/licences/ICU.txt "$licences/ICU.txt"
# Qt's own lists of what is in it, Chromium's parts included, with their authors, and the texts they lack.
for list in "$QT"/sbom/*.spdx; do
  [[ $list == *.source.spdx ]] || install -m644 "$list" "$licences/qt/"
done
python3 /packaging/bundle/licences.py "$licences/qt" /packaging/bundle/licences/spdx "$licences/qt/texts"
install -m644 /packaging/bundle/SOURCES.txt "$licences/SOURCES.txt"

# What only the AppImage carries.
rm -rf /out/carried
python3 /packaging/appimage/collect.py /packaging/appimage/carried.txt /out/outside.txt /out/carried

find "$OUT" -type d -exec chmod 755 {} +
find "$OUT" -type f -exec chmod 644 {} +
chmod 755 "$OUT/bin/my-mail" "$OUT/libexec/QtWebEngineProcess"
