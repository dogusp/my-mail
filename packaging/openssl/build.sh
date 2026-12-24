#!/bin/bash
# Builds our own OpenSSL as two static libraries, without network.
#
#   packaging/openssl/build.sh <archive> <folder>
#
# <archive> is what fetch.sh gave; <folder> must not exist and receives include/, lib/ and LICENSE.txt. The build of
# my-mail then finds it with
#
#   OPENSSL_DIR=<folder> OPENSSL_STATIC=1 OPENSSL_NO_VENDOR=1
#
# OPENSSL_TARGET names another system or processor than this one, in OpenSSL's words (darwin64-x86_64, darwin64-arm64:
# the program for macOS is for both).
#
# Needs a C compiler, make, tar, and Perl with FindBin, IPC::Cmd, Time::Piece, File::Compare and File::Copy. The same
# compiler makes the same bytes in any folder and at any time.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
archive=$(realpath "${1:?usage: $0 <archive> <folder>}")
target=$(realpath -m "${2:?usage: $0 <archive> <folder>}")
[[ ! -e $target ]] || { echo "error: $target exists already" >&2; exit 1; }
read -r sum address < <(grep -v '^#' "$here/source.txt")
echo "$sum  $archive" | sha256sum --check --quiet

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -xzf "$archive" -C "$work"
cd "$work/$(basename "$address" .tar.gz)"
# Settings of the machine that builds do not get into it.
unset CC CXX CFLAGS CPPFLAGS CXXFLAGS LDFLAGS AR RANLIB MAKEFLAGS OPENSSL_CONF PERL5LIB
# OpenSSL writes the time of its build into itself. Ours is the time of its release.
SOURCE_DATE_EPOCH=$(stat -c %Y Configure)
export SOURCE_DATE_EPOCH LC_ALL=C.UTF-8

options=(
  # Libraries to link in, which load nothing at run time and read no settings from the disk.
  no-shared no-module no-dso no-engine no-autoload-config
  # Only what S/MIME and OpenPGP need: no networking, no protocols, no old hardware, no questions on a terminal.
  no-sock no-dtls no-quic no-cmp no-ts no-srp no-psk no-comp no-afalgeng no-uplink no-ui-console
  # Ciphers, hashes and curves that no mail uses, not even old mail: Blowfish, ARIA, SEED, the Chinese and Russian
  # ones, RC4, and curves over binary fields. What stays for reading old mail alone: CAST5 (GnuPG's own choice for
  # many years), IDEA (PGP 2), Triple DES, RC2 (key files from Windows), RIPEMD-160, SHA-1 and MD5.
  no-bf no-aria no-seed no-sm2 no-sm3 no-sm4 no-gost no-rc4 no-rc5 no-mdc2 no-md4 no-whirlpool no-ec2m
  no-tests no-apps no-docs
)
hardening=(-fstack-protector-strong -fstack-clash-protection -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2)
[[ ${OPENSSL_TARGET:-$(uname -m)} != *x86_64 ]] || hardening+=(-fcf-protection)

run() {
  "$@" > "$work/log" 2>&1 || { tail -40 "$work/log" >&2; echo "error: $1 failed" >&2; exit 1; }
}
# Both folders are written into the library, and it finds nothing there.
# Without a target Configure finds out by itself.
run ./Configure ${OPENSSL_TARGET:+"$OPENSSL_TARGET"} "${options[@]}" "${hardening[@]}" \
  --prefix=/nonexistent --openssldir=/nonexistent/ssl --libdir=lib
run make -j"${JOBS:-$(nproc)}" build_libs
run make install_dev DESTDIR="$work/out"

mkdir -p "$target/lib"
cp -r "$work/out/nonexistent/include" "$target/"
cp "$work/out/nonexistent/lib/"{libcrypto,libssl}.a "$target/lib/"
cp LICENSE.txt "$target/"
version=$(basename "$address" .tar.gz)
grep -qaF "OpenSSL ${version#openssl-} " "$target/lib/libcrypto.a" || {
  echo "error: this is not OpenSSL ${version#openssl-}" >&2
  exit 1
}
echo "OpenSSL ${version#openssl-} is in $target"
