#!/bin/sh
# Runs tests/servers.rs, the engine and all reading, against real mail servers on this computer: Dovecot in four
# configurations, and GreenMail. Needs podman or docker, and the images, which this script does not download:
#
#   podman pull docker.io/dovecot/dovecot:2.4.5
#   podman pull docker.io/greenmail/standalone:2.1.18
#
# The servers listen on this computer only, hold made-up mail only, and are removed at the end. Words after the script's name
# say which of them run, as in `servers.sh everything greenmail`.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
engine="${CONTAINER_ENGINE:-podman}"
port="${MY_MAIL_IMAP_PORT:-31995}"
name="my-mail-sync-$$"
trap '"$engine" rm -f "$name" > /dev/null 2>&1 || true' EXIT INT TERM
cd "$here"
[ $# -gt 0 ] || set -- everything no-qresync no-condstore no-uidplus greenmail

for configuration in "$@"; do
    echo "== $configuration"
    if [ "$configuration" = greenmail ]; then
        # Whoever signs in has a mailbox.
        "$engine" run --rm -d --name "$name" --pull never -p "127.0.0.1:$port:3993" \
            -e GREENMAIL_OPTS="-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.auth.disabled" \
            docker.io/greenmail/standalone:2.1.18 > /dev/null
    else
        "$engine" run --rm -d --name "$name" --pull never -e USER_PASSWORD=made-up \
            -p "127.0.0.1:$port:31993" \
            -v "$here/../../imap/tests/dovecot/$configuration.conf:/etc/dovecot/conf.d/90-my-mail.conf:ro,Z" \
            docker.io/dovecot/dovecot:2.4.5 > /dev/null
    fi
    MY_MAIL_IMAP_PORT="$port" MY_MAIL_IMAP_PASSWORD=made-up MY_MAIL_SERVER="$configuration" \
        cargo test --offline -p my-mail-sync --test servers -- --ignored --test-threads=1
    "$engine" rm -f "$name" > /dev/null
done
