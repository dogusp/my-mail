#!/bin/sh
# Refuses a my-mail binary that carries a test-only hook (docs/DEVELOPMENT.md, "The release
# binary has no test hooks").
#
# Test builds of the app (anything built with the `test-endpoints` feature, which the app's
# dev-dependencies turn on: `cargo test`, `cargo build --all-targets`) read test-only settings from
# the environment, such as a sign-in address. A shipped binary must never contain them. The
# Flatpak manifest runs this on the binary it is about to install, and CI runs it again on the
# binary inside the bundle that a release ships.
#
#   packaging/check-release-binary.sh <path to my-mail>
#
# Exit status: 0 the binary is clean; 1 it contains a test hook; 2 the binary is missing, empty or
# not an ELF file, or it could not be read (so a wrong path never passes).
#
# CI also runs this on a test build and expects 1, so renaming a hook without updating the list
# below turns CI red instead of silently passing every binary.

set -eu

# Every environment variable that only test builds read. Keep in step with the `test-endpoints`
# code in app/src/lib.rs and crates/auth/src/guard.rs.
FORBIDDEN='MY_MAIL_TEST_IDENTITY_PLATFORM MY_MAIL_TEST_PICTURE_SERVER MY_MAIL_LIVE'

if [ "$#" -ne 1 ]; then
    echo "usage: $0 <path to the my-mail binary>" >&2
    exit 2
fi
binary=$1

if [ ! -f "$binary" ] || [ ! -s "$binary" ]; then
    echo "error: $binary is missing or empty" >&2
    exit 2
fi
if [ "$(head -c 4 "$binary" | od -An -c | tr -d ' ')" != '177ELF' ]; then
    echo "error: $binary is not an ELF binary" >&2
    exit 2
fi

status=0
for hook in $FORBIDDEN; do
    found=0
    grep -qaF -- "$hook" "$binary" || found=$?
    case $found in
        0)
            echo "error: $binary contains the test hook $hook: it was built with test-endpoints" >&2
            status=1
            ;;
        1) ;;
        *)
            echo "error: could not read $binary" >&2
            exit 2
            ;;
    esac
done

if [ "$status" -eq 0 ]; then
    echo "$binary has no test hooks"
fi
exit "$status"
