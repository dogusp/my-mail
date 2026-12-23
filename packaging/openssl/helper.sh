#!/usr/bin/env bash
# Runs cargo for my-mail-seal, the program that signs and encrypts, with everything its build needs:
#
#   packaging/openssl/helper.sh <folder> build --release    with our own OpenSSL, built there by build.sh
#   packaging/openssl/helper.sh system test                 with the system's, while developing
#
# Without the feature `program` there is no such program, so a package cannot carry half of one by mistake.
# Needs libclang, which reads OpenSSL's headers for Sequoia, and gcc.
set -euo pipefail

if (($# < 2)); then
  echo "usage: ${0##*/} <folder with our OpenSSL>|system <cargo command> [arguments]" >&2
  exit 64
fi
openssl=$1 command=$2
shift 2

if [[ $openssl != system ]]; then
  if [[ ! -f $openssl/include/openssl/opensslv.h ]]; then
    echo "${0##*/}: no OpenSSL in $openssl; build.sh puts one there" >&2
    exit 1
  fi
  OPENSSL_DIR=$(cd "$openssl" && pwd)
  export OPENSSL_DIR OPENSSL_STATIC=1 OPENSSL_NO_VENDOR=1
fi

# Where only libclang is installed and not clang itself, it lacks the headers of a compiler (stddef.h): gcc has them.
if ! command -v clang >/dev/null; then
  headers=$(gcc -print-file-name=include)
  export BINDGEN_EXTRA_CLANG_ARGS="${BINDGEN_EXTRA_CLANG_ARGS:+$BINDGEN_EXTRA_CLANG_ARGS }-isystem $headers"
fi

cd "$(dirname "$0")/../.."
exec cargo "$command" -p my-mail-seal-helper --features program "$@"
