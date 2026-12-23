#!/usr/bin/env bash
# Makes mozilla.pem, who is trusted for mail, from Mozilla's NSS at the commit in SOURCE.
#
#   crates/trust/roots/update.sh            writes the file
#   crates/trust/roots/update.sh --check    fails when the file is not what the commit gives, or the tag is another commit
#   crates/trust/roots/update.sh --newer    fails when Mozilla has released another list since
#
# To renew it: put the newest tag and its commit into SOURCE, run it, and read the diff. Whoever is on this list can
# say who anybody is.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repository=https://github.com/nss-dev/nss
file=lib/ckfw/builtins/certdata.txt

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# make <name> <commit>: writes $work/<name>.pem
make() {
  [[ $1 =~ ^NSS_[0-9_]+_RTM$ && $2 =~ ^[0-9a-f]{40}$ ]] || { echo "no tag and commit: $1 $2" >&2; exit 2; }
  # Git checks what it fetches against the commit's own hash, so the commit pins the contents.
  local source=$work/$1
  git init --quiet "$source"
  git -C "$source" remote add origin "$repository"
  git -C "$source" fetch --quiet --depth 1 --filter=blob:none origin "$2"
  git -C "$source" show "$2:$file" > "$work/$1.txt"
  python3 "$here/make.py" "$work/$1.txt" "$1" > "$work/$1.pem"
}

# commit_of <name>: the commit the tag stands for in Mozilla's repository today
commit_of() {
  # A tag with words of its own has a second line, "^{}", with the commit.
  git ls-remote --tags "$repository" "refs/tags/$1" "refs/tags/$1^{}" | sort -k2 | tail -1 | cut -f1
}

read -r tag commit < "$here/SOURCE"
case ${1:-} in
  --check)
    [[ $(commit_of "$tag") == "$commit" ]] || { echo "$tag is another commit than the one in SOURCE" >&2; exit 1; }
    make "$tag" "$commit"
    diff -u "$here/mozilla.pem" "$work/$tag.pem"
    echo "mozilla.pem is what $tag gives"
    ;;
  --newer)
    # Releases only: betas have other tags.
    name=$(git ls-remote --tags "$repository" 'refs/tags/NSS_*_RTM' | cut -f2 | sort -t_ -k2,2n -k3,3n -k4,4n | tail -1)
    name=${name#refs/tags/}
    newest=$(commit_of "$name")
    make "$name" "$newest"
    # Only the roots count, not the name of the version.
    if ! diff -u <(tail -n +7 "$here/mozilla.pem") <(tail -n +7 "$work/$name.pem"); then
      echo "Mozilla changed its list: put '$name $newest' into SOURCE and run update.sh" >&2
      exit 1
    fi
    echo "$name has the same roots as $tag"
    ;;
  '')
    make "$tag" "$commit"
    cp "$work/$tag.pem" "$here/mozilla.pem"
    echo "mozilla.pem was made from $tag"
    ;;
  *)
    echo "usage: ${0##*/} [--check|--newer]" >&2
    exit 64
    ;;
esac
