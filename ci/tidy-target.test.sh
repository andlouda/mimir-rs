#!/usr/bin/env bash
# Tests ci/tidy-target.sh on a made-up repository: what it removes, and
# above all what it leaves alone. Needs no build and takes a second.
#
# Usage: ci/tidy-target.test.sh
set -u
# The limit of whoever runs the check (a machine with more room) is not the
# one these cases are about.
unset -v TARGET_LIMIT_GB

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# On the disk of the repository, not under /tmp; a directory of this run
# alone, so that two runs side by side (two checkouts never share it, two
# test programs of one could) do not remove each other's files.
mkdir -p "$HERE/../target"
WORK="$(mktemp -d -- "$HERE/../target/tidy-test.XXXXXXXX")" || exit 1
trap 'rm -rf -- "${WORK:?}"' EXIT
FAILS=0
check() { # <what> <command...>
  local what="$1"
  shift
  if "$@"; then echo "PASS  $what"; else echo "FAIL  $what"; FAILS=$((FAILS + 1)); fi
}
gone() { [ ! -e "$1" ]; }
there() { [ -e "$1" ]; }

# A made-up repository with the script in it and a debug directory that
# holds old and new things.
make() {
  rm -rf -- "${WORK:?}"
  REPO="$WORK/repo"
  D="$REPO/target/debug"
  mkdir -p "$REPO/ci" "$REPO/target/preview" "$REPO/target/release" "$REPO/target/m2"
  cp "$HERE/tidy-target.sh" "$REPO/ci/"
  echo program >"$REPO/target/preview/mimir"
  echo release >"$REPO/target/release/mimir"
  echo notes >"$REPO/target/m2/brief.md"
  local unit
  for unit in mimir-ui/old mimir-ui/new mimir-core/old-no-stamp gpui/old; do
    mkdir -p "$D/build/$unit/fingerprint" "$D/build/$unit/out"
    echo binary >"$D/build/$unit/out/program"
    echo stamp >"$D/build/$unit/fingerprint/invoked.timestamp"
  done
  rm "$D/build/mimir-core/old-no-stamp/fingerprint/invoked.timestamp"
  mkdir -p "$D/incremental/old" "$D/incremental/new"
  echo cache >"$D/incremental/old/data"
  echo cache >"$D/incremental/new/data"
  echo program >"$D/mimir"
  # Three days old: the stamps cargo writes, and a directory without one.
  touch -d '3 days ago' "$D/build/mimir-ui/old/fingerprint/invoked.timestamp" \
    "$D/build/gpui/old/fingerprint/invoked.timestamp" \
    "$D/build/mimir-core/old-no-stamp/out/program" \
    "$D/build/mimir-core/old-no-stamp/out" \
    "$D/build/mimir-core/old-no-stamp/fingerprint" \
    "$D/build/mimir-core/old-no-stamp" \
    "$D/incremental/old/data" "$D/incremental/old"
}

make
out="$("$REPO/ci/tidy-target.sh" 2>&1)"
status=$?
check "it ends well" [ "$status" = 0 ]
check "an old unit of the workspace is removed" gone "$D/build/mimir-ui/old"
check "an old unit without a stamp is removed" gone "$D/build/mimir-core/old-no-stamp"
check "a new unit of the workspace stays" there "$D/build/mimir-ui/new/out/program"
check "an old unit of a dependency stays: building it anew is dear" there "$D/build/gpui/old/out/program"
check "an old incremental cache is removed" gone "$D/incremental/old"
check "a new incremental cache stays" there "$D/incremental/new/data"
check "the program in the debug directory stays" there "$D/mimir"
check "it says what it did" grep -q 'stale parts removed' <<<"$out"

# Nothing to do: nothing is removed, and it says how large the directory is.
out="$("$REPO/ci/tidy-target.sh" 2>&1)"
check "a second run removes nothing" there "$D/build/mimir-ui/new/out/program"
check "and says the size" grep -q '^tidy: target/debug .* GB (limit 40 GB)$' <<<"$out"

# Above the limit all of the debug directory goes, and nothing beside it.
make
fallocate -l 1100M "$D/build/gpui/old/out/large"
out="$("$REPO/ci/tidy-target.sh" 1 2>&1)"
check "above the limit the debug directory is removed" gone "$D"
check "it says so" grep -q 'above the limit of 1 GB' <<<"$out"
check "the program the user runs stays" there "$REPO/target/preview/mimir"
check "the release build stays" there "$REPO/target/release/mimir"
check "notes beside it stay" there "$REPO/target/m2/brief.md"

# The same directory under the limit stays.
make
fallocate -l 1100M "$D/build/gpui/old/out/large"
"$REPO/ci/tidy-target.sh" 2 >/dev/null 2>&1
check "under the limit the debug directory stays" there "$D/build/gpui/old/out/large"

# A debug directory that is a link is not followed.
make
mkdir -p "$WORK/elsewhere"
echo keep >"$WORK/elsewhere/file"
rm -rf -- "${D:?}"
ln -s "$WORK/elsewhere" "$D"
"$REPO/ci/tidy-target.sh" 1 >/dev/null 2>&1
status=$?
check "a link in the place of the debug directory is refused" [ "$status" = 2 ]
check "and what it leads to is untouched" there "$WORK/elsewhere/file"

# Without a debug directory there is nothing to do and nothing wrong.
make
rm -rf -- "${D:?}"
"$REPO/ci/tidy-target.sh" >/dev/null 2>&1
check "no debug directory: ends well" [ "$?" = 0 ]

# A limit that is no number is refused before anything is looked at.
make
"$REPO/ci/tidy-target.sh" 0 >/dev/null 2>&1
check "a limit of 0 is refused" [ "$?" = 2 ]
check "and nothing was removed" there "$D/build/mimir-ui/old"

rm -rf -- "${WORK:?}"
echo "tidy-target: $FAILS failed"
[ "$FAILS" -eq 0 ]
