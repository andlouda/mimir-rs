#!/usr/bin/env bash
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
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/check.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

# Before anything is built: what no build has used for days goes, and a
# debug directory above its limit is built anew (ci/tidy-target.sh).
ci/tidy-target.sh

# Which tree this run checks. Asked again at the end: only a tree that did
# not change meanwhile was checked. Empty where git cannot say.
tree_before="$(ci/tree-hash.sh || true)"

# A test that needs one of these passes without having run where it is not
# installed: said here, because the test itself cannot say it.
for program in tmux git ssh ssh-keygen sshd python3 perl; do
  if ! command -v "$program" >/dev/null 2>&1 && [ ! -x "/usr/sbin/$program" ]; then
    echo "check: $program is not installed; the tests that need it do not run"
  fi
done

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

cargo fmt --all --check
nice -n 10 cargo clippy --workspace --all-targets --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure: a failed test,
# and a test program that ended without saying so (a signal, an allocation
# that failed, a stack overflow), which names no test. The whole output stays
# in target/check-tests.log for a closer look.
nice -n 10 cargo test --workspace --jobs "$JOBS" --no-fail-fast 2>&1 \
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
# whose tree is among the last twenty; a check that ran before the commit
# counts for it, because the tree is the same.
tree_after="$(ci/tree-hash.sh || true)"
if [ -n "$tree_before" ] && [ "$tree_before" = "$tree_after" ]; then
  {
    if [ -f target/check-ok ]; then tail -n 19 target/check-ok; fi
    printf '%s %s\n' "$tree_after" "$(date +%s)"
  } >target/check-ok.new
  mv -f target/check-ok.new target/check-ok
else
  echo "check: the files changed during the check; it counts for no commit (target/check-ok)"
fi
echo "check: ok"
