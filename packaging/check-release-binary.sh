#!/bin/sh
# Refuses a program of a package that carries a test-only hook (docs/DEVELOPMENT.md, "The release
# binary has no test hooks"), and one with the wrong OpenSSL: my-mail-seal has our own (packaging/openssl),
# and no other program has any.
#
# Test builds of the app (anything built with the `test-endpoints` feature, which the app's
# dev-dependencies turn on: `cargo test`, `cargo build --all-targets`) read test-only settings from
# the environment, such as a sign-in address. A shipped binary must never contain them. The
# Flatpak manifest runs this on the binary it is about to install, and CI runs it again on the
# binary inside the bundle that a release ships.
#
#   packaging/check-release-binary.sh <path to my-mail, my-mail-seal or my-mail-pst>...
#   packaging/check-release-binary.sh --test-build <path to my-mail>
#
# The first form is for what ships, and goes by the name of the file. Exit status: 0 every one is clean; 1 one
# contains a test hook or the wrong OpenSSL; 2 one is missing, empty or no program of Linux (ELF), Windows (PE) or macOS
# (Mach-O, for one processor or for several), or it could not be read (so a wrong path never passes).
#
# The second form is for a test build, and proves that the list below is right: 0 every hook of the
# list is in it, 1 one is missing (it was renamed or removed: correct the list), 2 as above.
#
# CI runs the second form on `target/debug/my-mail` (.github/workflows/ci.yml, "The release-binary guard
# knows every test hook"): the first form refuses a test build for one hook of the list alone, so a renamed
# one would go unnoticed.

set -eu

# Every environment variable that only test builds read. Keep in step with the `test-endpoints`
# code in app/src/lib.rs, app/src/system.rs and crates/auth/src/guard.rs.
# A name that starts with MY_MAIL_TEST_ is refused in a release whether it is listed or not.
FORBIDDEN='MY_MAIL_TEST_IDENTITY_PLATFORM MY_MAIL_TEST_PICTURE_SERVER MY_MAIL_TEST_GOOGLE MY_MAIL_TEST_DAV MY_MAIL_TEST_SYSTEM MY_MAIL_LIVE'

test_build=0
if [ "${1-}" = --test-build ]; then
    test_build=1
    shift
fi
if [ "$#" -eq 0 ] || { [ "$test_build" -eq 1 ] && [ "$#" -ne 1 ]; }; then
    echo "usage: $0 <path to a program of the package>...
       $0 --test-build <path to the my-mail binary>" >&2
    exit 2
fi
source=$(dirname "$0")/openssl/source.txt
openssl=$(sed -n 's|^[^#].*/openssl-\([0-9.]*\)\.tar\.gz$|\1|p' "$source")
if [ -z "$openssl" ]; then
    echo "error: $source names no OpenSSL" >&2
    exit 2
fi

for binary; do
    if [ ! -f "$binary" ] || [ ! -s "$binary" ]; then
        echo "error: $binary is missing or empty" >&2
        exit 2
    fi
    case $(head -c 4 "$binary" | od -An -tx1 | tr -d ' \n') in
        7f454c46 | 4d5a* | cffaedfe | cafebabe) ;;
        *)
            echo "error: $binary is no program" >&2
            exit 2
            ;;
    esac
done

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
    binary=$1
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

for binary; do
    clean=1
    for hook in $FORBIDDEN MY_MAIL_TEST_; do
        if contains "$hook"; then
            echo "error: $binary contains the test hook $hook: it was built with test-endpoints" >&2
            clean=0
        fi
    done
    # OpenSSL has providers since version 3, which name themselves; aws-lc, in my-mail, has none. Its whole name with the
    # version and the date is not linked in when nothing asks for it, but the providers have the version by itself.
    has=0
    ! contains "OpenSSL Base Provider" || has=1
    case ${binary##*/} in
        my-mail-seal | my-mail-seal.exe)
            if [ "$has" -eq 0 ] || ! contains "$openssl"; then
                echo "error: $binary does not contain OpenSSL $openssl (packaging/openssl/README.md)" >&2
                clean=0
            fi
            ;;
        *)
            if [ "$has" -eq 1 ]; then
                echo "error: $binary contains OpenSSL, which belongs into my-mail-seal alone (packaging/openssl/README.md)" >&2
                clean=0
            fi
            ;;
    esac
    if [ "$clean" -eq 1 ]; then
        echo "$binary has no test hooks"
    else
        status=1
    fi
done
exit "$status"
