# shellcheck shell=bash
# The --work folder of the packaging scripts, which empty and fill parts of it. Read with `source`.
#
# Only a folder these scripts made is ever used: it holds a marker file. Anything else is refused, so that a
# wrong path (`--work ~`) can never delete someone's own `src` or `packages`.
MARKER=.my-mail-packages

# own_work_folder <path>: prints the absolute path of the folder, or refuses.
own_work_folder() {
  [[ -n ${1:-} ]] || { echo "error: no work folder is named" >&2; return 1; }
  if [[ ! -d $1 || ! -f $1/$MARKER || -L $1/$MARKER ]]; then
    echo "error: $1 is not a work folder of packaging/build-packages.sh (it has no $MARKER)" >&2
    return 1
  fi
  (cd -- "$1" && pwd -P)
}

# make_work_folder <path>: the same, and makes the folder when nothing is there or it is empty.
make_work_folder() {
  [[ -n ${1:-} ]] || { echo "error: no work folder is named" >&2; return 1; }
  if [[ ! -e $1 && ! -L $1 ]]; then mkdir -p -- "$1" || return; fi
  if [[ -d $1 && -z $(ls -A -- "$1") ]]; then
    echo "Made and emptied by my-mail's packaging/build-packages.sh. May be deleted at any time." > "$1/$MARKER" || return
  fi
  own_work_folder "$1"
}
