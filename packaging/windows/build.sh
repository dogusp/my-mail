#!/bin/bash
# Builds the installer for Windows, in Git's bash on a Windows with Visual Studio 2022, its C++ tools and Rust.
#
#   packaging/windows/build.sh [--test-build] <folder>
#
# <folder> must not exist. It receives my-mail-<version>-x86_64-setup.exe with its SHA256SUMS, and with --test-build also
# tests/: the test build of my-mail and the tests that packaging/windows/test.sh runs where it is installed.
#
#   QT, QMAKE                     Qt with Qt WebEngine, and its qmake.exe (.github/ports/qt.txt)
#   OPENSSL_DIR, OPENSSL_STATIC   our own OpenSSL (packaging/openssl)
#   LIBCLANG_PATH                 where libclang.dll is
#
# What is installed is laid out by windeployqt, Qt's own tool, which finds the QML modules and plugins. It changes nothing
# in Qt's libraries here (--no-patchqt), so they keep the signature of the Qt Company; qt.conf tells them where they are.
# Nothing is published.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/version.sh
source "$here/../version.sh"
tests=0
if [[ ${1:-} == --test-build ]]; then tests=1; shift; fi
out=${1:?usage: $0 [--test-build] <folder>}
[[ ! -e $out ]] || { echo "error: $out exists already" >&2; exit 1; }
: "${QT:?}" "${QMAKE:?}" "${OPENSSL_DIR:?}"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$root"
windows() { cygpath -w "$1"; }
# Options that begin with one slash stay as they are.
export MSYS2_ARG_CONV_EXCL='*'
qt=$(cygpath -u "$QT")
openssl=$(cygpath -u "$OPENSSL_DIR")
programs=$(cygpath -u 'C:\Program Files (x86)')
python=${PYTHON:-python}

work=$out/work
bundle=$work/bundle
mkdir -p "$bundle"

echo "== licences"
# First, as it takes a second and the rest half an hour.
licences=$bundle/licences
mkdir -p "$licences/qt"
cp LICENSE "$licences/my-mail.txt"
cp app/resources/fonts/LICENCE.txt "$licences/Ubuntu-Sans.txt"
cp packaging/bundle/licences/ICU.txt "$licences/ICU.txt"
cp "$openssl/LICENSE.txt" "$licences/OpenSSL.txt"
cp "$here/SOURCES.txt" "$licences/SOURCES.txt"
for list in "$qt"/sbom/*.spdx; do
  [[ $list == *.source.spdx ]] || cp "$list" "$licences/qt/"
done
"$python" packaging/bundle/licences.py windows "$(windows "$licences/qt")" "$(windows "$licences/qt/texts")"

echo "== my-mail.exe's icon and version"
"$python" packaging/icons.py --check
kits=("$programs/Windows Kits/10/bin/"10.*/x64/rc.exe)
rc=${kits[${#kits[@]} - 1]}
printf '#define VERSION_NUMBERS %s\n#define VERSION_TEXT "%s"\n' "${VERSION//./,},0" "$VERSION" > "$work/version.h"
(cd "$here" && "$rc" /nologo "/i$(windows "$work")" "/fo$(windows "$work/my-mail.res")" my-mail.rc)

echo "== the programs"
# No path of this machine in them, and no time.
RUSTFLAGS="--remap-path-prefix=$(windows "$root")=. --remap-path-prefix=$(windows "${CARGO_HOME:-$HOME/.cargo}")=cargo -C link-arg=/Brepro"
export RUSTFLAGS
CARGO_TARGET_DIR=$(windows "$root/target")
export CARGO_TARGET_DIR
built=$root/target/release
cargo rustc --release --locked -p my-mail --bin my-mail -- \
  -C "link-arg=$(windows "$work/my-mail.res")" -C link-arg=/MANIFEST:NO
cargo build --release --locked -p my-mail-pst-helper --bin my-mail-pst
cargo build --release --locked -p my-mail-seal-helper --features program --bin my-mail-seal
cp "$built"/{my-mail,my-mail-pst,my-mail-seal}.exe "$bundle/"
"$here/../check-release-binary.sh" "$bundle"/my-mail{,-pst,-seal}.exe

echo "== Qt"
"$qt/bin/windeployqt.exe" --release --no-patchqt --no-translations --no-compiler-runtime \
  --no-system-d3d-compiler --no-system-dxc-compiler --no-opengl-sw --no-ffmpeg \
  --skip-plugin-types generic,qmltooling,sqldrivers,styles,tls \
  --qmldir "$(windows "$root/app/qml")" --plugindir "$(windows "$bundle/plugins")" \
  --qml-deploy-dir "$(windows "$bundle/qml")" --translationdir "$(windows "$bundle/translations")" \
  "$(windows "$bundle/my-mail.exe")"
cp "$here/qt.conf" "$bundle/"

echo "== Microsoft's libraries"
# Beside the program, which needs no administrator: "local deployment"
# (https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files).
studio=$("$programs/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' \
  -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r')
runtimes=("$(cygpath -u "$studio")"/VC/Redist/MSVC/14.*/x64/Microsoft.VC*.CRT)
cp "${runtimes[${#runtimes[@]} - 1]}"/*.dll "$bundle/"

cp "$here/my-mail.png" "$bundle/"

# A part that is missing gives no error before it is needed.
missing=0
for part in Qt6Core.dll Qt6WebEngineCore.dll QtWebEngineProcess.exe vcruntime140.dll vcruntime140_1.dll msvcp140.dll qt.conf \
  plugins/platforms/qwindows.dll plugins/networkinformation/qnetworklistmanager.dll plugins/iconengines/qsvgicon.dll \
  plugins/imageformats/{qgif,qico,qjpeg,qsvg}.dll qml/QtQuick/qmldir qml/QtQuick/Templates/qmldir qml/QtWebEngine/qmldir \
  resources/{icudtl.dat,qtwebengine_resources.pak,qtwebengine_resources_100p.pak,qtwebengine_resources_200p.pak} \
  resources/v8_context_snapshot.bin translations/qtwebengine_locales/en-US.pak; do
  [[ -s $bundle/$part ]] || { echo "error: $part is not in the bundle" >&2; missing=1; }
done
((missing == 0)) || { find "$bundle" -type f | sort; exit 1; }

# What is ours, for the installer that comes after this one (my-mail.iss).
(cd "$bundle" && { echo io.github.dogusp.my-mail; { find . -type f -printf '%P\n'; echo my-mail.files; } | LC_ALL=C sort | tr / '\134'; }) \
  > "$work/my-mail.files"
mv "$work/my-mail.files" "$bundle/"

echo "== the installer"
read -r sum address < <(grep -v '^#' "$here/inno.txt" | tr -d '\r')
curl --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 -fsSL "$address" > "$work/inno.exe"
echo "$sum *$work/inno.exe" | sha256sum --check --quiet
"$work/inno.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /NOICONS "/DIR=$(windows "$work/inno")"
"$work/inno/ISCC.exe" /Qp "/DVersion=$LABEL" "/DNumbers=$VERSION.0" "/DBundle=$(windows "$bundle")" \
  "/O$(windows "$out")" "$(windows "$here/my-mail.iss")"
(cd "$out" && sha256sum -- *-setup.exe > SHA256SUMS && cat SHA256SUMS)

if ((tests)); then
  echo "== the tests for the installed one"
  # In a folder of their own: they build the app with its test hooks.
  CARGO_TARGET_DIR=$(windows "$root/target/package-tests")
  built=$root/target/package-tests/release
  mkdir -p "$out/tests"
  cargo test --release --locked -p my-mail --no-run --test tour --message-format=json > "$work/tests.json"
  tour=$("$python" "$(windows "$here/../tests/executable.py")" tour < "$work/tests.json" | tr -d '\r')
  cp "$(cygpath -u "$tour")" "$out/tests/tour.exe"
  cp "$built/my-mail.exe" "$out/tests/my-mail.exe"
  cargo build --release --locked -p my-mail-pst-helper --example pst_installed
  cargo build --release --locked -p my-mail-seal --example seal_installed
  cp "$built"/examples/{pst,seal}_installed.exe "$out/tests/"
fi
