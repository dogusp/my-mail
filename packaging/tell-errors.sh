# Has a script say where and with which code it ends when a command fails: some programs fail without a word. Sourced.
# shellcheck shell=bash
set -E
trap 'code=$?; echo "error: ${BASH_SOURCE[0]:-$0}:$LINENO: \"$BASH_COMMAND\" ended with $code" >&2' ERR
