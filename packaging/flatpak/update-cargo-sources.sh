#!/usr/bin/env bash
# Regenerates packaging/flatpak/cargo-sources.json from Cargo.lock.
#
# The Flatpak builds offline: every crate it compiles is listed in cargo-sources.json with its
# checksum, and flatpak-builder downloads them before the build starts. Run this after every change
# to Cargo.lock and commit the result with it.
#
#   packaging/flatpak/update-cargo-sources.sh           rewrite cargo-sources.json
#   packaging/flatpak/update-cargo-sources.sh --check   fail if it is out of date (CI does this)
#
# Needs python3 (with venv) and curl. It uses flatpak-cargo-generator from flatpak-builder-tools,
# pinned to one commit and checked against its SHA-256, in a throwaway virtual environment whose
# packages come only from cargo-generator-requirements.txt: every package, dependencies included,
# pinned with its hashes. Once they are installed, the generator runs with the network cut off:
# Cargo.lock carries the checksum of every crate, so nothing needs fetching (and deny.toml allows
# no git dependency, the one case the generator would download).

set -euo pipefail

readonly GENERATOR_COMMIT=9d86d336a39b9af38b86f114b6ce5820fe260f91
readonly GENERATOR_SHA256=0a2db6be87d75910facef28ab46d4d6460802e8419ab850d0caa6a364d26b380
readonly GENERATOR_URL="https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/${GENERATOR_COMMIT}/cargo/flatpak-cargo-generator.py"

check=false
case "${1-}" in
    "") ;;
    --check) check=true ;;
    *)
        echo "usage: $0 [--check]" >&2
        exit 64
        ;;
esac

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
output="$here/cargo-sources.json"
requirements="$here/cargo-generator-requirements.txt"

if grep -q '^source = "git+' "$root/Cargo.lock"; then
    echo "Cargo.lock has a git dependency; the Flatpak build allows crates.io only (deny.toml)." >&2
    exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl --proto '=https' --tlsv1.2 -fsSL -o "$work/flatpak-cargo-generator.py" "$GENERATOR_URL"
echo "$GENERATOR_SHA256  $work/flatpak-cargo-generator.py" | sha256sum --check --quiet

python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install --quiet --disable-pip-version-check --no-input \
    --require-hashes --no-deps --only-binary=:all: -r "$requirements"

# The generator, offline: an audit hook refuses every name lookup and every connection the process
# tries, so a generator that wanted to download something fails instead of reaching the network.
"$work/venv/bin/python" -I - "$work/flatpak-cargo-generator.py" "$root/Cargo.lock" \
    -o "$work/cargo-sources.json" <<'PYTHON'
import runpy
import sys

def offline(event, args):
    if event in {"socket.getaddrinfo", "socket.gethostbyname", "socket.connect"}:
        raise RuntimeError(f"no network while generating cargo-sources.json ({event})")

sys.addaudithook(offline)
generator = sys.argv[1]
sys.argv = sys.argv[1:]
runpy.run_path(generator, run_name="__main__")
PYTHON

if $check; then
    if ! diff -u "$output" "$work/cargo-sources.json" >"$work/diff"; then
        head -n 40 "$work/diff" >&2
        echo >&2
        echo "packaging/flatpak/cargo-sources.json does not match Cargo.lock." >&2
        echo "Run packaging/flatpak/update-cargo-sources.sh and commit the result." >&2
        exit 1
    fi
    echo "cargo-sources.json matches Cargo.lock."
else
    mv "$work/cargo-sources.json" "$output"
    echo "Wrote $output"
fi
