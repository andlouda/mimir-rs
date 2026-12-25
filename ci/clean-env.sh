# shellcheck shell=bash
# Read by the scripts whose word the installation relies on (tree-hash.sh,
# check.sh, build-release.sh, install-local.sh), before they do anything
# else. Not a program of its own.
#
# What these scripts find out must not depend on the environment they are
# started in (finding R15 of the seventh review): the directory the
# installer writes to is the first one in PATH on Debian, and a program
# called `git` or `sha256sum` in it could call any tree clean and any file
# right. So:
#   - the scripts start with `bash -p`, which takes no function and no
#     BASH_ENV from the environment;
#   - the programs of the system come first in PATH, whatever it was;
#   - git and cargo get an environment that is made up here, not one that is
#     cleaned: what nobody thought of does not get through either.
#
# Not covered: what already changes bash itself (LD_PRELOAD), and somebody
# who may write to this checkout. He is the user.

ROOT="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd -P)"
readonly ROOT
# What the caller had, for whoever needs to say something about it.
# shellcheck disable=SC2034
readonly CALLER_PATH="${PATH:-}"
readonly SYSTEM_PATH=/usr/bin:/bin
export PATH="$SYSTEM_PATH"
unset CDPATH GLOBIGNORE

# grep, for a question whose "no" lets something pass: 0 if a line was
# found, 1 if none was. Any other status means that grep did not read what it
# was to look at (no such file, no permission), and that is no "no": it ends
# the script (finding L1 of the review of 25 December 2026). Not inside a
# pipe, where only that part of it would end.
found_in() { # <words of grep...>
  local status=0
  LC_ALL=C grep "$@" || status=$?
  if [ "$status" -gt 1 ]; then
    printf '%s: grep ended with %s, so what it was to look for is not known\n' "$0" "$status" >&2
    exit 2
  fi
  return "$status"
}

# More variables for git, for a caller that works on an index of its own.
GIT_ALSO=()

# git on this checkout. What the user's or the system's settings say does
# not count, nor does what the settings of this repository could use to
# show another state than the one on the disk.
git_here() { # <words of git...>
  /usr/bin/env -i PATH="$SYSTEM_PATH" HOME=/nonexistent LC_ALL=C \
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_ATTR_NOSYSTEM=1 \
    GIT_NO_REPLACE_OBJECTS=1 GIT_TERMINAL_PROMPT=0 \
    "${GIT_ALSO[@]}" \
    git -C "$ROOT" \
    -c core.fsmonitor=false -c core.hooksPath=/dev/null \
    -c core.excludesFile=/dev/null -c core.attributesFile=/dev/null \
    -c core.sparseCheckout=false -c core.untrackedCache=false \
    -c core.fileMode=true -c core.symlinks=true -c core.ignoreCase=false \
    -c core.autocrlf=false \
    "$@"
}

# Where the user's Rust is. The programs there are called by their path;
# the directory comes last in PATH, for what cargo itself looks for.
# shellcheck disable=SC2034
readonly CARGO_PLACE="${CARGO_HOME:-${HOME:-}/.cargo}"

cargo_program() {
  if [ -x "$CARGO_PLACE/bin/cargo" ]; then
    printf '%s' "$CARGO_PLACE/bin/cargo"
  else
    printf '%s' /usr/bin/cargo
  fi
}
