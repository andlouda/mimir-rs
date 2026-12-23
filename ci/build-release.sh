#!/usr/bin/env bash
# Builds the release programs of exactly one commit and says so beside them:
# target/release/mimir-build.txt holds the commit, the time and the SHA-256
# of both programs. ci/install-local.sh installs nothing else.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/build-release.sh [jobs]
#
# How many jobs: the first argument, else the variable JOBS, else 2.
set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR CDPATH
# The programs have to be where the installer looks for them.
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_TARGET

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/build-release.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

# A plain assignment, so that a git that fails ends the script instead of
# looking like a clean tree.
refuse_dirty() { # <when>
  local changes
  changes="$(git status --porcelain --untracked-files=normal)"
  if [ -n "$changes" ]; then
    echo "ci/build-release.sh: the working tree has changes $1; commit them first:" >&2
    printf '%s\n' "$changes" >&2
    exit 1
  fi
}

stamp=target/release/mimir-build.txt
refuse_dirty "before the build"
commit="$(git rev-parse --verify 'HEAD^{commit}')"
# From here on the programs may be of another commit than the old stamp says.
rm -f -- "$stamp"

nice -n 19 cargo build --release --offline --jobs "$JOBS" -p mimir-ui -p mimir-hook

# What was built has to be what was looked at: nothing changed meanwhile.
refuse_dirty "after the build"
now="$(git rev-parse --verify 'HEAD^{commit}')"
if [ "$now" != "$commit" ]; then
  echo "ci/build-release.sh: the commit changed during the build ($commit, now $now); build again" >&2
  exit 1
fi

sum_of() { # <file>
  local line
  line="$(sha256sum <"$1")"
  printf '%s' "${line%% *}"
}
program="$(sum_of target/release/mimir)"
hook="$(sum_of target/release/mimir-hook)"
built_at="$(date +%s)"
printf 'commit %s\nbuilt_at %s\nmimir %s\nmimir-hook %s\n' \
  "$commit" "$built_at" "$program" "$hook" >"$stamp.new"
mv -f -- "$stamp.new" "$stamp"
echo "build: $commit"
echo "build: mimir      $program"
echo "build: mimir-hook $hook"
