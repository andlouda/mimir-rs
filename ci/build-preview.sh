#!/bin/bash -p
# Builds the program the owner starts on this machine, target/preview/mimir
# (with mimir-hook beside it), and puts it there only if it is a program
# without test mode (docs/SPEC.md, "Testmodus").
#
# Why a script: target/preview used to be filled by hand with a copy of
# target/debug/mimir. Since the test mode is a feature, that file is the
# program WITH the test interface after every ci/check.sh. Nothing told the
# two apart, and a copy of the wrong one would have put `--test-socket` back
# into the program the owner runs. This script builds without any feature,
# looks into what it built for the mark of the test interface exactly as
# ci/build-release.sh does, and refuses to touch target/preview if the mark
# is there.
#
# Unlike ci/build-release.sh it builds the working tree as it is (no clean
# tree, no stamp): the preview is for trying things out, not for installing.
# One build at a time: do not run this next to another cargo.
#
# Usage: ci/build-preview.sh [debug|release] [jobs]
#
# debug (default) builds quickly; release is for judging speed. How many
# jobs: the second argument, else the variable JOBS, else 2.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"

PROFILE="${1:-debug}"
JOBS="${2:-${JOBS:-2}}"
case "$PROFILE" in
  debug) flags=() ;;
  release) flags=(--release) ;;
  *)
    echo "ci/build-preview.sh: the first argument is debug or release, got '$PROFILE'" >&2
    exit 2
    ;;
esac
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/build-preview.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac

# What every program built with test mode holds and no other
# (crates/mimir-ui/src/test_mode.rs, MARK).
TEST_MODE_MARK='mimir-test-interface-is-in-this-program'

built="$ROOT/target/$PROFILE"
preview="$ROOT/target/preview"
if [ "$PROFILE" = release ]; then
  # What lies in target/release afterwards is not what ci/build-release.sh
  # stamped: the stamp goes, so that ci/install-local.sh installs nothing
  # until a release build was made again.
  rm -f -- "$built/mimir-build.txt"
fi

made_up=(
  PATH="$SYSTEM_PATH:$CARGO_PLACE/bin"
  HOME="$HOME"
  LC_ALL=C.UTF-8
  RUSTC_WRAPPER=
  RUSTC_WORKSPACE_WRAPPER=
)
for name in CARGO_HOME RUSTUP_HOME TMPDIR TERM; do
  if [ -n "${!name:-}" ]; then made_up+=("$name=${!name}"); fi
done
# No feature is named: the default set, which is the one that ships.
build() {
  nice -n 19 /usr/bin/env -i "${made_up[@]}" "$(cargo_program)" "$1" "${flags[@]}" \
    --locked --jobs "$JOBS" --target-dir "$ROOT/target" "${@:2}"
}
if [ "$PROFILE" = release ]; then
  # A report of a crash holds addresses in the program (docs/SPEC.md, "Der
  # Fehlerbericht"). Only this very build can say what stands there: one made
  # again orders its functions differently. So it is linked with its names, a
  # copy with them stays in target/preview-symbols under the number the report
  # names, and the preview is that file without them.
  #   addr2line -f -C -e target/preview-symbols/mimir-<build> 0x<address>
  build rustc -p mimir-ui --bin mimir -- -C strip=none
  build build -p mimir-hook
  symbols="$ROOT/target/preview-symbols"
  number="$(LC_ALL=C readelf -n -- "$built/mimir" | awk '/Build ID:/ { print $3; exit }')"
  case "$number" in
    '' | *[!0-9a-f]*)
      echo "ci/build-preview.sh: $built/mimir has no build number" >&2
      exit 1
      ;;
  esac
  mkdir -p -- "$symbols"
  cp -- "$built/mimir" "$symbols/mimir-$number"
  # The newest five are kept, this one among them (it was written just now):
  # each is some 80 MB, and nothing else tidies this directory.
  find "$symbols" -maxdepth 1 -type f -name 'mimir-*' -printf '%T@ %f\n' |
    sort -rn | tail -n +6 | cut -d ' ' -f 2- |
    while IFS= read -r old; do
      [ "$old" = "mimir-$number" ] || rm -f -- "$symbols/$old"
    done
  # Beside what cargo made, never over it: a second run without a change would
  # find a program without names there and keep that.
  staged="$built/without-names"
  rm -rf -- "$staged"
  mkdir -- "$staged"
  strip --strip-all -o "$staged/mimir" -- "$built/mimir"
  cp -- "$built/mimir-hook" "$staged/mimir-hook"
  built="$staged"
else
  build build -p mimir-ui -p mimir-hook
fi

for program in mimir mimir-hook; do
  if [ -L "$built/$program" ] || [ ! -f "$built/$program" ]; then
    echo "ci/build-preview.sh: $built/$program is not there after the build" >&2
    exit 1
  fi
done
if found_in -a -q -F -e "$TEST_MODE_MARK" -- "$built/mimir"; then
  echo "ci/build-preview.sh: $built/mimir was built with test mode (it holds '$TEST_MODE_MARK'); target/preview is left as it is. Look for a feature of mimir-ui switched on in Cargo.toml or in the settings of cargo" >&2
  exit 1
fi

# Put in place whole or not at all, and never over a link. A Mimir that is
# running from there keeps the file it started from.
if [ -L "$preview" ]; then
  echo "ci/build-preview.sh: $preview is a link; nothing is put there" >&2
  exit 1
fi
mkdir -p -- "$preview"
for program in mimir mimir-hook; do
  rm -f -- "$preview/$program.new"
  cp -- "$built/$program" "$preview/$program.new"
  chmod 0755 -- "$preview/$program.new"
  mv -f -- "$preview/$program.new" "$preview/$program"
done
echo "preview: $preview/mimir ($PROFILE, without test mode)"
