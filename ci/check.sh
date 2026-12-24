#!/bin/bash -p
# The checks that must pass before every commit, run directly on this
# machine: format, clippy and all tests. Stops at the first step that fails.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/check.sh [jobs]
#
# How many jobs: the first argument, else the variable JOBS, else 2. Two is
# what the development machine takes while somebody works on it (CLAUDE.md,
# "Last auf dem Pi"). Both ways of saying it count, so that a caller who
# sets the variable does not get another number than the one they asked
# for: for a day `JOBS=2 ci/check.sh` ran with three.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"
# What the user has in PATH comes after the system and after cargo: some
# tests look for programs there, and none of them may stand in for git, awk
# or cargo.
export PATH="$SYSTEM_PATH:/usr/sbin:/sbin:$CARGO_PLACE/bin${CALLER_PATH:+:$CALLER_PATH}"
# What would have cargo build or test something else than what lies here.
# RUSTUP_HOME and CARGO_HOME say where the user's Rust is and stay.
for name in "${!GIT_@}" "${!CARGO_@}" "${!RUST@}"; do
  case "$name" in
    GIT_ALSO | CARGO_PLACE | CARGO_HOME | RUSTUP_HOME) ;;
    *) unset -v "$name" ;;
  esac
done
cargo="$(cargo_program)"

JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/check.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac

# Before anything is built: what no build has used for days goes, and a
# debug directory above its limit is built anew (ci/tidy-target.sh).
ci/tidy-target.sh

# Which tree this run checks. Asked again at the end: only a tree that did
# not change meanwhile was checked. Empty where git cannot say.
tree_before="$(ci/tree-hash.sh || true)"

# A test that needs one of these passes without having run where it is not
# installed: said here, because the test itself cannot say it. Such a check
# is `partial`, and its commit is not installed.
extent=whole
for program in tmux git ssh ssh-add ssh-keygen sshd python3 perl script flock timeout; do
  if ! command -v "$program" >/dev/null 2>&1; then
    echo "check: $program is not installed; the tests that need it do not run"
    extent=partial
  fi
done

"$cargo" fmt --all --check
nice -n 10 "$cargo" clippy --workspace --all-targets --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure: a failed test,
# and a test program that ended without saying so (a signal, an allocation
# that failed, a stack overflow), which names no test. The whole output stays
# in target/check-tests.log for a closer look.
nice -n 10 "$cargo" test --workspace --jobs "$JOBS" --no-fail-fast 2>&1 \
  | tee target/check-tests.log \
  | awk '
      /^test result:/ { passed += $4; failed += $6; ignored += $8 }
      /^test .* FAILED$/ || /panicked at/ || /^error/ { print }
      /did not exit successfully|didn.t exit successfully|signal: [0-9]|memory allocation of|stack overflow|fatal runtime error/ { print }
      /^running [0-9]+ tests?$/ { started += 1 }
      /^test result:/ { ended += 1 }
      END {
        printf "tests: %d passed, %d failed, %d ignored", passed, failed, ignored
        # A program that crashed gave no result: its tests are in none of
        # the three numbers.
        if (started != ended) printf ", and %d test programs ended without a result", started - ended
        printf "\n"
        exit failed > 0 || started != ended
      }'

# The stamp: this tree passed. ci/install-local.sh installs only a commit
# whose tree is among the last twenty and was checked whole; a check that ran
# before the commit counts for it, because the tree is the same.
tree_after="$(ci/tree-hash.sh || true)"
if [ -n "$tree_before" ] && [ "$tree_before" = "$tree_after" ]; then
  {
    if [ -f target/check-ok ]; then tail -n 19 target/check-ok; fi
    printf '%s %s %s\n' "$tree_after" "$(date +%s)" "$extent"
  } >target/check-ok.new
  mv -f target/check-ok.new target/check-ok
  if [ "$extent" = partial ]; then
    echo "check: some tests did not run; ci/install-local.sh does not take this check"
  fi
elif [ -z "$tree_before" ]; then
  echo "check: ci/tree-hash.sh cannot say which files these are; it counts for no commit (target/check-ok)"
else
  echo "check: the files changed during the check; it counts for no commit (target/check-ok)"
fi
echo "check: ok"
