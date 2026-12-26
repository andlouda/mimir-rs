#!/bin/bash -p
# The checks that must pass before every commit, run directly on this
# machine: format, clippy and all tests. Stops at the first step that fails.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/check.sh [jobs]
#
# This is the one definition of "checked": the workflow of CI and
# ci/run-in-container.sh call this script and nothing of their own. They set
# MIMIR_REQUIRE_ALL=1: there every program of ci/test-programs.txt is
# installed, a test that skips anything fails, and so does this script.
# Without the variable a skip is counted and shown, the check is `partial`,
# and its commit is not installed.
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
# shellcheck source=ci/test-programs.sh
. "$ROOT/ci/test-programs.sh"
REQUIRE_ALL="${MIMIR_REQUIRE_ALL:-}"

JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/check.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac

# Before anything is built: what no build has used for days goes, and a
# debug directory above its limit is built anew (ci/tidy-target.sh).
/bin/bash -p ci/tidy-target.sh

# Which tree this run checks. Asked again at the end: only a tree that did
# not change meanwhile was checked. Empty where git cannot say.
tree_before="$(ci/tree-hash.sh || true)"

# The tmux servers of tests that are there already, from a run that was cut
# off. Only a new one is this run's, and it fails the check at the end.
tmux_before="$(ci/tmux-left.sh)"
if [ -n "$tmux_before" ]; then
  echo "check: tmux servers of tests are there already, from a run before or one beside this:"
  printf '  %s\n' "$tmux_before"
fi

# The programs the tests need: the list and the rule the tests themselves
# use (ci/test-programs.txt, crates/mimir-testkit/src/programs.rs), not a
# second probe of this script. A test that needs a missing one says so
# through the one skip of all tests, into the file below; here it is said
# before the long run, and where everything must run the check ends now.
#
# The list has two classes. A missing `required` program makes the check
# `partial` (through the skips of its tests). A missing `extra` program (a
# login shell a host may have: zsh, fish, csh, tcsh, ksh, mksh) is counted
# and said, here and at the end, but the check stays `whole`: what is then
# not proven is the quoting of a command for those login shells.
missing="$(missing_test_programs)"
not_proven="$(missing_extra_test_programs)"
if [ -n "$missing" ]; then
  while IFS=$'\t' read -r program package class; do
    if [ "$class" = extra ]; then
      echo "check: $program is not installed (Debian package $package); quoting for it is not proven"
    else
      echo "check: $program is not installed (Debian package $package); the tests that need it do not run"
    fi
  done <<<"$missing"
  if [ "$REQUIRE_ALL" = 1 ]; then
    echo "check: MIMIR_REQUIRE_ALL=1 and programs are missing; nothing was run" >&2
    exit 1
  fi
fi

# A test that checked nothing because something is missing says so in this
# file (crates/mimir-testkit/src/skip.rs: every test uses that one helper),
# and the summary below counts and names what is in it: a test that passes
# prints nothing that reaches this output. How much was checked is read
# from this file and from nothing else: `whole` only if it stays empty.
# Where dbus-daemon is installed, a test of the keyring client that skips
# anyway is a failure.
MIMIR_SKIPS="$PWD/target/check-skips.log"
export MIMIR_SKIPS
mkdir -p target
: >"$MIMIR_SKIPS"
case $'\n'"$missing" in
  *$'\n'dbus-daemon$'\t'*) ;;
  *) export MIMIR_REQUIRE_DBUS=1 ;;
esac

# The test programs of mimir-core that are empty without the feature
# `system-keyring`, or that hold more with it.
KEYRING_TESTS=(--test keyring_system --test keyring_lists --test keyring_owner
  --test keyring_real --test session_bus)
# The list is kept by hand, so it is compared with the files: a test
# program that names the feature and is not listed would be compiled to
# nothing in every run and pass (finding TQ-12).
for file in crates/mimir-core/tests/*.rs; do
  [ -f "$file" ] || continue
  if grep -q 'feature = "system-keyring"' "$file"; then
    name="${file##*/}"
    name="${name%.rs}"
    case " ${KEYRING_TESTS[*]} " in
      *" $name "*) ;;
      *)
        echo "check: $file names the feature system-keyring and is not in KEYRING_TESTS (ci/check.sh)" >&2
        exit 1
        ;;
    esac
  fi
done

# Nothing here may change Cargo.lock or ask the network: a lock that does
# not fit the manifests is a failure, not something to repair on the way
# (finding S9).
LOCKED=(--locked --offline)

# The scripts of the checking hook on a host (check.py, check.pl) are run
# by their tests through a checker of this machine. With neither checker
# the tests print "skipped" and pass, and nothing would have held the two
# scripts to their lists: that is no check (finding L19 of the review of
# the third pass of the judge, 24 December 2026). The probes are those of
# the tests (crates/mimir-core/tests/guard_scripts.rs, `checkers`).
checker_found=no
for python in /usr/bin/python3 /bin/python3 /usr/local/bin/python3; do
  if [ -x "$python" ] && "$python" -I -c 'import _signal, json, socket; socket.AF_UNIX' >/dev/null 2>&1; then
    checker_found=yes
  fi
done
for perl in /usr/bin/perl /bin/perl /usr/local/bin/perl; do
  if [ -x "$perl" ] && "$perl" -MIO::Socket::UNIX -MJSON::PP -e 1 >/dev/null 2>&1; then
    checker_found=yes
  fi
done
if [ "$checker_found" = no ]; then
  echo "check: neither python3 nor perl with JSON::PP runs here: the scripts of the checking hook would pass untested" >&2
  exit 1
fi

# What the program is built from: THIRD-PARTY.md has to fit Cargo.lock, and
# no package may be taken under a licence that ci/licences-allowed.txt does
# not name. Offline, and before anything is built: a new dependency with a
# new licence is a decision, and this is where it is asked for. A package of
# the build that is not fetched fails here too; the check says how to fetch.
ci/third-party.sh --check

# The test mode (docs/SPEC.md, "Testmodus") is a feature the release build
# never has. Nearly every test of the window and every test of the whole
# program drives it through the test interface, so the checks build and
# test WITH it; what ships is compiled and looked at once more WITHOUT it.
TESTED=(--workspace --features mimir-ui/test-mode)
# What every program built with test mode holds and no other
# (crates/mimir-ui/src/test_mode.rs, MARK; ci/build-release.sh looks for it).
TEST_MODE_MARK='mimir-test-interface-is-in-this-program'

"$cargo" fmt --all --check
nice -n 10 "$cargo" clippy "${LOCKED[@]}" "${TESTED[@]}" --all-targets --jobs "$JOBS" -- -D warnings
# The program as it is released: the default features, without test mode.
# Its library and programs alone; most tests need the test interface.
nice -n 10 "$cargo" clippy "${LOCKED[@]}" --workspace --lib --bins --jobs "$JOBS" -- -D warnings
# What is behind the feature `system-keyring` is off by default and would be
# compiled by nobody above: once more with it, for the program and for the
# core with its tests. The features of the workspace stay as they are, so
# that nothing else is built a second time.
KEYRING=(--workspace --features mimir-ui/system-keyring)
nice -n 10 "$cargo" clippy "${LOCKED[@]}" "${KEYRING[@]}" --lib --bins --jobs "$JOBS" -- -D warnings
nice -n 10 "$cargo" clippy "${LOCKED[@]}" "${KEYRING[@]}" "${KEYRING_TESTS[@]}" --jobs "$JOBS" -- -D warnings
# And once without the features that are on by default: a program without
# the hardware key (`hardware-key`, finding S5 of the supply-chain audit)
# has to build, with nothing of the library for such keys named outside the
# feature. Compiled and linted, not tested once more: without the feature
# there is one module less and no other code.
nice -n 10 "$cargo" clippy "${LOCKED[@]}" --workspace --no-default-features --lib --bins --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure: a failed test,
# and a test program that ended without saying so (a signal, an allocation
# that failed, a stack overflow), which names no test. The whole output stays
# in target/check-tests.log for a closer look.
# The second and third run are the tests of the system keyring, with its
# feature: its test programs, and its tests inside the core. A run that
# fails does not keep the others from running; what failed is counted from
# what all of them print, and a run that did not even build prints an error
# and no result, which `built` tells. Each run says its name first, and a
# run in which no test passed is a failure: the third one picks its tests
# by a filter on their names, and after a module was renamed it would run
# none and be green (finding TQ-12).
#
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
#
# The tests that say there is no test mode run on their own, with a log of
# their own, and each is asked for by its name: added up with the others,
# those alone reached the number (finding L2 of the review of 25 December
# 2026).
RELEASED_MODE=(the_option_parser_knows_no_switch_of_the_test_mode
  nothing_of_a_test_counts_in_a_program_without_test_mode
  the_help_names_no_switch_of_the_test_mode)
RELEASED_UI=(--test start_checks --test started_with
  --test startup --test fonts --test locales)
RELEASED_CORE_TEST=a_program_without_test_mode_admits_no_client_as_a_test
{
  built=0
  echo "check-run: released-without-test-mode"
  nice -n 10 "$cargo" test "${LOCKED[@]}" -p mimir-ui --test without_test_mode \
    --jobs "$JOBS" --no-fail-fast 2>&1 | tee target/check-released-mode.log || built=$?
  echo "check-run: released-window"
  nice -n 10 "$cargo" test "${LOCKED[@]}" -p mimir-ui "${RELEASED_UI[@]}" \
    --jobs "$JOBS" --no-fail-fast 2>&1 | tee target/check-released-ui.log || built=$?
  echo "check-run: released-core"
  nice -n 10 "$cargo" test "${LOCKED[@]}" -p mimir-core --test access \
    --jobs "$JOBS" --no-fail-fast -- --exact "$RELEASED_CORE_TEST" 2>&1 \
    | tee target/check-released-core.log || built=$?
  echo "check-run: workspace"
  nice -n 10 "$cargo" test "${LOCKED[@]}" "${TESTED[@]}" --jobs "$JOBS" --no-fail-fast 2>&1 || built=$?
  echo "check-run: keyring-programs"
  nice -n 10 "$cargo" test "${LOCKED[@]}" "${KEYRING[@]}" "${KEYRING_TESTS[@]}" \
    --jobs "$JOBS" --no-fail-fast 2>&1 || built=$?
  echo "check-run: keyring-in-the-core"
  nice -n 10 "$cargo" test "${LOCKED[@]}" "${KEYRING[@]}" --lib \
    --jobs "$JOBS" --no-fail-fast -- keyring lineage 2>&1 || built=$?
  exit "$built"
} \
  | tee target/check-tests.log \
  | awk '
      /^check-run: / { run = $2; runs[run] = 0; next }
      # In the run of the keyring test programs every program has tests:
      # one that runs none was emptied by a rename or a lost feature.
      run == "keyring-programs" && /^running 0 tests$/ { print "tests: a test program of the system keyring ran no test"; hollow = 1 }
      /^test result:/ { passed += $4; failed += $6; ignored += $8; runs[run] += $4 }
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
        empty = 0
        for (run in runs) if (runs[run] == 0) { printf "tests: no test passed in the run %s\n", run; empty = 1 }
        exit failed > 0 || started != ended || empty || hollow
      }'

# The tests of the released configuration really ran: the one test of the
# core and the three of without_test_mode by their exact names, and some of
# the window's others. A renamed test, an ignored one or a filter that
# matches nothing would otherwise pass as "0 tests".
released_passed() { # <log file>: the tests that passed in it
  awk '/^test result: ok\./ { passed += $4 } END { print passed + 0 }' "$1"
}
if [ "$(released_passed target/check-released-core.log)" -ne 1 ]; then
  echo "check: the test $RELEASED_CORE_TEST did not run without test mode (see target/check-released-core.log); was it renamed?" >&2
  exit 1
fi
for name in "${RELEASED_MODE[@]}"; do
  if ! found_in -qxF -e "test $name ... ok" -- target/check-released-mode.log; then
    echo "check: the test $name of without_test_mode did not pass without test mode (see target/check-released-mode.log); was it renamed or ignored?" >&2
    exit 1
  fi
done
if [ "$(released_passed target/check-released-ui.log)" -lt 1 ]; then
  echo "check: no other test of the released window ran (see target/check-released-ui.log)" >&2
  exit 1
fi

# A tmux server outlives whoever started it. One that a test left runs until
# the machine is started anew (crates/mimir-testkit/src/tmux.rs).
tmux_new="$(LC_ALL=C comm -13 <(printf '%s\n' "$tmux_before") <(ci/tmux-left.sh))"
if [ -n "$tmux_new" ]; then
  echo "check: the tests left tmux servers behind, on these sockets:" >&2
  printf '%s\n' "$tmux_new" >&2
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

# What passed without having checked anything, by its own word. Any such
# line makes the check `partial`; where everything must run it is a
# failure (a test that skipped has failed there already; this also holds
# for a skip written by something that is no test of cargo).
#
# Two kinds of lines (crates/mimir-testkit/src/skip.rs): `SKIPPED` for a
# missing program of the class `required`, or anything else a test could
# not do; `NOT PROVEN` for a missing program of the class `extra`. Only the
# first makes the check `partial`.
extent=whole
# The second belt (finding TH-1 of the review): a program of the class
# `required` that is missing makes the check partial by itself, whatever
# the tests wrote. A test that returns early without the one skip helper
# cannot then make such a machine count as whole.
if [ -n "$missing" ] && found_in -qv $'\textra$' <<<"$missing"; then
  extent=partial
  echo "check: required programs are missing; this check is partial"
fi
if [ -s "$MIMIR_SKIPS" ]; then
  if found_in -qv '^NOT PROVEN ' "$MIMIR_SKIPS"; then extent=partial; fi
  echo "tests: $(wc -l <"$MIMIR_SKIPS") skipped or not proven, counted as passed above:"
  sort "$MIMIR_SKIPS" | uniq -c
  if [ "$REQUIRE_ALL" = 1 ]; then
    echo "check: MIMIR_REQUIRE_ALL=1 and tests were skipped" >&2
    exit 1
  fi
fi
if [ -n "$not_proven" ]; then
  echo "check: quoting not proven for: $not_proven (install them to close this; the check counts as whole without them)"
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
