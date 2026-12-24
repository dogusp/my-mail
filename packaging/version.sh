# shellcheck shell=bash
# For the scripts that build on Windows and macOS: sets VERSION (x.y.z, from Cargo.toml), LABEL (the same, and for a build
# between releases also its commit, as in the Linux packages) and SOURCE_DATE_EPOCH, from the commit that is checked out.
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
VERSION=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | tr -d '\r')
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
SOURCE_DATE_EPOCH=$(git -C "$root" log -1 --format=%ct)
export SOURCE_DATE_EPOCH
LABEL=$VERSION
if [[ -z $(git -C "$root" tag --points-at HEAD --list "v$VERSION") ]]; then
  LABEL+=-git.$(git -C "$root" rev-parse --short=7 HEAD)
fi
