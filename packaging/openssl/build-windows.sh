#!/bin/bash
# The counterpart of build.sh for Windows: our own OpenSSL as two static libraries with Microsoft's compiler, in Git's bash.
#
#   packaging/openssl/build-windows.sh <archive> <folder>
#
# <archive> is what fetch.sh gave; <folder> must not exist and receives include/, lib/ and LICENSE.txt. Needs Visual Studio
# with its C++ tools, and Perl (Strawberry Perl, not that of Git). NASM is used when it is there.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# As Git's bash writes them, /d/a/…: tar takes the D of `D:/a/…` for the name of another machine.
archive=$(realpath "$(cygpath -u "${1:?usage: $0 <archive> <folder>}")")
target=$(realpath -m "$(cygpath -u "${2:?usage: $0 <archive> <folder>}")")
[[ ! -e $target ]] || { echo "error: $target exists already" >&2; exit 1; }
read -r sum address < <(grep -v '^#' "$here/source.txt" | tr -d '\r')
echo "$sum *$archive" | sha256sum --check --quiet

# The same is left out as on the other systems.
options=()
eval "$(sed -n '/^options=(/,/^)/p' "$here/build.sh" | tr -d '\r')"
command -v nasm > /dev/null || options+=(no-asm)
mkdir -p "$target"
work=$target.work
mkdir "$work"
tar -xzf "$archive" -C "$work"
source=$work/$(basename "$address" .tar.gz)
export PATH="/c/Strawberry/perl/bin:$PATH"
studio=$("$(cygpath -u 'C:\Program Files (x86)')/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' \
  -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r')
# ONECORE is VC-WIN64A without the window system: a helper may not call into it, and the plain target links user32 to ask
# whether it is a service and to show a message box (README.md).
# OpenSSL takes Windows for XP unless it is told otherwise (include/internal/e_os.h), and then asks CryptoAPI for its random
# numbers, which loads a library and reads the registry for each seed. A helper that is locked in can do neither. Windows 10
# is 0x0A00; from 0x0600 on it asks BCrypt.
cat > "$work/build.cmd" <<COMMANDS
call "$studio\\VC\\Auxiliary\\Build\\vcvars64.bat" || exit /b 1
cd /d "$(cygpath -w "$source")" || exit /b 1
perl Configure VC-WIN64A-ONECORE ${options[*]} -D_WIN32_WINNT=0x0A00 --prefix=C:\\nonexistent --openssldir=C:\\nonexistent\\ssl || exit /b 1
nmake /nologo build_libs || exit /b 1
COMMANDS
# Otherwise Git's bash takes `/d` for a folder.
MSYS2_ARG_CONV_EXCL='*' cmd.exe /d /c "$(cygpath -w "$work/build.cmd")"
mkdir -p "$target/lib"
cp -r "$source/include" "$source/LICENSE.txt" "$target/"
cp "$source/"{libcrypto,libssl}.lib "$target/lib/"
version=$(basename "$address" .tar.gz)
grep -qaF "OpenSSL ${version#openssl-} " "$target/lib/libcrypto.lib" || {
  echo "error: this is not OpenSSL ${version#openssl-}" >&2
  exit 1
}
# The old ciphers are built in (`no-module`); a program that looks for a legacy.dll finds none, or somebody else's.
grep -qaF "OpenSSL Legacy Provider" "$target/lib/libcrypto.lib" || {
  echo "error: the ciphers of old key files are not in it" >&2
  exit 1
}
if ! grep -qaF BCryptGenRandom "$target/lib/libcrypto.lib" || grep -qaF CryptAcquireContextW "$target/lib/libcrypto.lib"; then
  echo "error: it would ask CryptoAPI for its random numbers, which a helper cannot" >&2
  exit 1
fi
echo "OpenSSL ${version#openssl-} is in $target"
