#!/usr/bin/env bash
# Makes thunderbird.rs from Thunderbird's database at the commit in COMMIT.
#
#   crates/discover/table/update.sh            writes the file
#   crates/discover/table/update.sh --check    fails when the file is not what the commit gives
#
# To renew the table: put a newer commit into COMMIT, run it, and read the diff like any change to
# where people's passwords go.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
commit=$(<"$here/COMMIT")
[[ $commit =~ ^[0-9a-f]{40}$ ]] || { echo "COMMIT holds no commit" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Git checks what it fetches against the commit's own hash, so the commit pins the contents.
git init --quiet "$work/source"
git -C "$work/source" fetch --quiet --depth 1 https://github.com/thunderbird/autoconfig "$commit"
git -C "$work/source" -c core.symlinks=false checkout --quiet FETCH_HEAD
[[ $(git -C "$work/source" rev-parse HEAD) == "$commit" ]]

cd "$here/../../.."
cargo run --quiet --locked -p my-mail-discover --features table-tool --example table -- \
    "$work/source" "$commit" > "$work/thunderbird.rs"

if [[ ${1:-} == --check ]]; then
    diff -u "$here/thunderbird.rs" "$work/thunderbird.rs" && echo "thunderbird.rs is what $commit gives"
else
    cp "$work/thunderbird.rs" "$here/thunderbird.rs"
    echo "thunderbird.rs was made from $commit"
fi
