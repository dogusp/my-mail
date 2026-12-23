#!/bin/bash
# Refuses source packages that are not signed with the distribution's key.
#
#   check-signatures.sh <the key's file> <package.src.rpm>...
#
# `rpm --checksig` alone is content with a package that has no signature at all. This asks for a valid one, by this
# key and no other, and that the file is the package its name says. packaging/tests/signatures.sh tries it.
set -euo pipefail

key=${1:?usage: $0 <key> <package>...}
shift
(($#)) || { echo "error: no package to check" >&2; exit 2; }
# A list of keys of its own, with this one in it.
keys=$(mktemp -d)
trap 'rm -rf "$keys"' EXIT
rpmkeys --dbpath "$keys" --import "$key"

failed=0
for package; do
  if ! said=$(LC_ALL=C rpmkeys --dbpath "$keys" --define '_pkgverify_level all' --checksig --verbose "$package" 2>&1) ||
    ! grep -Eq '^ +Header .*Signature, key ID [0-9a-f]+: OK$' <<< "$said" ||
    grep -Eq 'NOKEY|NOTTRUSTED|NOTFOUND|BAD' <<< "$said"; then
    printf 'error: %s has no valid signature by %s:\n%s\n' "$package" "$key" "$said" >&2
    failed=1
  elif [[ $(rpm --dbpath "$keys" -qp --qf '%{NAME}-%{VERSION}-%{RELEASE}.src.rpm %{SOURCEPACKAGE}' "$package") != "$(basename "$package") 1" ]]; then
    echo "error: $package is another package than its name says" >&2
    failed=1
  fi
done
((failed == 0)) || exit 1
echo "$# packages are signed by $(basename "$key")"
