#!/bin/bash
# Whether every package has the licence texts that Qt's lists name (packaging/bundle/licences.py), and whether that check
# finds what is wrong. No network, no Qt.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
python3 -I "$root/packaging/bundle/licences.py" --check

work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
mkdir -p "$work/.github" "$work/packaging" "$work/lists"
cp -r "$root/.github/ports" "$work/.github/"
cp -r "$root/packaging/bundle" "$work/packaging/"
bundle=$work/packaging/bundle
licences() { python3 -I "$bundle/licences.py" "$@" 2>&1; }
# It has to stop, and to say this: `stops <words> <arguments>`.
stops() {
  local words=$1 said
  shift
  if said=$(licences "$@"); then echo "error: it does not stop: $*" >&2; exit 1; fi
  [[ $said == *"$words"* ]] || { echo "error: in place of \"$words\" it says: $said" >&2; exit 1; }
}

# A list as Qt's: one licence with a name of its own, one with its text in the list, one for the sources only.
printf '%s\n' 'PackageLicenseConcluded: (MIT AND Zlib) OR LicenseRef-Own' 'PackageLicenseDeclared: NOASSERTION' \
  'LicenseID: LicenseRef-Own' > "$work/lists/part.spdx"
echo 'PackageLicenseConcluded: Beerware' > "$work/lists/part.source.spdx"
stops "noted and not named" macos "$work/lists" "$work/out"
licences --note macos "$work/lists"
licences macos "$work/lists" "$work/out"
[[ $(ls "$work/out") == $'MIT.txt\nZlib.txt' ]] || { echo "error: other texts: $(ls "$work/out")" >&2; exit 1; }

echo 'PackageLicenseConcluded: Beerware' > "$work/lists/another.spdx"
stops "no text for ['Beerware']" macos "$work/lists" "$work/more"
licences --note macos "$work/lists"
stops "Beerware has no text" --check
rm "$work/lists/another.spdx"
licences --note macos "$work/lists"
licences --check > /dev/null
echo text > "$bundle/licences/spdx/Beerware.txt"
stops "Beerware.txt is of no use" --check
rm "$bundle/licences/spdx/Beerware.txt"

# Another Qt.
sed -i 's/^[0-9a-f]\{8\}\(.*mac_x64.*qtsvg\)/00000000\1/' "$work/.github/ports/qt.txt"
stops "macos is built with another Qt" --check
mkdir "$work/empty"
stops "no licence in them" linux "$work/empty" "$work/none"
echo "the check finds what is missing"
