#!/bin/bash
# Tries packaging/bundle/check-signatures.sh: a package as the distribution signed it passes; the same without
# its signature, changed, signed by someone else, under another name or not there is refused.
#
#   packaging/tests/signatures.sh       (after build-packages.sh, whose image my-mail-packages-bundle it uses)
set -euo pipefail

if [[ ${1:-} != --inside ]]; then
  packaging=$(cd "$(dirname "$0")/.." && pwd)
  engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker)}
  exec "$engine" run --rm --security-opt label=disable -v "$packaging:/packaging:ro" my-mail-packages-bundle \
    bash /packaging/tests/signatures.sh --inside
fi

check=/packaging/bundle/check-signatures.sh
key=/etc/pki/rpm-gpg/RPM-GPG-KEY-Rocky-9
dnf -q -y install rpm-sign gnupg2 > /dev/null
cd "$(mktemp -d)"
mkdir good unsigned changed other renamed
(cd good && dnf -q download --source --enablerepo='*-source' xcb-util)
name=$(basename good/*.src.rpm)

accepts() { "$check" "$key" "$1" || { echo "error: $1 was refused"; exit 1; }; }
refuses() {
  local said
  if said=$("$check" "$key" "$1" 2>&1); then echo "error: $1 was accepted"; exit 1; fi
  grep -q "$2" <<< "$said" || { echo "error: $1 was refused for another reason: $said"; exit 1; }
  echo "refused: $1"
}

accepts "good/$name"

cp "good/$name" unsigned/
rpmsign --delsign "unsigned/$name" > /dev/null
rpm --checksig "unsigned/$name"
refuses "unsigned/$name" 'no valid signature'

# One byte of the files inside; the signed header stays as it is.
cp "good/$name" changed/
size=$(stat -c %s "changed/$name")
byte=$(od -An -tu1 -j $((size - 1000)) -N1 "changed/$name")
printf "\\x$(printf %02x $((byte ^ 255)))" | dd of="changed/$name" bs=1 seek=$((size - 1000)) conv=notrunc status=none
refuses "changed/$name" 'no valid signature'

cp "unsigned/$name" other/
export GNUPGHOME=$PWD/gpg
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --passphrase '' --quick-generate-key 'Someone Else' rsa3072 sign never
rpmsign --define '_gpg_name Someone Else' --addsign "other/$name" > /dev/null
refuses "other/$name" 'no valid signature'

cp "good/$name" renamed/another-1.0-1.el9.src.rpm
refuses renamed/another-1.0-1.el9.src.rpm 'another package'
refuses nothing-1.0-1.el9.src.rpm 'no valid signature'
if "$check" "$key" "good/$name" "unsigned/$name" 2> /dev/null; then echo "error: one bad one among good ones was accepted"; exit 1; fi
echo "signatures: all as they should be"
