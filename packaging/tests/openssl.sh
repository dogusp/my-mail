#!/bin/bash
# Whether everything that names our OpenSSL names the same one (packaging/openssl/README.md). No network.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
line=$(grep -v '^#' "$here/openssl/source.txt")
read -r sum address <<< "$line"
failed=0
missing() { echo "error: $1 does not have $2" >&2; failed=1; }
grep -qxF "$line" "$here/sources.txt" || missing packaging/sources.txt "the line of openssl/source.txt"
manifest=$here/flatpak/io.github.dogusp.my-mail.yml
for text in "url: $address" "sha256: $sum" "openssl/build.sh $(basename "$address") "; do
  grep -qF "$text" "$manifest" || missing "$manifest" "$text"
done
((failed == 0)) && echo "one OpenSSL everywhere: $(basename "$address" .tar.gz)"
