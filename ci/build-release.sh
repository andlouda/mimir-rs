#!/bin/bash -p
# Builds the release programs of exactly one commit and says so beside them:
# target/release/mimir-build.txt holds the commit, the time, the SHA-256 of
# both programs, the compiler that built them, the SHA-256 of Cargo.lock
# (the two things beside the commit that decide what the programs are made
# of). ci/install-local.sh installs nothing else; it reads the commit and
# the two sums of the programs and passes over the other lines.
# One build at a time: do not run this next to another cargo.
#
# cargo gets an environment that is made up here (ci/clean-env.sh): no
# RUSTFLAGS, no wrapper around the compiler and no other target directory
# comes from the caller.
#
# Usage: ci/build-release.sh [jobs]
#
# How many jobs: the first argument, else the variable JOBS, else 2.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"

JOBS="${1:-${JOBS:-2}}"
case "$JOBS" in
  '' | *[!0-9]* | 0)
    echo "ci/build-release.sh: the number of jobs must be a whole number above 0, got '$JOBS'" >&2
    exit 2
    ;;
esac

# Compares what lies on the disk with the commit, file by file. Plain
# assignments, so that a git that fails ends the script instead of looking
# like a clean tree.
refuse_dirty() { # <when>
  local on_disk committed
  on_disk="$(ci/tree-hash.sh)"
  committed="$(git_here rev-parse --verify 'HEAD^{tree}')"
  if [ "$on_disk" != "$committed" ]; then
    echo "ci/build-release.sh: the working tree has changes $1; commit them first:" >&2
    git_here status --porcelain --untracked-files=normal >&2
    echo "(a file that is not listed is marked in the index: git ls-files -v)" >&2
    exit 1
  fi
}

release="$ROOT/target/release"
stamp="$release/mimir-build.txt"
refuse_dirty "before the build"
commit="$(git_here rev-parse --verify 'HEAD^{commit}')"
# The programs of before go first: what lies there afterwards is of this
# build, or nothing does.
rm -f -- "$stamp" "$release/mimir" "$release/mimir-hook"

messages="$(mktemp -- "$ROOT/target/build-messages.XXXXXXXX")"
trap 'rm -f -- "${messages:?}"' EXIT
made_up=(
  PATH="$SYSTEM_PATH:$CARGO_PLACE/bin"
  HOME="$HOME"
  LC_ALL=C.UTF-8
  # Empty and not absent: this also overrules a wrapper in a settings file.
  RUSTC_WRAPPER=
  RUSTC_WORKSPACE_WRAPPER=
)
for name in CARGO_HOME RUSTUP_HOME TMPDIR TERM; do
  if [ -n "${!name:-}" ]; then made_up+=("$name=${!name}"); fi
done
nice -n 19 /usr/bin/env -i "${made_up[@]}" "$(cargo_program)" build --release \
  --offline --locked --jobs "$JOBS" --target-dir "$ROOT/target" \
  --message-format=json-render-diagnostics -p mimir-ui -p mimir-hook >"$messages"

# Where cargo says it put a program. A settings file of cargo can still name
# another place (`build.target`); then the installer would not find it.
require_built() { # <program>
  local built
  built="$(sed -nE 's/^\{"reason":"compiler-artifact",.*"target":\{"kind":\["bin"\],"crate_types":\["bin"\],"name":"'"$1"'",.*"executable":"([^"\\]*)".*$/\1/p' "$messages")"
  if [ "$built" != "$release/$1" ] || [ -L "$release/$1" ] || [ ! -f "$release/$1" ]; then
    echo "ci/build-release.sh: cargo put $1 into '$built' and not into $release/$1; look for build.target in the settings of cargo" >&2
    exit 1
  fi
}
require_built mimir
require_built mimir-hook

# What was built has to be what was looked at: nothing changed meanwhile.
refuse_dirty "after the build"
now="$(git_here rev-parse --verify 'HEAD^{commit}')"
if [ "$now" != "$commit" ]; then
  echo "ci/build-release.sh: the commit changed during the build ($commit, now $now); build again" >&2
  exit 1
fi

sum_of() { # <file>
  local line
  line="$(sha256sum <"$1")"
  printf '%s' "${line%% *}"
}
program="$(sum_of "$release/mimir")"
hook="$(sum_of "$release/mimir-hook")"
lock="$(sum_of "$ROOT/Cargo.lock")"
# The compiler cargo used: asked in the same made-up environment and from
# the same directory, so that rust-toolchain.toml picks the same one. Its
# release line and its host, each one line without anything of the caller.
compiler="$(/usr/bin/env -i "${made_up[@]}" "$CARGO_PLACE/bin/rustc" -vV 2>/dev/null || true)"
rustc_release="$(sed -n '1p' <<<"$compiler")"
rustc_host="$(sed -n 's/^host: //p' <<<"$compiler")"
if [ -z "$rustc_release" ] || [ -z "$rustc_host" ]; then
  echo "ci/build-release.sh: the compiler did not say which it is; the stamp says 'unknown' for it" >&2
fi
# What a check on this machine cannot have proven: the login shells of
# ci/test-programs.txt (class `extra`) that are not installed here. A check
# counts as whole without them; the stamp says so beside the programs.
# shellcheck source=ci/test-programs.sh
. "$ROOT/ci/test-programs.sh"
not_proven="$(PATH="$SYSTEM_PATH:/usr/sbin:/sbin" missing_extra_test_programs)"
built_at="$(date +%s)"
printf 'commit %s\nbuilt_at %s\nmimir %s\nmimir-hook %s\ncargo_lock %s\nrustc %s\nrustc_host %s\nquoting_not_proven_for %s\n' \
  "$commit" "$built_at" "$program" "$hook" "$lock" \
  "${rustc_release:-unknown}" "${rustc_host:-unknown}" "${not_proven:-none}" >"$stamp.new"
mv -f -- "$stamp.new" "$stamp"
echo "build: $commit"
echo "build: mimir      $program"
echo "build: mimir-hook $hook"
echo "build: Cargo.lock $lock"
echo "build: ${rustc_release:-rustc unknown} (${rustc_host:-host unknown})"
echo "build: quoting not proven for: ${not_proven:-none}"
