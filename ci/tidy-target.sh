#!/usr/bin/env bash
# Keeps the debug build directory from growing without end. Cargo never
# removes anything by itself: every way a build was ever asked for leaves
# its own copies of the test programs behind, and in two days that came to
# 122 GB on the development machine (docs/PROBE-RESULTS.md, "Linken der
# Testprogramme"). ci/check.sh runs this before it builds.
#
# What it removes, and nothing else:
#   1. units of this workspace's own crates (target/debug/build/mimir-*)
#      that no build has made for two days,
#   2. incremental caches that no build has used for two days,
#   3. the whole of target/debug, if it is still above the limit after
#      that. That costs one full build and no more.
# Everything in there is build output and comes back with the next build.
# Nothing beside target/debug is touched: target/preview holds the program
# the user runs, target/release the last release build, and other
# directories under target/ hold notes and pictures.
#
# Usage: ci/tidy-target.sh [limit in GB]
#
# The limit: the first argument, else the variable TARGET_LIMIT_GB, else 40.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
ROOT="$PWD"
DEBUG="$ROOT/target/debug"
LIMIT_GB="${1:-${TARGET_LIMIT_GB:-40}}"
# Two days, in minutes.
STALE=$((2 * 24 * 60))

case "$LIMIT_GB" in
  '' | *[!0-9]* | 0)
    echo "ci/tidy-target.sh: the limit must be a whole number of GB above 0, got '$LIMIT_GB'" >&2
    exit 2
    ;;
esac

[ -e "$DEBUG" ] || exit 0
# Only a plain directory of this repository is tidied: a link could lead
# anywhere.
if [ -L "$ROOT/target" ] || [ -L "$DEBUG" ] || [ ! -d "$DEBUG" ]; then
  echo "ci/tidy-target.sh: $DEBUG is not a plain directory; nothing is removed" >&2
  exit 2
fi

# A build that is running may be about to use what looks stale from here.
for process in $(pgrep -x cargo || true) $(pgrep -x rustc || true); do
  where="$(readlink -f "/proc/$process/cwd" 2>/dev/null || true)"
  case "$where" in
    "$ROOT" | "$ROOT"/*)
      echo "tidy: a build is running in this repository; nothing is removed"
      exit 0
      ;;
  esac
done

size_gb() { du -sk "$DEBUG" 2>/dev/null | awk '{ printf "%.1f", $1 / 1048576 }'; }
before="$(size_gb)"

# 1. Units of the workspace's own crates that no build has made lately.
#    Cargo writes the stamp each time it builds a unit.
removed=0
for package in "$DEBUG"/build/mimir-*; do
  [ -d "$package" ] || continue
  for unit in "$package"/*; do
    [ -d "$unit" ] && [ ! -L "$unit" ] || continue
    stamp="$unit/fingerprint/invoked.timestamp"
    [ -e "$stamp" ] || stamp="$unit"
    if [ -n "$(find "$stamp" -maxdepth 0 -mmin "+$STALE" 2>/dev/null)" ]; then
      rm -rf -- "${unit:?}"
      removed=$((removed + 1))
    fi
  done
done

# 2. Incremental caches nobody has used lately.
if [ -d "$DEBUG/incremental" ]; then
  while IFS= read -r -d '' cache; do
    rm -rf -- "${cache:?}"
    removed=$((removed + 1))
  done < <(find "$DEBUG/incremental" -mindepth 1 -maxdepth 1 -type d -mmin "+$STALE" -print0)
fi

# 3. Still above the limit: all of it goes and is built anew.
after="$(size_gb)"
if awk -v size="$after" -v limit="$LIMIT_GB" 'BEGIN { exit !(size > limit) }'; then
  echo "tidy: target/debug is $after GB, above the limit of $LIMIT_GB GB: removed, the next build makes it anew"
  rm -rf -- "${DEBUG:?}"
  exit 0
fi

if [ "$removed" -gt 0 ]; then
  echo "tidy: target/debug $before GB -> $after GB ($removed stale parts removed, limit $LIMIT_GB GB)"
else
  echo "tidy: target/debug $after GB (limit $LIMIT_GB GB)"
fi
