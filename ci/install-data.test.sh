#!/usr/bin/env bash
# Tests what ci/install-local.sh --uninstall --with-data does with the data of
# the user, with the real `mimir install-files` on a made-up repository and a
# made-up home (ci/install-test-lib.sh).
# `cargo test` runs it (crates/mimir-ui/tests/install_files.rs).
#
# Usage: MIMIR_TEST_PROGRAM=<a built mimir> ci/install-data.test.sh
#
# The installer removes no data while a socket of Mimir or of its tmux server
# is in the kernel's list, and that list is one of the whole machine: a Mimir
# the developer runs would fail every test here, rightly. So this script runs
# in a network of its own, whose list holds its own sockets alone. The other
# scripts of the installer do not: in the namespace of users that this needs,
# only the caller's id exists, and the test of access lists could not run.
if [ "${1:-}" != --in-own-network ]; then
  alone=(unshare --user --map-current-user --net)
  if ! "${alone[@]}" true 2>/dev/null; then
    echo "SKIP  what --with-data removes: unshare makes no network of its own here"
    exit 0
  fi
  exec "${alone[@]}" bash "${BASH_SOURCE[0]}" --in-own-network
fi
shift

# shellcheck source=ci/install-test-lib.sh
. "$(dirname "${BASH_SOURCE[0]}")/install-test-lib.sh"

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
  echo data >"$DATA/mimir-rs-record.limits.json"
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
  check "and what its limits left out" gone "$DATA/mimir-rs-record.limits.json"
  check "the settings are gone" gone "$H/.config/mimir-rs"
  check "the state is gone" gone "$H/.local/state/mimir-rs"
  check "the data of another instance stays" holds "$DATA/mimir-rs-dev/entry" data
  check "the program is gone" gone "$BIN/mimir"
else
  echo "SKIP  --with-data at a terminal: script is not installed"
fi

echo "install-data: $FAILS failed"
[ "$FAILS" -eq 0 ]
