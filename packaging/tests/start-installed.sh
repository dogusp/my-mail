#!/bin/bash
# Starts an installed my-mail on the real desktop of Windows or macOS and closes it as the system does. The counterpart
# of start.sh, for the two systems whose folders cannot be somewhere else.
#
#   start-installed.sh <program> <folder for the log and the picture>
#
# Fails when it does not get ready, says anything unusual, or does not close by itself. No account is there.
set -euo pipefail

program=$1 kept=$2
[[ ${MY_MAIL_THROWAWAY_MACHINE:-} == yes ]] || { echo "error: only on a machine that is thrown away" >&2; exit 2; }
log=$kept/start.log
QT_FORCE_STDERR_LOGGING=1 MY_MAIL_DEBUG=1 "$program" 2> "$log" &
app=$!
fail() { cat "$log" >&2; echo "error: $1" >&2; kill -KILL "$app" 2> /dev/null || true; exit 1; }
seconds=0
until grep -q 'status shown status="Ready" accounts=0' "$log"; do
  if ((seconds++ >= 120)) || ! kill -0 "$app" 2> /dev/null; then fail "it did not get ready"; fi
  sleep 1
done
sleep 2
if [[ $OSTYPE == darwin* ]]; then
  screencapture -x "$kept/start.png"
  kill -TERM "$app"
else
  # Without /f it asks the window to close. Git's bash would take the option for a path.
  MSYS2_ARG_CONV_EXCL='*' taskkill.exe /im my-mail.exe
fi
status=0
wait "$app" || status=$?
# Our own lines begin with a time and a level.
problems=$(tr -d '\r' < "$log" | grep -vE '^[0-9]{4}-[0-9T:.-]+Z +(INFO|DEBUG|TRACE) ' || true)
[[ $status == 0 ]] || fail "it ended with $status"
grep -q 'closed cleanly' "$log" || fail "it did not close cleanly"
[[ -z $problems ]] || fail "it said: $problems"
