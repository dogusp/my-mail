#!/bin/bash
# Installs, starts, reads mail with, updates and removes my-mail on Windows, in Git's bash.
#
#   packaging/windows/test.sh <folder of build.sh, with its tests> <folder for logs and pictures>
#
# It uses the user's own folders, registry and Credential Manager and deletes what my-mail has there, so it runs only on a
# machine that is thrown away afterwards, with MY_MAIL_THROWAWAY_MACHINE=yes. It refuses one where my-mail is already.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/tell-errors.sh
source "$here/../tell-errors.sh"
[[ ${MY_MAIL_THROWAWAY_MACHINE:-} == yes ]] || { echo "error: see the top of $0" >&2; exit 2; }
packages=$(cd "$1" && pwd)
mkdir -p "$2"
kept=$(cd "$2" && pwd)
setup=$(echo "$packages"/my-mail-*-setup.exe)
local=$(cygpath -u "${LOCALAPPDATA:?}")
place=$local/Programs/my-mail
data=$local/my-mail
say() { printf '\n== %s\n' "$*"; }
export MSYS2_ARG_CONV_EXCL='*'

registered() { reg.exe query "HKCU\\Software\\$1" > /dev/null 2>&1; }
secrets() { cmdkey.exe /list | grep -c 'io.github.dogusp.my-mail/' || true; }
install() {
  "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/LOG=$(cygpath -w "$kept/install-$1.log")"
  [[ -x $place/my-mail.exe ]]
}
# Somebody else's files, with names like ours, in a folder: `foreign <folder>`; and whether each is as it was.
others=(resources/theirs.pak plugins/platforms/theirs.dll qml/theirs.qml licences/theirs.txt translations/theirs.pak Qt6Theirs.dll)
foreign() {
  for one in "${others[@]}"; do
    mkdir -p "$(dirname "$1/$one")"
    echo "theirs: $one" > "$1/$one"
  done
}
still_there() {
  for one in "${others[@]}"; do
    [[ $(cat "$1/$one") == "theirs: $one" ]] || { echo "error: $1/$one is gone" >&2; exit 1; }
  done
}
# The uninstaller goes on in a copy of itself: it is over when that has deleted the one here, its last file.
remove() {
  "$place/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/LOG=$(cygpath -w "$kept/remove-$1.log")" "${@:2}"
  for _ in $(seq 60); do
    [[ -e $place/unins000.exe ]] || break
    sleep 1
  done
  sleep 2
  if [[ -e $place/unins000.exe ]]; then
    echo "error: my-mail is still there" >&2
    return 1
  fi
}
# Nothing of ours is left in its folder, and nothing else was there.
all_gone() {
  [[ ! -e $place ]] || { find "$place" >&2; echo "error: this was left behind" >&2; exit 1; }
}

[[ ! -e $data && ! -e $place ]] || { echo "error: my-mail is here already" >&2; exit 1; }
(cd "$packages" && tr -d '\r' < SHA256SUMS | sha256sum --check)

say "refuses a folder with other files, whatever their names"
elsewhere=$local/Programs/my-mail-test-elsewhere
foreign "$elsewhere"
echo theirs > "$elsewhere/Qt6Core.dll"
echo theirs > "$elsewhere/my-mail.files"
find "$elsewhere" -type f -exec sha256sum {} + | sort > "$kept/before.txt"
refused() {
  if "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/DIR=$(cygpath -w "$1")" "/LOG=$(cygpath -w "$kept/refused.log")"; then
    echo "error: it was installed into $1" >&2
    exit 1
  fi
}
refused "$elsewhere"
find "$elsewhere" -type f -exec sha256sum {} + | sort | diff "$kept/before.txt" -
refused "$data"
[[ ! -e $data ]]
if registered 'Microsoft\Windows\CurrentVersion\Uninstall\io.github.dogusp.my-mail_is1'; then
  echo "error: Windows thinks it is installed" >&2
  exit 1
fi

say "installs, for this user"
install first
for key in 'Classes\my-mail.Url.mailto\shell\open\command' 'my-mail\Capabilities\UrlAssociations' \
  'Classes\my-mail.File.eml\shell\open\command' 'my-mail\Capabilities\FileAssociations' \
  'Classes\AppUserModelId\io.github.dogusp.my-mail'; do
  registered "$key" || { echo "error: no $key" >&2; exit 1; }
done
reg.exe query 'HKCU\Software\RegisteredApplications' /v my-mail
reg.exe query 'HKCU\Software\Classes\.eml\OpenWithProgids' /v my-mail.File.eml
test -s "$(cygpath -u "$APPDATA")/Microsoft/Windows/Start Menu/Programs/my-mail.lnk"
if reg.exe query 'HKLM\Software\my-mail' > /dev/null 2>&1; then
  echo "error: it wrote to the whole machine" >&2
  exit 1
fi
"$here/../check-release-binary.sh" "$place"/my-mail{,-pst,-seal}.exe

# Nothing of the machine that built it, Qt least of all.
system=$(cygpath -u "$SYSTEMROOT")
export PATH=/usr/bin:$system/System32:$system:$system/System32/WindowsPowerShell/v1.0
unset QT QMAKE

say "starts and closes"
version=$("$place/my-mail.exe" --version | tr -d '\r')
echo "$version"
[[ $version == my-mail\ * ]]
"$here/../tests/start-installed.sh" "$place/my-mail.exe" "$kept"
test -d "$data"

say "the two programs without rights are found beside my-mail, are locked in and work"
for one in pst seal; do
  cp "$packages/tests/${one}_installed.exe" "$place/"
  "$place/${one}_installed.exe"
  rm "${place:?}/${one:?}_installed.exe"
done

say "signs in, reads a formatted message and closes, with the package's Qt"
# The test build takes the program's place; it signs in at the stand-in for Microsoft. It starts with nothing, so what the
# start above made goes: at the top this script saw that there was nothing before.
rm -r "${local:?}/my-mail"
mv "$place/my-mail.exe" "$packages/shipped.exe"
cp "$packages/tests/my-mail.exe" "$packages/tests/tour.exe" "$place/"
MY_MAIL_TOUR_PROGRAM=$(cygpath -w "$place/my-mail.exe") MY_MAIL_TOUR_FOLDER=$(cygpath -w "$kept") \
  "$place/tour.exe" --nocapture
rm "${place:?}/tour.exe"
mv "$packages/shipped.exe" "$place/my-mail.exe"
test -s "$data/mail.db"
[[ $(secrets) != 0 ]] || { echo "error: the sign-in is not in the Credential Manager" >&2; exit 1; }

say "is installed again over itself: the mail stays, other files too, and what only the old one had goes"
foreign "$place"
mkdir -p "$place/plugins/old"
echo old | tee "$place/plugins/old/one.dll" > "$place/old.dll"
printf 'old.dll\nplugins\\old\\one.dll\n..\\outside.txt\n' >> "$place/my-mail.files"
echo theirs > "$local/Programs/outside.txt"
install again
test -s "$data/mail.db"
still_there "$place"
[[ ! -e $place/old.dll && ! -e $place/plugins/old ]] || { echo "error: old files are left" >&2; exit 1; }
[[ $(cat "$local/Programs/outside.txt") == theirs ]]
rm "${local:?}/Programs/outside.txt"
test -s "$place/plugins/platforms/qwindows.dll"

say "is mended by installing it again when its list and a library are gone, and nothing unknown is deleted"
rm "${place:?}/my-mail.files" "${place:?}/Qt6Core.dll"
echo unknown > "$place/unknown.dll"
install mended
test -s "$place/my-mail.files"
test -s "$place/Qt6Core.dll"
still_there "$place"
[[ $(cat "$place/unknown.dll") == unknown ]]
rm "${place:?}/unknown.dll"
[[ $("$place/my-mail.exe" --version | tr -d '\r') == "$version" ]]

say "refuses its own old folder when only the registry still says that it is"
mkdir "$kept/away"
mv "$place/my-mail.files" "$place/my-mail.exe" "$kept/away/"
echo theirs > "$place/my-mail.exe"
refused "$place"
[[ $(cat "$place/my-mail.exe") == theirs ]]
still_there "$place"
mv "$kept/away/my-mail.exe" "$kept/away/my-mail.files" "$place/"

say "touches nothing while my-mail runs"
"$place/my-mail.exe" 2> "$kept/runs.log" &
running=$!
for _ in $(seq 60); do
  grep -q 'window created' "$kept/runs.log" && break
  sleep 1
done
before=$(secrets)
code=0
"$place/my-mail.exe" --remove-everything 2> "$kept/refused-while-running.log" || code=$?
taskkill.exe /im my-mail.exe
wait "$running"
[[ $code == 4 ]] || { echo "error: it ended with $code" >&2; exit 1; }
test -s "$data/mail.db"
[[ $(secrets) == "$before" ]]

say "is removed, and the mail and other files stay"
remove first
still_there "$place"
left=$(find "$place" -type f | wc -l)
[[ $left == "${#others[@]}" ]] || { find "$place" -type f >&2; echo "error: files of ours are left" >&2; exit 1; }
refused "$place"
still_there "$place"
rm -r "${local:?}/Programs/my-mail"
test -s "$data/mail.db"
[[ $(secrets) != 0 ]] || { echo "error: the sign-in is gone" >&2; exit 1; }
for key in 'Classes\my-mail.Url.mailto' 'Classes\my-mail.File.eml' 'my-mail' 'Classes\AppUserModelId\io.github.dogusp.my-mail'; do
  if registered "$key"; then echo "error: $key is left" >&2; exit 1; fi
done

say "is removed with the mail, when that is asked for"
install third
echo theirs > "$data/theirs.txt"
remove all /REMOVEMAIL
all_gone
[[ $(find "$data" -type f) == "$data/theirs.txt" ]] || { find "$data" >&2; echo "error: mail is left" >&2; exit 1; }

say "is removed with the mail, and nothing else was there"
install fourth
"$here/../tests/start-installed.sh" "$place/my-mail.exe" "$kept"
rm "${data:?}/theirs.txt"
remove everything /REMOVEMAIL
all_gone
[[ ! -e $data ]] || { echo "error: $data is left" >&2; exit 1; }
[[ $(secrets) == 0 ]] || { echo "error: a sign-in is left" >&2; exit 1; }
echo "nothing is left"
