#!/bin/bash
# Fails when the OpenSSL we ship is not the newest of its series any more, or the series nears its end.
#
#   packaging/openssl/check.sh
#
# It reads the list of tags of OpenSSL's public repository with git, which needs no account and sends nothing of ours.
# Exit status: 0 in order; 1 there is something to do; 2 the list could not be read, so nothing is known.
#
# For its test (test-check.sh) TAGS names a file to read in place of the list, and TODAY a day.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
read -r _ address < <(grep -v '^#' "$here/source.txt")
ours=$(basename "$address" .tar.gz) ours=${ours#openssl-}
series=${ours%.*}
end=$(sed -n 's/^# The series is repaired until .*: \([0-9-]*\)$/\1/p' "$here/source.txt")
[[ $ours =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $end =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || {
  echo "error: source.txt names no version or no end of its series" >&2
  exit 2
}

if [[ -n ${TAGS:-} ]]; then
  list=$(cat "$TAGS")
else
  list=$(GIT_TERMINAL_PROMPT=0 timeout 60 git ls-remote --tags --refs https://github.com/openssl/openssl.git \
    "refs/tags/openssl-$series.*") || list=
fi
# Finished versions only: 3.5.11, not 3.5.0-beta1.
newest=$(sed -nE "s#^.*refs/tags/openssl-(${series//./\\.}\.[0-9]+)\$#\1#p" <<< "$list" | sort -V | tail -1)
# Our own version is on every true list. Without it this is some other answer, and says nothing.
if [[ -z $newest ]] || ! grep -qE "refs/tags/openssl-${ours//./\\.}\$" <<< "$list"; then
  echo "error: OpenSSL's list of versions could not be read" >&2
  exit 2
fi

status=0
if [[ $newest != "$ours" ]]; then
  echo "error: OpenSSL $newest is out, and every package of my-mail carries $ours. Read what it repairs" \
    "(https://openssl-library.org/news/vulnerabilities/), then change packaging/openssl/source.txt (README.md)." >&2
  status=1
fi
# Half a year to move to the next series.
if [[ ${TODAY:-$(date -u +%F)} > $(date -u -d "$end - 6 months" +%F) ]]; then
  echo "error: OpenSSL $series is repaired only until $end. my-mail has to move to a newer series with long support." >&2
  status=1
fi
[[ $status != 0 ]] || echo "OpenSSL $ours is the newest of its series, which is repaired until $end"
exit "$status"
