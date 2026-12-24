#!/bin/bash
# Builds my-mail and lays out the folder that the .deb and the AppImage wrap. Runs inside the image of
# Containerfile (packaging/build-packages.sh starts it).
#
#   /src     the source tree, a copy         /packaging  this folder's parent (read only)
#   /build   Cargo's folders and our OpenSSL, kept between runs; fetch.sh has filled them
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
export CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
# The program finds the libraries beside it. Rust's own linker, for cxx-qt would take this system's gold,
# which leaves its start-up code out. The other two make the program's bytes the same wherever it is built.
export RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-Wl,-rpath,\$ORIGIN/../lib --remap-path-prefix=/src=. --remap-path-prefix=/build/cargo=cargo"
cd /src
cargo build --release --locked -p my-mail
# The two programs without rights that my-mail starts for signed and encrypted mail and for Outlook's files. Each
# by itself: what one of them needs is not switched on in another.
cargo build --release --locked -p my-mail-pst-helper --bin my-mail-pst
rm -rf /build/openssl/built
archive=$(/packaging/openssl/fetch.sh /build/openssl) # It is there: this only checks it.
JOBS=$CARGO_BUILD_JOBS /packaging/openssl/build.sh "$archive" /build/openssl/built
/src/packaging/openssl/helper.sh /build/openssl/built build --release --locked --bin my-mail-seal

programs=("$CARGO_TARGET_DIR"/release/{my-mail,my-mail-pst,my-mail-seal})
/packaging/check-release-binary.sh "${programs[@]}"

if [[ ${WITH_TESTS:-0} == 1 ]]; then
  # In a folder of their own: they build the app with its test hooks (packaging/test-packages.sh).
  export CARGO_TARGET_DIR=/build/tests
  cargo test --release --locked -p my-mail --no-run --test app --test reading
  cargo build --release --locked -p my-mail-pst-helper --example pst_installed
  cargo build --release --locked -p my-mail-seal --example seal_installed
fi

rm -rf "$OUT"
mkdir -p "$OUT"
python3 /packaging/bundle/lay_out.py --qt "$QT" --qml /src/app/qml --out "$OUT" "${programs[@]}"

strip --strip-all "$OUT"/bin/*

licences=$OUT/licences
mkdir -p "$licences/qt"
install -m644 /src/LICENSE "$licences/my-mail.txt"
install -m644 /src/app/resources/fonts/LICENCE.txt "$licences/Ubuntu-Sans.txt"
install -m644 /packaging/bundle/licences/ICU.txt "$licences/ICU.txt"
install -m644 /build/openssl/built/LICENSE.txt "$licences/OpenSSL.txt"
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
chmod 755 "$OUT"/bin/* "$OUT/libexec/QtWebEngineProcess"
