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

# The test mode (docs/SPEC.md, "Testmodus") is a feature the release build
# never has. Nearly every test of the window and every test of the whole
# program drives it through the test interface, so the checks build and
# test WITH it; what ships is compiled and looked at once more WITHOUT it.
TESTED=(--workspace --features mimir-ui/test-mode)
# What every program built with test mode holds and no other
# (crates/mimir-ui/src/test_mode.rs, MARK; ci/build-release.sh looks for it).
TEST_MODE_MARK='mimir-test-interface-is-in-this-program'

"$cargo" fmt --all --check
nice -n 10 "$cargo" clippy "${TESTED[@]}" --all-targets --jobs "$JOBS" -- -D warnings
# The program as it is released: the default features, without test mode.
# Its library and programs alone; most tests need the test interface.
nice -n 10 "$cargo" clippy --workspace --lib --bins --jobs "$JOBS" -- -D warnings
# What is behind the feature `system-keyring` is off by default and would be
# compiled by nobody above: once more with it, for the program and for the
# core with its tests. The features of the workspace stay as they are, so
# that nothing else is built a second time.
KEYRING=(--workspace --features mimir-ui/system-keyring)
nice -n 10 "$cargo" clippy "${KEYRING[@]}" --lib --bins --jobs "$JOBS" -- -D warnings
nice -n 10 "$cargo" clippy "${KEYRING[@]}" "${KEYRING_TESTS[@]}" --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure: a failed test,
# and a test program that ended without saying so (a signal, an allocation
# that failed, a stack overflow), which names no test. The whole output stays
# in target/check-tests.log for a closer look.
# The second and third run are the tests of the system keyring, with its
# feature: its test programs, and its tests inside the core. A run that
# fails does not keep the others from running; what failed is counted from
# what all of them print, and a run that did not even build prints an error
# and no result, which `built` tells.
# Before them, the tests about the program as it is released, without test
# mode: that the option parser knows no switch of it and no client is
# admitted as a test, and everything about the start of the program that
# does not need the test interface (the checks before the window, what a
# run was started with, the arguments, the texts), among them the tests
# that start the built program itself. These are the only tests that run
# against the configuration that ships; the rest of the workspace is tested
# with test mode on, because it drives the window through the test
# interface. A second run of everything without the feature would link
# every test program twice (docs/PROBE-RESULTS.md, "Linken der
# Testprogramme") and is not done. First, so that target/debug/mimir is
# afterwards the program of the run with test mode.
#
# What each of the two runs printed stays in target/check-released-*.log:
# a filter that matches no test passes with "0 tests", so the number of
# tests that really ran is asked for below.
RELEASED_UI=(--test without_test_mode --test start_checks --test started_with
  --test startup --test fonts --test locales)
RELEASED_CORE_TEST=a_program_without_test_mode_admits_no_client_as_a_test
{
  built=0
  nice -n 10 "$cargo" test -p mimir-ui "${RELEASED_UI[@]}" \
    --jobs "$JOBS" --no-fail-fast 2>&1 | tee target/check-released-ui.log || built=$?
  nice -n 10 "$cargo" test -p mimir-core --test access \
    --jobs "$JOBS" --no-fail-fast -- --exact "$RELEASED_CORE_TEST" 2>&1 \
    | tee target/check-released-core.log || built=$?
  nice -n 10 "$cargo" test "${TESTED[@]}" --jobs "$JOBS" --no-fail-fast 2>&1 || built=$?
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

# The tests of the released configuration really ran: the one test of the
# core by its exact name, and of the window's tests at least the three of
# without_test_mode. A renamed test or a filter that matches nothing would
# otherwise pass as "0 tests".
released_passed() { # <log file>: the tests that passed in it
  awk '/^test result: ok\./ { passed += $4 } END { print passed + 0 }' "$1"
}
if [ "$(released_passed target/check-released-core.log)" -ne 1 ]; then
  echo "check: the test $RELEASED_CORE_TEST did not run without test mode (see target/check-released-core.log); was it renamed?" >&2
  exit 1
fi
if [ "$(released_passed target/check-released-ui.log)" -lt 3 ]; then
  echo "check: fewer than three tests of the released configuration ran (see target/check-released-ui.log)" >&2
  exit 1
fi

# The program that was just tested holds the mark of the test interface,
# and is kept for the tests of the whole program in a place of its own
# (target/test-mode), so that nobody takes target/debug/mimir, which is the
# program with test mode now and another one after the next cargo call,
# for the program to hand to the user. That one is made by
# ci/build-preview.sh.
# shellcheck source=ci/keep-test-program.sh
. ci/keep-test-program.sh

# What passed without having checked anything, by its own word.
if [ -s "$MIMIR_SKIPS" ]; then
  echo "tests: $(wc -l <"$MIMIR_SKIPS") skipped, counted as passed above:"
  sort "$MIMIR_SKIPS" | uniq -c
fi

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
