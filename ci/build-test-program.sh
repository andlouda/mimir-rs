#!/bin/bash -p
# Builds the program the tests of the whole program drive (e2e/), with the
# test mode (docs/SPEC.md, "Testmodus"), and keeps it in a place of its
# own: target/test-mode/mimir.
#
# Why a place of its own: target/debug/mimir is whatever cargo built last,
# with the test interface after a check and without it after
# ci/build-preview.sh or a plain `cargo build`. The e2e scripts take their
# program from target/test-mode, and nobody takes a program for the owner
# from there. ci/check.sh fills the same place after its own run.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/build-test-program.sh [jobs]
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"
export PATH="$SYSTEM_PATH:/usr/sbin:/sbin:$CARGO_PLACE/bin"

JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/build-test-program.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac

nice -n 19 "$(cargo_program)" build --jobs "$JOBS" -p mimir-ui -p mimir-hook \
  --features mimir-ui/test-mode
# shellcheck source=ci/keep-test-program.sh
. "$ROOT/ci/keep-test-program.sh"
