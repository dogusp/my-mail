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
#   packaging/check-release-binary.sh --test-build <path to my-mail>
#
# The first form is for what ships. Exit status: 0 the binary is clean; 1 it contains a test hook;
# 2 the binary is missing, empty or not an ELF file, or it could not be read (so a wrong path never
# passes).
#
# The second form is for a test build, and proves that the list below is right: 0 every hook of the
# list is in it, 1 one is missing (it was renamed or removed: correct the list), 2 as above.
#
# CI runs the second form on `target/debug/my-mail` (.github/workflows/ci.yml, "The release-binary guard
# knows every test hook"): the first form refuses a test build for one hook of the list alone, so a renamed
# one would go unnoticed.

set -eu

# Every environment variable that only test builds read. Keep in step with the `test-endpoints`
# code in app/src/lib.rs and crates/auth/src/guard.rs.
# A name that starts with MY_MAIL_TEST_ is refused in a release whether it is listed or not.
FORBIDDEN='MY_MAIL_TEST_IDENTITY_PLATFORM MY_MAIL_TEST_PICTURE_SERVER MY_MAIL_LIVE'

test_build=0
if [ "${1-}" = --test-build ]; then
    test_build=1
    shift
fi
if [ "$#" -ne 1 ]; then
    echo "usage: $0 [--test-build] <path to the my-mail binary>" >&2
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

# Whether the binary contains the text: 0 yes, 1 no. Anything else ends the script.
contains() {
    found=0
    grep -qaF -- "$1" "$binary" || found=$?
    if [ "$found" -gt 1 ]; then
        echo "error: could not read $binary" >&2
        exit 2
    fi
    return "$found"
}

status=0
if [ "$test_build" -eq 1 ]; then
    for hook in $FORBIDDEN; do
        if ! contains "$hook"; then
            echo "error: the test build $binary has no $hook: was it renamed? Correct the list in $0" >&2
            status=1
        fi
    done
    if [ "$status" -eq 0 ]; then
        echo "$binary has every test hook of the list"
    fi
    exit "$status"
fi

for hook in $FORBIDDEN MY_MAIL_TEST_; do
    if contains "$hook"; then
        echo "error: $binary contains the test hook $hook: it was built with test-endpoints" >&2
        status=1
    fi
done
if [ "$status" -eq 0 ]; then
    echo "$binary has no test hooks"
fi
exit "$status"
