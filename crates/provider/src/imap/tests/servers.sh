#!/bin/sh
# Runs tests/servers.rs against real servers on this computer: Dovecot in four configurations, and GreenMail, which also takes
# mail and keeps it all for itself (tests/outgoing.rs). Needs podman or
# docker, and the images, which this script does not download:
#
#   podman pull docker.io/dovecot/dovecot:2.4.5
#   podman pull docker.io/greenmail/standalone:2.1.18
#
# The servers listen on this computer only, hold made-up mail only, and are removed at the end.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
engine="${CONTAINER_ENGINE:-podman}"
port="${MY_MAIL_IMAP_PORT:-31994}"
smtp_port="${MY_MAIL_SMTP_PORT:-31466}"
name="my-mail-imap-$$"
trap '"$engine" rm -f "$name" > /dev/null 2>&1 || true' EXIT INT TERM
cd "$here"

run() {
    MY_MAIL_IMAP_PORT="$port" MY_MAIL_IMAP_USER="$1" MY_MAIL_IMAP_PASSWORD="$2" \
        cargo test --offline -p my-mail-provider --lib "imap::tests::$3" -- --ignored --test-threads=1
}

[ $# -gt 0 ] || set -- everything no-qresync no-condstore no-uidplus greenmail
for configuration in "$@"; do
    [ "$configuration" != greenmail ] || continue
    echo "== Dovecot, $configuration"
    "$engine" run --rm -d --name "$name" --pull never -e USER_PASSWORD=made-up \
        -p "127.0.0.1:$port:31993" \
        -v "$here/../../../../imap/tests/dovecot/$configuration.conf:/etc/dovecot/conf.d/90-my-mail.conf:ro,Z" \
        docker.io/dovecot/dovecot:2.4.5 > /dev/null
    run ann@example.org made-up servers
    run ann@example.org made-up putting
    "$engine" rm -f "$name" > /dev/null
done
case " $* " in *" greenmail "*) ;; *) exit 0 ;; esac
echo "== GreenMail"
"$engine" run --rm -d --name "$name" --pull never -p "127.0.0.1:$port:3993" -p "127.0.0.1:$smtp_port:3465" \
    -e GREENMAIL_OPTS="-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users=ann:secret@example.org" \
    docker.io/greenmail/standalone:2.1.18 > /dev/null
run ann secret servers
run ann secret putting
MY_MAIL_SMTP_PORT="$smtp_port" run ann secret outgoing
