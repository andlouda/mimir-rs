#!/usr/bin/env bash
# Tests ci/install-local.sh with the real `mimir install-files` on a made-up
# repository and a made-up home (ci/install-test-lib.sh). What the installer
# asks of a commit and its programs is tested in ci/install-stamps.test.sh.
# `cargo test` runs both (crates/mimir-ui/tests/install_files.rs).
#
# Usage: MIMIR_TEST_PROGRAM=<a built mimir> ci/install-local.test.sh
#
# With MIMIR_TEST_MANIFEST_TO set, the manifest of the first installation is
# copied there, for the test of the program that reads it.
#
# shellcheck source=ci/install-test-lib.sh
. "$(dirname "${BASH_SOURCE[0]}")/install-test-lib.sh"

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
check "the program is there" runs_version "$BIN/mimir" 1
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
  [ "$(grep -rlE '^# program ' "$INSTALL" | wc -l)" = 1 ]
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
check "the installed files are untouched" runs_version "$BIN/mimir" 3
check "and nothing is left over" no_leftovers

# --- A running program is not cut off --------------------------------------

# The hook stands for both: it is the one that is not also needed to
# install.
world
build 1
cp "$(command -v sleep)" "$REPO/target/release/mimir-hook"
stamp_build
checked whole
run
"$BIN/mimir-hook" 300 &
SLEEPER=$!
inode="$(stat -c '%i' "$BIN/mimir-hook")"
# Until the shell has become the program.
for _ in $(seq 100); do
  [ "$(stat -L -c '%i' "/proc/$SLEEPER/exe" 2>/dev/null)" = "$inode" ] && break
  sleep 0.05
done
release 2
run
check "an update while the program runs ends well" ended_well
check "the program in its place is the new one" holds "$BIN/mimir-hook" "hook 2"
check "the running program is still there" kill -0 "$SLEEPER"
check "and runs from its own old file" \
  [ "$(stat -L -c '%i' "/proc/$SLEEPER/exe")" = "$inode" ]
kill "$SLEEPER"
wait "$SLEEPER" 2>/dev/null
SLEEPER=''

# --- Interrupted halfway ---------------------------------------------------

# Every step that counts is a rename. strace has the n-th one fail as on a
# full disk, or kills the program there: the real program, which has no
# switch for this. A run that ends well had fewer renames than that. What
# happens when the script is killed as well, as by a power cut, is tested in
# crates/mimir-core/src/installer/installer_tests.rs, for every step.
run_cut() { # <error=ENOSPC or signal=KILL> <rename> <arguments...>
  echo "$1 $2" >"$WORK/cut"
  shift 2
  run "$@"
  rm -f "$WORK/cut"
}
no_files() { [ -z "$(find "$1" ! -type d -print -quit)" ]; }

if strace -qq -o /dev/null true 2>/dev/null; then
  for how in error=ENOSPC signal=KILL; do
    # An update, without and with a version before it.
    for before in no yes; do
      stop=1
      while [ "$stop" -le 20 ]; do
        world
        if [ "$before" = yes ]; then
          release 0
          zero="$COMMIT"
          run
        fi
        release 1
        one="$COMMIT"
        run
        release 2
        run_cut "$how" "$stop"
        if [ "$STATUS" = 0 ]; then break; fi
        what="$how at rename $stop, version before: $before"
        check "$what: the old version is whole" version_is_whole 1 "$one"
        if [ "$before" = yes ]; then
          check "$what: so is the one before it" said "Die vorige Version ist der Commit $zero."
        fi
        check "$what: nothing is left over" no_leftovers
        run
        check "$what: the next run installs" runs_version "$BIN/mimir" 2
        stop=$((stop + 1))
      done
      # Two programs, the manifest, and the two that begin and end a change.
      check "$how, version before: $before: at least five renames were cut" \
        [ "$stop" -gt 5 ]
      check "$how, version before: $before: and the last run ended well" ended_well
    done

    # A first installation leaves nothing.
    stop=1
    while [ "$stop" -le 40 ]; do
      world
      release 1
      run_cut "$how" "$stop"
      if [ "$STATUS" = 0 ]; then break; fi
      if [ "$how" = signal=KILL ]; then
        # The directories it had no time to write down stay, empty.
        check "a first installation, $how at rename $stop: no file stays" no_files "$H"
      else
        check "a first installation, $how at rename $stop: the home is empty" is_empty "$H"
      fi
      stop=$((stop + 1))
    done
    check "a first installation, $how: every rename was cut once" ended_well
  done
else
  echo "SKIP  interrupted halfway: strace is not installed, or may not trace"
fi

world
release 1
one="$COMMIT"
run
release 2
chmod 0500 "$BIN"
run
check "a directory that cannot be written: refused" refused
chmod 0700 "$BIN"
check "and the old version is whole" version_is_whole 1 "$one"
check "and nothing is left over" no_leftovers

# --- What is refused -------------------------------------------------------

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
check "with --force it is" runs_version "$BIN/mimir" 2

# Whoever may write into a directory on the way may exchange what is in it.
for mode in 0775 0757 1777; do
  for part in . .local .local/bin .local/share .local/share/applications; do
    world
    release 1
    mkdir -p "$BIN" "$DATA/applications"
    chmod "$mode" "$H/$part"
    run
    check "$part with the rights $mode is refused" refused
    check "and says why" said "dürfen auch andere schreiben"
    check "and nothing was installed" no_files "$H"
    # The line it gives is the way out.
    line="$(grep -o "chmod go-w -- '.*'" <<<"$OUT")"
    sh -c "$line"
    run
    check "after its line of chmod it installs" ended_well
  done
done
world
release 1
run
chmod 0775 "$DATA/metainfo"
run --verify
check "verify names a directory that others may write into" \
  said "ANDERS  In $DATA/metainfo dürfen auch andere schreiben"
run --uninstall
check "from such a directory nothing is removed" refused
check "and everything is still there" runs_version "$BIN/mimir" 1

world
release 1
mkdir -p "$BIN"
if setfacl -m u:nobody:rwx "$BIN" 2>/dev/null; then
  run
  check "a right to write in an access list is refused too" said "dürfen auch andere schreiben"
  chmod go-w "$BIN"
  run
  check "and the same chmod takes it away" ended_well
else
  echo "SKIP  access lists: no setfacl, or the file system has none"
fi

# A pipe in the place of a file holds up whoever opens it.
world
release 1
mkdir -p "$INSTALL"
mkfifo "$INSTALL/lock"
OUT="$(clean timeout 60 "$REPO/ci/install-local.sh" 2>&1 </dev/null)"
STATUS=$?
check "a pipe in the place of the lock is refused at once" refused
check "and says so" said "keine gewöhnliche Datei"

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
RUNTIME="XDG_RUNTIME_DIR=$(printf %q "$WORK/run")"
at_a_terminal() { # <what is typed>
  # `script` gives the installer a terminal of its own.
  {
    printf '#!/bin/bash\nexec env -i HOME=%q PATH=%q %s %q --uninstall --with-data\n' \
      "$H" "$SYSTEM_PATH" "$RUNTIME" "$REPO/ci/install-local.sh"
  } >"$WORK/ask"
  chmod +x "$WORK/ask"
  OUT="$(printf '%s\n' "$1" | (cd "$WORK" && script -qec ./ask /dev/null) 2>&1)"
  STATUS=$?
}
data_world
run --uninstall --with-data
check "--with-data without a terminal is refused" refused
check "and nothing is removed, no data" holds "$DATA/mimir-rs/entry" data
check "and no program" runs_version "$BIN/mimir" 1
# Asked as every test asks (ci/test-programs.txt), not with a probe of this
# script: a missing program is then missing for ci/check.sh as well.
if [ -n "$(found_test_program script)" ]; then
  at_a_terminal nein
  check "another word is refused" refused
  check "and no data is removed" holds "$DATA/mimir-rs-vault/entry" data

  # A Mimir that runs has a socket in its runtime directory. The path of a
  # socket has at most 107 bytes.
  socket="$WORK/run/mimir-rs/hook.sock"
  python="$(found_test_program python3)"
  if [ -n "$python" ] && [ "${#socket}" -le 107 ]; then
    mkdir -p "$WORK/run/mimir-rs"
    "$python" -c 'import socket, sys, time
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

  # Whatever cannot be told counts as a Mimir that runs.
  usual="$RUNTIME"
  RUNTIME=''
  at_a_terminal LOESCHEN
  check "without a runtime directory no data is removed" refused
  check "and says why" said "nicht festzustellen"
  check "and it is still there" holds "$DATA/mimir-rs-vault/entry" data
  check "and so is the program" runs_version "$BIN/mimir" 1
  RUNTIME="$usual"

  # The lock of a Mimir that runs, without any socket.
  # shellcheck disable=SC2094
  (
    exec 8>>"$H/.local/state/mimir-rs/run.lock"
    flock 8
    exec sleep 300
  ) &
  SOCKET_HOLDER=$!
  for _ in $(seq 100); do
    [ -e "$H/.local/state/mimir-rs/run.lock" ] \
      && ! flock -n "$H/.local/state/mimir-rs/run.lock" true && break
    sleep 0.05
  done
  at_a_terminal LOESCHEN
  check "while a Mimir holds its lock no data is removed" said "Mimir läuft noch"
  check "and it is still there" holds "$DATA/mimir-rs/entry" data
  kill "$SOCKET_HOLDER"
  wait "$SOCKET_HOLDER" 2>/dev/null
  SOCKET_HOLDER=''

  at_a_terminal LOESCHEN
  check "the right word is taken" ended_well
  check "it names what stays in the keyring" said "application=mimir"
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
check "a second run at the same time is refused" said "anderer Lauf"
check "and changes nothing" runs_version "$BIN/mimir" 1
exec 9>&-

echo "install-local: $FAILS failed"
[ "$FAILS" -eq 0 ]
