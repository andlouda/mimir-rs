# shellcheck shell=bash
# What the tests of the installer share: a made-up repository with made-up
# programs and a made-up home. The user's own home is never named to any of
# the scripts under test: every program starts with an empty environment and
# the HOME of the test. Read by ci/install-local.test.sh and
# ci/install-stamps.test.sh; not a program of its own.
#
# The installer has the files put in place by the `mimir` it installs. The
# made-up programs are therefore short scripts that differ in one line and
# hand their words to the real one, which MIMIR_TEST_PROGRAM names.
#
# Most functions here are called through `check`, and some texts are meant
# for another shell:
# shellcheck disable=SC2317,SC2016
set -u
umask 022
unset CDPATH

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# The one list of the programs the tests need, and its rule
# (`found_test_program`): a shell test asks as every other test does.
# shellcheck source=ci/test-programs.sh
. "$HERE/test-programs.sh"
REAL_HOME="${HOME:-}"
REAL_PROGRAM="${MIMIR_TEST_PROGRAM:-}"
case "$REAL_PROGRAM" in
  /*) ;;
  *)
    echo "FAIL  MIMIR_TEST_PROGRAM does not name a built mimir by its absolute path"
    exit 1
    ;;
esac
mkdir -p "$HERE/../target"
# On the disk of the repository, not under /tmp.
WORK="$(mktemp -d "$(cd "$HERE/../target" && pwd -P)/install-test.XXXXXXXX")" || exit 1
SLEEPER=''
SOCKET_HOLDER=''
clean_up() {
  [ -z "$SLEEPER" ] || kill "$SLEEPER" 2>/dev/null
  [ -z "$SOCKET_HOLDER" ] || kill "$SOCKET_HOLDER" 2>/dev/null
  rm -rf -- "${WORK:?}"
}
trap clean_up EXIT

FAILS=0
check() { # <what> <command...>
  local what="$1"
  shift
  if "$@"; then
    echo "PASS  $what"
  else
    echo "FAIL  $what"
    # What the installer said last explains most failures.
    printf '%s\n' "${OUT:-}" | sed 's/^/      | /'
    FAILS=$((FAILS + 1))
  fi
}
gone() { [ ! -e "$1" ] && [ ! -L "$1" ]; }
there() { [ -e "$1" ]; }
said() { grep -qF -- "$1" <<<"$OUT"; }
not_said() { ! said "$1"; }
ended_well() { [ "$STATUS" = 0 ]; }
refused() { [ "$STATUS" = 1 ]; }
is_empty() { [ -z "$(find "$1" -mindepth 1 -print -quit)" ]; }
holds() { [ "$(cat "$1" 2>/dev/null)" = "$2" ]; }
runs_version() { holds "$1" "$(program "$2")"; } # <file> <version>
has_mode() { [ "$(stat -c '%a' "$1")" = "$2" ]; }

# --- The made-up world -----------------------------------------------------

REPO="$WORK/repo"
SYSTEM_PATH=/usr/bin:/bin
OUT=''
STATUS=0

# What every program of this test sees of the environment, and nothing else.
clean() { # <command...>
  env -i HOME="$H" PATH="${TEST_PATH:-$SYSTEM_PATH}" \
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
    GIT_CEILING_DIRECTORIES="$WORK" \
    GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.org \
    GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.org \
    XDG_RUNTIME_DIR="$WORK/run" \
    "${EXTRA[@]}" "$@"
}
EXTRA=()
g() { clean git -C "$REPO" "$@"; }

run() { # <arguments of the installer...>
  OUT="$(clean "$REPO/ci/install-local.sh" "$@" 2>&1 </dev/null)"
  STATUS=$?
}

places() {
  BIN="$H/.local/bin"
  DATA="$H/.local/share"
  INSTALL="$DATA/mimir-rs-install"
  DOC="$DATA/doc/mimir"
  ENTRY="$DATA/applications/io.github.andlouda.Mimir.desktop"
  ICON="$DATA/icons/hicolor/scalable/apps/io.github.andlouda.Mimir.svg"
  INFO="$DATA/metainfo/io.github.andlouda.Mimir.metainfo.xml"
}

# A new repository and an empty home.
world() {
  rm -rf -- "${WORK:?}"/*
  H="$WORK/home"
  mkdir -p "$H" "$WORK/run" "$REPO/ci"
  places
  cp "$HERE/clean-env.sh" "$HERE/install-local.sh" "$HERE/tree-hash.sh" "$HERE/check.sh" \
    "$HERE/tidy-target.sh" "$HERE/tmux-left.sh" "$HERE/build-release.sh" \
    "$HERE/test-programs.sh" "$HERE/test-programs.txt" \
    "$HERE/keep-test-program.sh" "$REPO/ci/"
  cp -r "$HERE/install" "$REPO/ci/"
  echo 'made-up licence' >"$REPO/LICENSE"
  echo 'made-up notice' >"$REPO/NOTICE"
  echo 'target/' >"$REPO/.gitignore"
  g init -q
  TEST_PATH=''
  EXTRA=()
  # What ci/check.sh asks of every tree: a lock, and the list of what it
  # names (ci/third-party.sh). The made-up one names its own package alone.
  cp "$HERE/third-party.sh" "$HERE/licences-allowed.txt" "$REPO/ci/"
  printf 'version = 4\n\n[[package]]\nname = "made-up"\nversion = "0.0.0"\n' >"$REPO/Cargo.lock"
  clean "$REPO/ci/third-party.sh" >/dev/null
}

# The made-up program of a version. Where the file `cut` lies in the
# directory of the test, it says at which rename the real program is to be
# cut off, and how (see below, "Interrupted halfway").
program() { # <version>
  cat <<PROGRAM
#!/bin/sh
# program $1
if [ "\$2" != form ] && [ -f '$WORK/cut' ]; then
  read -r how when <'$WORK/cut'
  rm '$WORK/cut'
  calls='?rename,?renameat,?renameat2'
  exec strace -f -qq -o /dev/null -e "trace=\$calls" \\
    -e "inject=\$calls:\$how:when=\$when" '$REAL_PROGRAM' "\$@"
fi
exec '$REAL_PROGRAM' "\$@"
PROGRAM
}

sum() { sha256sum <"$1" | cut -d ' ' -f 1; }

# A commit with programs built from it, as ci/build-release.sh leaves them.
build() { # <version>
  echo "$1" >"$REPO/version"
  g add -A
  g commit -q -m "version $1"
  COMMIT="$(g rev-parse HEAD)"
  mkdir -p "$REPO/target/release"
  # New files, as a linker writes them: the installed ones are copies.
  rm -f "$REPO/target/release/mimir" "$REPO/target/release/mimir-hook"
  program "$1" >"$REPO/target/release/mimir"
  chmod 0700 "$REPO/target/release/mimir"
  echo "hook $1" >"$REPO/target/release/mimir-hook"
  echo "licence texts $1" >"$REPO/target/release/mimir-third-party-licenses.txt"
  stamp_build
}
stamp_build() {
  printf 'commit %s\nbuilt_at 1\nmimir %s\nmimir-hook %s\n' "$COMMIT" \
    "$(sum "$REPO/target/release/mimir")" "$(sum "$REPO/target/release/mimir-hook")" \
    >"$REPO/target/release/mimir-build.txt"
  printf 'third-party-licenses %s\n' \
    "$(sum "$REPO/target/release/mimir-third-party-licenses.txt")" \
    >>"$REPO/target/release/mimir-build.txt"
}
# The same, and its check was green.
release() { # <version>
  build "$1"
  checked whole
}
checked() { # <extent>
  printf '%s 1 %s\n' "$(clean "$REPO/ci/tree-hash.sh")" "$1" >>"$REPO/target/check-ok"
}

# Whether this version is installed, whole.
version_is_whole() { # <version> <commit>
  run --verify
  ended_well && said "Installiert ist der Commit $2." \
    && runs_version "$BIN/mimir" "$1" && holds "$BIN/mimir-hook" "hook $1"
}
# Whether nothing is left beside the files that an interrupted run made.
no_leftovers() {
  [ -z "$(find "$H" \( -name '.mimir-install.*' -o -name 'draft.*' -o -name transaction \
    -o -name finished -o -name previous.old -o -name '*.new' \) -print -quit)" ]
}

# --- First of all: the home is the made-up one -----------------------------

world
home_seen="$(clean bash -c 'printf %s "$HOME"')"
if [ "$home_seen" != "$WORK/home" ] || [ "$home_seen" = "$REAL_HOME" ]; then
  echo "FAIL  the home of this test is not the temporary one: $home_seen"
  exit 1
fi
echo "PASS  the home of this test is the temporary one"
