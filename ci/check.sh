#!/usr/bin/env bash
# The checks that must pass before every commit, run directly on this
# machine: format, clippy and all tests. Stops at the first step that fails.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/check.sh [jobs, default 3]
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
JOBS="${1:-3}"
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

cargo fmt --all --check
nice -n 10 cargo clippy --workspace --all-targets --jobs "$JOBS" -- -D warnings
# The summary lines of all test programs, and every failure in full.
nice -n 10 cargo test --workspace --jobs "$JOBS" --no-fail-fast 2>&1 \
  | awk '
      /^test result:/ { passed += $4; failed += $6; ignored += $8 }
      /^test .* FAILED$/ || /panicked at/ || /^error/ { print }
      END {
        printf "tests: %d passed, %d failed, %d ignored\n", passed, failed, ignored
        exit failed > 0
      }'
echo "check: ok"
