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
for program in tmux git ssh ssh-add ssh-keygen sshd python3 perl script flock timeout dbus-daemon; do
  if ! command -v "$program" >/dev/null 2>&1; then
    echo "check: $program is not installed; the tests that need it do not run"
    extent=partial
  fi
done

# A test that checked nothing because something is missing says so in this
# file (crates/mimir-core/tests/support/secret_service.rs), and the summary
# below counts and names what is in it: a test that passes prints nothing
# that reaches this output. Where dbus-daemon is installed, a test of the
# keyring client that skips anyway is a failure.
MIMIR_SKIPS="$PWD/target/check-skips.log"
export MIMIR_SKIPS
mkdir -p target
: >"$MIMIR_SKIPS"
if command -v dbus-daemon >/dev/null 2>&1; then
  export MIMIR_REQUIRE_DBUS=1
fi

# The test programs of mimir-core that are empty without the feature
# `system-keyring`, or that hold more with it.
KEYRING_TESTS=(--test keyring_system --test keyring_lists --test keyring_owner
  --test keyring_real --test session_bus)

# What the program is built from: THIRD-PARTY.md has to fit Cargo.lock, and
# no package may be taken under a licence that ci/licences-allowed.txt does
# not name. Offline, and before anything is built: a new dependency with a
# new licence is a decision, and this is where it is asked for. A package of
# the build that is not fetched fails here too; the check says how to fetch.
ci/third-party.sh --check

"$cargo" fmt --all --check
nice -n 10 "$cargo" clippy --workspace --all-targets --jobs "$JOBS" -- -D warnings
# What is behind the feature `system-keyring` is off by default and would be
# compiled by nobody above: once more with it, for the program and for the
# core with its tests. The features of the workspace stay as they are, so
# that nothing else is built a second time.
KEYRING=(--workspace --features mimir-ui/system-keyring)
nice -n 10 "$cargo" clippy "${KEYRING[@]}" --lib --bins --jobs "$JOBS" -- -D warnings
nice -n 10 "$cargo" clippy "${KEYRING[@]}" "${KEYRING_TESTS[@]}" --jobs "$JOBS" -- -D warnings
# And once without the features that are on by default: a program without
# the hardware key (`hardware-key`, finding S5 of the supply-chain audit)
# has to build, with nothing of the library for such keys named outside the
# feature. Compiled and linted, not tested once more: without the feature
# there is one module less and no other code.
nice -n 10 "$cargo" clippy --workspace --no-default-features --lib --bins --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure: a failed test,
# and a test program that ended without saying so (a signal, an allocation
# that failed, a stack overflow), which names no test. The whole output stays
# in target/check-tests.log for a closer look.
# The second and third run are the tests of the system keyring, with its
# feature: its test programs, and its tests inside the core. A run that
# fails does not keep the others from running; what failed is counted from
# what all of them print, and a run that did not even build prints an error
# and no result, which `built` tells.
{
  built=0
  nice -n 10 "$cargo" test --workspace --jobs "$JOBS" --no-fail-fast 2>&1 || built=$?
  nice -n 10 "$cargo" test "${KEYRING[@]}" "${KEYRING_TESTS[@]}" \
    --jobs "$JOBS" --no-fail-fast 2>&1 || built=$?
  nice -n 10 "$cargo" test "${KEYRING[@]}" --lib \
    --jobs "$JOBS" --no-fail-fast -- keyring lineage 2>&1 || built=$?
  exit "$built"
} \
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

# What passed without having checked anything, by its own word.
if [ -s "$MIMIR_SKIPS" ]; then
  echo "tests: $(wc -l <"$MIMIR_SKIPS") skipped, counted as passed above:"
  sort "$MIMIR_SKIPS" | uniq -c
fi

# Once more, now that cargo has fetched what it built: a package that was
# new and not fetched yet when the check began must not get a stamp with a
# licence nobody looked at (RC-3 of the review of ci/third-party.sh).
ci/third-party.sh --check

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
