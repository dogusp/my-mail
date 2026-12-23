#!/bin/sh
# Starts the program given, without a screen and without a session bus, and closes it as a session does.
# Fails when it does not get ready, says anything Qt would not say on a sound installation, or does not close
# by itself. No account is there, so it asks nobody for anything.
#
#   start.sh <program> [argument...]
set -eu

HOME=$(mktemp -d)
log=$HOME/log
export HOME QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 MY_MAIL_DEBUG=1
export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/my-mail-test-bus
unset XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME
"$@" 2> "$log" &
app=$!
seconds=0
until grep -q 'status shown status="Ready" accounts=0' "$log"; do
    if [ "$seconds" -ge 60 ] || ! kill -0 "$app"; then
        cat "$log" >&2
        echo "error: $1 did not get ready" >&2
        kill -KILL "$app" 2> /dev/null || true
        exit 1
    fi
    sleep 1
    seconds=$((seconds + 1))
done
sleep 1
# An AppImage that unpacks itself waits for the program; one that is mounted becomes it.
program=$app
if [ -n "${APPIMAGE_EXTRACT_AND_RUN:-}" ] && [ "${1%.AppImage}" != "$1" ]; then
    program=$(cut -d ' ' -f 1 "/proc/$app/task/$app/children")
fi
kill -TERM "$program"
status=0
wait "$app" || status=$?
# Our own lines begin with a time and a level. Without a bus my-mail says so once, and that is all.
problems=$(grep -vE '^[0-9]{4}-[0-9T:.-]+Z +(INFO|DEBUG|TRACE) ' "$log" | grep -v 'no D-Bus session bus' || true)
if [ "$status" -ne 0 ] || [ -n "$problems" ] || ! grep -q 'closed cleanly' "$log"; then
    cat "$log" >&2
    echo "error: $1 ended with $status and said: $problems" >&2
    exit 1
fi
test -d "$HOME/.local/share/my-mail"
rm -rf "$HOME"
