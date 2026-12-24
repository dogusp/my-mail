# shellcheck shell=bash
# For the scripts that build on Windows and macOS: sets VERSION (x.y.z, from Cargo.toml), LABEL (the same, and for a build
# between releases also its commit, as in the Linux packages) and SOURCE_DATE_EPOCH, from the commit that is checked out.
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
VERSION=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | tr -d '\r')
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
# In the folder, not with -C: Git for Windows cannot read its path where MSYS2_ARG_CONV_EXCL keeps paths as they are, as it does in
# a script that one of these scripts calls.
there() { (cd "$root" && git "$@"); }
SOURCE_DATE_EPOCH=$(there log -1 --format=%ct)
export SOURCE_DATE_EPOCH
LABEL=$VERSION
if [[ -z $(there tag --points-at HEAD --list "v$VERSION") ]]; then
  LABEL+=-git.$(there rev-parse --short=7 HEAD)
fi
