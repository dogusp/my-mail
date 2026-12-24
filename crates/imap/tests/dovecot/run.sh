#!/bin/sh
# Runs tests/dovecot.rs against a real Dovecot, in four configurations: everything it has, without
# QRESYNC, without CONDSTORE and MOVE, and without UIDPLUS. Needs podman or docker, and the image:
#
#   podman pull docker.io/dovecot/dovecot:2.4.5
#   sh crates/imap/tests/dovecot/run.sh
#
# Nothing is downloaded by this script. The server listens on this computer only, holds made-up mail
# only, and is removed at the end.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
engine="${CONTAINER_ENGINE:-podman}"
image="${DOVECOT_IMAGE:-docker.io/dovecot/dovecot:2.4.5}"
port="${MY_MAIL_DOVECOT_PORT:-31993}"
name="my-mail-dovecot-$$"
if ! "$engine" image inspect "$image" > /dev/null 2>&1; then
    echo "The image $image is not on this computer. Get it with: $engine pull $image" >&2
    exit 1
fi
trap '"$engine" rm -f "$name" > /dev/null 2>&1 || true' EXIT INT TERM
[ $# -gt 0 ] || set -- everything no-qresync no-condstore no-uidplus
for configuration in "$@"; do
    echo "== $configuration"
    "$engine" run --rm -d --name "$name" --pull never -e USER_PASSWORD=made-up \
        -p "127.0.0.1:$port:31993" \
        -v "$here/$configuration.conf:/etc/dovecot/conf.d/90-my-mail.conf:ro,Z" "$image" > /dev/null
    MY_MAIL_SERVERS=1 MY_MAIL_DOVECOT_PORT="$port" MY_MAIL_DOVECOT="$configuration" \
        cargo test -p my-mail-imap --test dovecot -- --ignored --test-threads=1 --nocapture
    "$engine" rm -f "$name" > /dev/null
done
