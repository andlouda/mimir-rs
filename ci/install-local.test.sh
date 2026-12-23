#!/usr/bin/env bash
# Tests ci/install-local.sh and the stamps it asks for (ci/check.sh,
# ci/tree-hash.sh, ci/build-release.sh) on a made-up repository with made-up
# programs and a made-up home. The user's own home is never named to any of
# them: every program starts with an empty environment and the HOME of the
# test. Needs no build. `cargo test` runs it
# (crates/mimir-core/tests/installed.rs).
#
# Usage: ci/install-local.test.sh
#
# With MIMIR_TEST_MANIFEST_TO set, the manifest of the first installation is
# copied there, for the test of the program that reads it.
#
# Most functions here are called through `check`, and some texts are meant
# for another shell:
# shellcheck disable=SC2317,SC2016
set -u
umask 022
unset CDPATH

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REAL_HOME="${HOME:-}"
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
  cp "$HERE/install-local.sh" "$HERE/tree-hash.sh" "$HERE/check.sh" \
    "$HERE/tidy-target.sh" "$HERE/build-release.sh" "$REPO/ci/"
  cp -r "$HERE/install" "$REPO/ci/"
  echo 'target/' >"$REPO/.gitignore"
  g init -q
  TEST_PATH=''
  EXTRA=()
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
  echo "program $1" >"$REPO/target/release/mimir"
  echo "hook $1" >"$REPO/target/release/mimir-hook"
  stamp_build
}
stamp_build() {
  printf 'commit %s\nbuilt_at 1\nmimir %s\nmimir-hook %s\n' "$COMMIT" \
    "$(sum "$REPO/target/release/mimir")" "$(sum "$REPO/target/release/mimir-hook")" \
    >"$REPO/target/release/mimir-build.txt"
}
# The same, and its check was green.
release() { # <version>
  build "$1"
  printf '%s 1\n' "$(clean "$REPO/ci/tree-hash.sh")" >>"$REPO/target/check-ok"
}

# Whether this version is installed, whole.
version_is_whole() { # <version> <commit>
  run --verify
  ended_well && said "Installiert ist der Commit $2." \
    && holds "$BIN/mimir" "program $1" && holds "$BIN/mimir-hook" "hook $1"
}
# Whether nothing is left beside the files that an interrupted run made.
no_leftovers() {
  [ -z "$(find "$H" \( -name '.mimir-install.*' -o -name 'draft.*' -o -name transaction \
    -o -name finished -o -name previous.old -o -name manifest.new \) -print -quit)" ]
}

# --- First of all: the home is the made-up one -----------------------------

world
home_seen="$(clean bash -c 'printf %s "$HOME"')"
if [ "$home_seen" != "$WORK/home" ] || [ "$home_seen" = "$REAL_HOME" ]; then
  echo "FAIL  the home of this test is not the temporary one: $home_seen"
  exit 1
fi
echo "PASS  the home of this test is the temporary one"

# --- A first installation --------------------------------------------------

outside() {
  (cd "$WORK" && find . -path ./home -prune -o -path ./repo/.git -prune -o -type f -print0 \
    | sort -z | xargs -0 sha256sum)
}
world
release 1
before="$(outside)"
run
check "a first installation ends well" ended_well
check "it says the commit" said "Commit $COMMIT"
check "it says the sum of the program" said "$(sum "$BIN/mimir")  $BIN/mimir"
check "the program is there" holds "$BIN/mimir" "program 1"
check "the hook is there" holds "$BIN/mimir-hook" "hook 1"
check "the program may be run by all and written by the user" has_mode "$BIN/mimir" 755
check "so may the hook" has_mode "$BIN/mimir-hook" 755
check "the entry of the menu may be read" has_mode "$ENTRY" 644
check "the entry names the program by its path" grep -qxF "Exec=\"$BIN/mimir\"" "$ENTRY"
check "the icon is the one of the repository" cmp -s "$ICON" "$HERE/install/io.github.andlouda.Mimir.svg"
check "so is the description" cmp -s "$INFO" "$HERE/install/io.github.andlouda.Mimir.metainfo.xml"
check "the manifest lies in a directory for the user alone" has_mode "$INSTALL" 700
check "the manifest names the commit" grep -qF "\"commit\": \"$COMMIT\"" "$INSTALL/manifest.json"
check "the manifest names five files" [ "$(grep -c '"path"' "$INSTALL/manifest.json")" = 5 ]
check "there is no version before" gone "$INSTALL/previous"
check "nothing is left over" no_leftovers
check "nothing outside the home was written" [ "$before" = "$(outside)" ]
check "it warns that the directory is not in PATH" said "steht nicht in PATH"
if [ -n "${MIMIR_TEST_MANIFEST_TO:-}" ]; then
  cp "$INSTALL/manifest.json" "$MIMIR_TEST_MANIFEST_TO"
fi

run --verify
check "verify finds everything as installed" ended_well
run
check "the same version again changes nothing" said "schon installiert"
check "and makes no version before" gone "$INSTALL/previous"

printf 'x' >>"$BIN/mimir-hook"
run --verify
check "verify ends with 1 when a byte changed" refused
check "and names the file" said "ANDERS  $BIN/mimir-hook hat einen anderen Inhalt"
printf 'hook 1\n' >"$BIN/mimir-hook"
chmod 0777 "$BIN/mimir"
run --verify
check "verify finds other rights" said "ANDERS  $BIN/mimir hat die Rechte 0777"
chmod 0755 "$BIN/mimir"
mv "$ICON" "$WORK/icon"
run --verify
check "verify finds a missing file" said "ANDERS  $ICON fehlt"
ln -s "$WORK/icon" "$ICON"
run --verify
check "verify finds a link in the place of a file" said "ANDERS  $ICON ist ein Link"

# --- Update, rollback, and forward again -----------------------------------

world
release 1
one="$COMMIT"
run
release 2
two="$COMMIT"
run
check "an update ends well" ended_well
check "the update is whole" version_is_whole 2 "$two"
check "the version before is kept" said "Die vorige Version ist der Commit $one."
release 3
three="$COMMIT"
run
check "a second update is whole" version_is_whole 3 "$three"
check "one version before is kept, the last one" said "Die vorige Version ist der Commit $two."
check "it is the only copy" \
  [ "$(grep -rlE '^program ' "$INSTALL" | wc -l)" = 1 ]
run --rollback
check "rollback ends well" ended_well
check "rollback brings the version before" version_is_whole 2 "$two"
run --rollback
check "a second rollback goes forward again" version_is_whole 3 "$three"
check "nothing is left over after all of this" no_leftovers

for file in "$INSTALL"/previous/content/*; do printf 'x' >>"$file"; done
run --verify
check "verify finds a damaged version before" refused
run --rollback
check "a damaged version before is not installed" refused
check "the installed files are untouched" holds "$BIN/mimir" "program 3"
check "and nothing is left over" no_leftovers

# --- A running program is not cut off --------------------------------------

world
build 1
cp "$(command -v sleep)" "$REPO/target/release/mimir"
stamp_build
printf '%s 1\n' "$(clean "$REPO/ci/tree-hash.sh")" >>"$REPO/target/check-ok"
run
"$BIN/mimir" 300 &
SLEEPER=$!
inode="$(stat -c '%i' "$BIN/mimir")"
# Until the shell has become the program.
for _ in $(seq 100); do
  [ "$(stat -L -c '%i' "/proc/$SLEEPER/exe" 2>/dev/null)" = "$inode" ] && break
  sleep 0.05
done
release 2
run
check "an update while the program runs ends well" ended_well
check "the program in its place is the new one" holds "$BIN/mimir" "program 2"
check "the running program is still there" kill -0 "$SLEEPER"
check "and runs from its own old file" \
  [ "$(stat -L -c '%i' "/proc/$SLEEPER/exe")" = "$inode" ]
kill "$SLEEPER"
wait "$SLEEPER" 2>/dev/null
SLEEPER=''

# --- Interrupted halfway ---------------------------------------------------

# A `mv` that fails, or kills the installer as a power cut would, at the
# n-th call. The installer itself has no switch for this.
make_shim() {
  mkdir -p "$WORK/shims"
  cat >"$WORK/shims/mv" <<'SHIM'
#!/bin/sh
count=$(cat "$MV_COUNT" 2>/dev/null || echo 0)
count=$((count + 1))
echo "$count" >"$MV_COUNT"
if [ "$count" = "$MV_STOP" ]; then
  if [ "$MV_HOW" = kill ]; then kill -KILL "$PPID"; fi
  exit 1
fi
exec /usr/bin/mv "$@"
SHIM
  chmod +x "$WORK/shims/mv"
}
run_stopped() { # <call of mv> <fail or kill> <arguments...>
  local stop="$1" how="$2"
  shift 2
  rm -f "$WORK/count"
  TEST_PATH="$WORK/shims:$SYSTEM_PATH"
  EXTRA=(MV_COUNT="$WORK/count" MV_STOP="$stop" MV_HOW="$how")
  run "$@"
  TEST_PATH=''
  EXTRA=()
}

world
make_shim
release 1
one="$COMMIT"
run
release 2
run_stopped 99 fail
check "an update takes five renames; the tests below stop at each" holds "$WORK/count" 5
for how in fail kill; do
  for stop in 1 2 3 4 5; do
    world
    make_shim
    release 1
    one="$COMMIT"
    run
    release 2
    run_stopped "$stop" "$how"
    check "stopped at rename $stop ($how): the run fails" [ "$STATUS" -ne 0 ]
    if [ "$how" = kill ]; then
      # The next run that changes anything first brings the old state back.
      run --rollback
      check "stopped at rename $stop ($how): there is no half version" said "keine vorige Version"
    fi
    check "stopped at rename $stop ($how): the old version is whole" version_is_whole 1 "$one"
    check "stopped at rename $stop ($how): nothing is left over" no_leftovers
    run
    check "stopped at rename $stop ($how): the next run installs" holds "$BIN/mimir" "program 2"
  done
done

# With a version before there is one rename more, and it stays the same.
for stop in 5 6; do
  world
  make_shim
  release 1
  one="$COMMIT"
  run
  release 2
  two="$COMMIT"
  run
  release 3
  run_stopped "$stop" fail
  check "stopped at rename $stop of a second update: version 2 is whole" version_is_whole 2 "$two"
  check "stopped at rename $stop of a second update: version 1 is still the one before" \
    said "Die vorige Version ist der Commit $one."
done

world
make_shim
release 1
run_stopped 4 fail
check "a first installation that fails leaves an empty home" is_empty "$H"

world
release 1
one="$COMMIT"
run
release 2
chmod 0500 "$DATA/metainfo"
run
check "a directory that cannot be written: refused" refused
chmod 0700 "$DATA/metainfo"
check "and the old version is whole" version_is_whole 1 "$one"
check "and nothing is left over" no_leftovers

# --- What is refused -------------------------------------------------------

world
release 1
echo new >"$REPO/new-file"
run
check "a tree with changes is refused" refused
check "and says why" said "Änderungen, die in keinem Commit stehen"
check "and the home stays empty" is_empty "$H"

world
build 1
run
check "a commit without a green check is refused" refused
check "and says what to do" said "Erst: ci/check.sh"
check "and the home stays empty" is_empty "$H"

world
release 1
echo other >"$REPO/target/release/mimir"
run
check "a program that is not the built one is refused" refused
check "and says so" said "Prüfsumme anders"
release 2
COMMIT="$(g rev-parse HEAD~1)"
stamp_build
run
check "programs of another commit are refused" refused
rm "$REPO/target/release/mimir-build.txt"
run
check "programs of an unknown commit are refused" refused
check "and the home stays empty" is_empty "$H"

world
release 1
mkdir -p "$BIN" "$WORK/elsewhere"
echo mine >"$WORK/elsewhere/program"
ln -s "$WORK/elsewhere/program" "$BIN/mimir"
run
check "a link in the place of the program is refused" refused
check "and what it leads to is untouched" holds "$WORK/elsewhere/program" mine
rm "$BIN/mimir"
rmdir "$BIN"
ln -s "$WORK/elsewhere" "$BIN"
run
check "a link in the place of the directory is refused" refused
check "and nothing is written where it leads" [ "$(ls "$WORK/elsewhere")" = program ]
rm "$BIN"
mkdir "$BIN" "$BIN/mimir"
run
check "a directory in the place of the program is refused" refused

world
release 1
mkdir -p "$BIN"
echo mine >"$BIN/mimir"
run
check "a file of somebody else is refused" refused
check "and stays as it is" holds "$BIN/mimir" mine
check "and nothing else was installed" gone "$ENTRY"
run --force
check "also with --force" refused
cp "$REPO/target/release/mimir" "$BIN/mimir"
run
check "a file with the very same content is taken" ended_well

release 2
echo changed >"$BIN/mimir"
run
check "an installed file that was changed is not replaced" refused
check "and stays as it is" holds "$BIN/mimir" changed
run --force
check "with --force it is" holds "$BIN/mimir" "program 2"

world
release 1
mkdir -p "$BIN"
chmod 0777 "$BIN"
run
check "a directory of programs that all may write to is refused" refused
chmod 0775 "$BIN"
run
check "one that the group may write to is taken" ended_well
check "with a warning" said "dürfen auch andere schreiben"

world
release 1
EXTRA=(XDG_DATA_HOME="$WORK/run/data")
run
check "a data directory outside the home is refused" refused
check "and nothing is written there" is_empty "$WORK/run"
EXTRA=(XDG_DATA_HOME="$H/../home/data")
run
check "a path with .. is refused" refused
EXTRA=(XDG_DATA_HOME=relative)
run
check "a relative XDG directory counts as none" there "$ENTRY"
EXTRA=()
run --with-data
check "--with-data without --uninstall is a wrong call" [ "$STATUS" = 2 ]

# A home with characters that mean something in a desktop entry.
world
H="$WORK/ho me\$x%y"
mkdir "$H"
places
release 1
run
check "a home with special characters is taken" ended_well
check "and its path is escaped in the entry" \
  grep -qxF "Exec=\"$WORK/ho me\\\\\$x%%y/.local/bin/mimir\"" "$ENTRY"

# --- PATH ------------------------------------------------------------------

world
release 1
TEST_PATH="$BIN:$SYSTEM_PATH"
run
check "no warning when the directory is in PATH" not_said "in PATH"
mkdir "$WORK/other"
printf '#!/bin/sh\n' >"$WORK/other/mimir"
chmod +x "$WORK/other/mimir"
TEST_PATH="$WORK/other:$BIN:$SYSTEM_PATH"
run
check "a warning when another mimir comes first" said "startet $WORK/other/mimir"
TEST_PATH=''

# --- Removing --------------------------------------------------------------

world
release 1
run
release 2
run
run --uninstall
check "uninstall ends well" ended_well
check "a home that was empty is empty again" is_empty "$H"
run --uninstall
check "a second uninstall has nothing to do" said "Es ist nichts installiert"
run --verify
check "verify without an installation ends with 1" refused

world
release 1
run
echo mine >"$BIN/other"
echo mine >"$DATA/applications/other.desktop"
mkdir -p "$DATA/mimir-rs" "$DATA/mimir-rs-dev"
echo data >"$DATA/mimir-rs/entry"
echo data >"$DATA/mimir-rs-dev/entry"
echo changed >"$BIN/mimir-hook"
run --uninstall
check "uninstall removes the program" gone "$BIN/mimir"
check "a changed file is named" said "$BIN/mimir-hook wurde seit der Installation verändert"
check "and stays" holds "$BIN/mimir-hook" changed
check "a file of somebody else stays" holds "$BIN/other" mine
check "also beside the entry" holds "$DATA/applications/other.desktop" mine
check "the data stays" holds "$DATA/mimir-rs/entry" data
check "a directory that is empty now is gone" gone "$DATA/metainfo"

world
release 1
run
echo changed >"$BIN/mimir-hook"
run --uninstall --force
check "with --force a changed file goes too" is_empty "$H"

# A manifest somebody changed cannot make the script remove anything else.
world
release 1
run
echo mine >"$BIN/other"
sed -i "s|$BIN/mimir-hook|$BIN/other|; s|$(sum "$BIN/mimir-hook")|$(sum "$BIN/other")|" \
  "$INSTALL/manifest.json"
run --uninstall
check "a manifest with a foreign path is refused" refused
check "and the foreign file stays" holds "$BIN/other" mine

# The data: only at a terminal, only after the word.
data_world() {
  world
  release 1
  run
  local directory
  for directory in "$DATA/mimir-rs" "$DATA/mimir-rs-vault" "$DATA/mimir-rs-record" \
    "$DATA/mimir-rs-dev" "$H/.config/mimir-rs" "$H/.local/state/mimir-rs"; do
    mkdir -p "$directory"
    echo data >"$directory/entry"
  done
}
at_a_terminal() { # <what is typed>
  # `script` gives the installer a terminal of its own.
  {
    printf '#!/bin/bash\nexec env -i HOME=%q PATH=%q XDG_RUNTIME_DIR=%q %q --uninstall --with-data\n' \
      "$H" "$SYSTEM_PATH" "$WORK/run" "$REPO/ci/install-local.sh"
  } >"$WORK/ask"
  chmod +x "$WORK/ask"
  OUT="$(printf '%s\n' "$1" | (cd "$WORK" && script -qec ./ask /dev/null) 2>&1)"
  STATUS=$?
}
data_world
run --uninstall --with-data
check "--with-data without a terminal is refused" refused
check "and nothing is removed, no data" holds "$DATA/mimir-rs/entry" data
check "and no program" holds "$BIN/mimir" "program 1"
if command -v script >/dev/null 2>&1; then
  at_a_terminal nein
  check "another word is refused" refused
  check "and no data is removed" holds "$DATA/mimir-rs-vault/entry" data

  # A Mimir that runs has a socket in its runtime directory. The path of a
  # socket has at most 107 bytes.
  socket="$WORK/run/mimir-rs/hook.sock"
  if command -v python3 >/dev/null 2>&1 && [ "${#socket}" -le 107 ]; then
    mkdir -p "$WORK/run/mimir-rs"
    python3 -c 'import socket, sys, time
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen()
time.sleep(300)' "$socket" &
    SOCKET_HOLDER=$!
    for _ in $(seq 100); do
      grep -qF "$socket" /proc/net/unix && break
      sleep 0.05
    done
    at_a_terminal LOESCHEN
    check "while Mimir runs its data is not removed" said "Mimir läuft noch"
    check "and it is still there" holds "$DATA/mimir-rs/entry" data
    kill "$SOCKET_HOLDER"
    wait "$SOCKET_HOLDER" 2>/dev/null
    SOCKET_HOLDER=''
  else
    echo "SKIP  data of a running Mimir: no python3, or the path is too long for a socket"
  fi

  at_a_terminal LOESCHEN
  check "the right word is taken" ended_well
  check "the data is gone" gone "$DATA/mimir-rs"
  check "the vault is gone" gone "$DATA/mimir-rs-vault"
  check "the record is gone" gone "$DATA/mimir-rs-record"
  check "the settings are gone" gone "$H/.config/mimir-rs"
  check "the state is gone" gone "$H/.local/state/mimir-rs"
  check "the data of another instance stays" holds "$DATA/mimir-rs-dev/entry" data
  check "the program is gone" gone "$BIN/mimir"
else
  echo "SKIP  --with-data at a terminal: script is not installed"
fi

# --- One run at a time -----------------------------------------------------

world
release 1
run
release 2
exec 9>>"$INSTALL/lock"
flock 9
run
check "a second run at the same time is refused" said "ein anderer Lauf"
check "and changes nothing" holds "$BIN/mimir" "program 1"
exec 9>&-

# --- The stamps ------------------------------------------------------------

# A cargo that builds and tests nothing, and does what CARGO_DOES says.
fake_cargo() {
  mkdir -p "$WORK/shims"
  cat >"$WORK/shims/cargo" <<'SHIM'
#!/bin/sh
case "$1" in
  test)
    if [ "${CARGO_DOES:-}" = edit ]; then echo changed >>version; fi
    echo "running 1 test"
    if [ "${CARGO_DOES:-}" = fail ]; then
      echo "test result: FAILED. 0 passed; 1 failed; 0 ignored"
      exit 101
    fi
    echo "test result: ok. 1 passed; 0 failed; 0 ignored"
    ;;
  build)
    mkdir -p target/release
    echo program >target/release/mimir
    echo hook >target/release/mimir-hook
    ;;
esac
SHIM
  chmod +x "$WORK/shims/cargo"
}
run_script() { # <script of the repository>
  OUT="$(clean "$REPO/ci/$1" 2>&1 </dev/null)"
  STATUS=$?
}
stamped() { grep -q "^$(g rev-parse 'HEAD^{tree}') " "$REPO/target/check-ok" 2>/dev/null; }
not_stamped() { ! stamped; }

world
fake_cargo
build 1
TEST_PATH="$WORK/shims:$SYSTEM_PATH"
echo more >"$REPO/new-file"
run_script check.sh
check "a green check ends well" ended_well
check "it does not touch the index" g diff --cached --quiet
check "it is not the check of the commit before the change" not_stamped
g add -A
g commit -q -m "what was checked"
check "it counts for the commit made from it" stamped
echo even-more >"$REPO/new-file"
g commit -q -a -m "what was not checked"
check "and not for the next one" not_stamped
EXTRA=(CARGO_DOES=fail)
run_script check.sh
check "a check that fails ends so" [ "$STATUS" -ne 0 ]
check "and leaves no stamp" not_stamped
EXTRA=(CARGO_DOES=edit)
run_script check.sh
check "a tree that changed during its check gets no stamp" not_stamped
check "and the check says so" said "changed during the check"
EXTRA=()
run_script build-release.sh
check "a release is not built from a tree with changes" refused
g checkout -q -- version
for _ in $(seq 25); do echo "0000 1" >>"$REPO/target/check-ok"; done
run_script check.sh
check "the last twenty stamps are kept" [ "$(wc -l <"$REPO/target/check-ok")" = 20 ]
run_script build-release.sh
check "a release is built from a clean tree" ended_well
run
check "and what both scripts left is installed" ended_well
check "with the program that was built" holds "$BIN/mimir" program
TEST_PATH=''

echo "install-local: $FAILS failed"
[ "$FAILS" -eq 0 ]
