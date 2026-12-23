#!/bin/sh
# Runs tests/servers.rs against real servers for calendars and contacts: Radicale, Cyrus (what Fastmail runs) and
# Nextcloud (which has SabreDAV in it, as Baïkal and others do). Needs podman or docker, and the images, which this
# script never downloads:
#
#   podman pull ghcr.io/kozea/radicale@sha256:4a257f79ff001850d3b1e94943fc303ef22f24807e2f583289c803ca24c29cff
#   podman pull ghcr.io/cyrusimap/cyrus-docker-test-server@sha256:41454bbd1501a1400f318b03d80cd49269ebf706b607182817d1677c1a923325
#   podman pull docker.io/library/nextcloud@sha256:5595ae2387a168ecb18f68deb26bd6d18da38e10da689a1b229cc74a231a40cc
#   sh crates/dav/tests/servers/run.sh [radicale|cyrus|nextcloud]
#
# The servers listen on this computer only, hold made-up things only, send nothing out, and are removed at the end.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
engine="${CONTAINER_ENGINE:-podman}"
port="${MY_MAIL_DAV_PORT:-31980}"
name="my-mail-dav-$$"
radicale="ghcr.io/kozea/radicale@sha256:4a257f79ff001850d3b1e94943fc303ef22f24807e2f583289c803ca24c29cff"
cyrus="ghcr.io/cyrusimap/cyrus-docker-test-server@sha256:41454bbd1501a1400f318b03d80cd49269ebf706b607182817d1677c1a923325"
nextcloud="docker.io/library/nextcloud@sha256:5595ae2387a168ecb18f68deb26bd6d18da38e10da689a1b229cc74a231a40cc"

start() { # image, its port, further options
    image="$1"
    inside="$2"
    shift 2
    if ! "$engine" image inspect "$image" > /dev/null 2>&1; then
        echo "The image $image is not on this computer. Get it with: $engine pull $image" >&2
        exit 1
    fi
    "$engine" run --rm -d --name "$name" --pull never -p "127.0.0.1:$port:$inside" "$@" "$image" > /dev/null
}

# Waits until a request is answered with this status.
wait_for() { # path, status, further options for curl
    path="$1"
    status="$2"
    shift 2
    tries=0
    until [ "$(curl -s -o /dev/null -m 5 -w '%{http_code}' -H 'Host: dav.example.org' "$@" "http://127.0.0.1:$port$path")" = "$status" ]; do
        tries=$((tries + 1))
        if [ "$tries" -gt 120 ]; then
            echo "The server did not start:" >&2
            "$engine" logs "$name" 2>&1 | tail -20 >&2
            exit 1
        fi
        sleep 1
    done
}

run() { # which server, user, password
    MY_MAIL_SERVERS=1 MY_MAIL_DAV="$1" MY_MAIL_DAV_PORT="$port" MY_MAIL_DAV_USER="$2" MY_MAIL_DAV_PASSWORD="$3" \
        cargo test -j "${CARGO_BUILD_JOBS:-6}" -p my-mail-dav --test servers -- --ignored --test-threads=1 --nocapture
    "$engine" rm -f "$name" > /dev/null
}

trap '"$engine" rm -f "$name" > /dev/null 2>&1 || true' EXIT INT TERM
for server in ${1:-radicale cyrus nextcloud}; do
    echo "== $server"
    case "$server" in
        radicale)
            start "$radicale" 5232 -v "$here/radicale.conf:/etc/radicale/config:ro,Z" \
                -v "$here/radicale.users:/etc/radicale/users:ro,Z"
            wait_for /.web/ 200
            run radicale ann@example.org made-up
            ;;
        cyrus)
            start "$cyrus" 8080
            signed_in() { wait_for /dav/principals/user/user1/ 207 -u user1:made-up -X PROPFIND -H 'Depth: 0'; }
            signed_in
            # As the image comes, its users are not known by the addresses it gives them, and may not ask who is busy.
            "$engine" exec "$name" sh -c 'sed -i "s/^virtdomains:.*/virtdomains: off/; /^crossdomains:/d" /etc/imapd.conf
                echo "calendar_user_address_set: example.com" >> /etc/imapd.conf
                for process in /proc/[0-9]*; do
                    if [ "$(cat "$process/comm" 2> /dev/null)" = httpd ]; then kill "${process#/proc/}"; fi
                done; true'
            sleep 1
            signed_in
            run cyrus user1 made-up
            ;;
        nextcloud)
            start "$nextcloud" 80 -e SQLITE_DATABASE=made-up -e NEXTCLOUD_ADMIN_USER=ann \
                -e NEXTCLOUD_ADMIN_PASSWORD=made-up-4711 -e NEXTCLOUD_TRUSTED_DOMAINS=dav.example.org \
                -e NC_has_internet_connection=false -e NC_appstoreenabled=false -e NC_updatechecker=false \
                -e NC_mail_smtpmode=null
            wait_for /remote.php/dav/ 401
            # Two people who can invite each other; nothing goes out by mail.
            occ() { "$engine" exec -u www-data -e OC_PASS=made-up-4711 "$name" php occ "$@" > /dev/null; }
            occ user:add --password-from-env ben
            occ user:setting ben settings email ben@example.org
            occ user:setting ann settings email ann@example.org
            MY_MAIL_DAV_OTHER=ben run nextcloud ann made-up-4711
            ;;
        *)
            echo "Unknown server: $server" >&2
            exit 1
            ;;
    esac
done
