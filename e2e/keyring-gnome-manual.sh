#!/usr/bin/env bash
# MANUAL. Never run by ci/check.sh, e2e/run.sh or any test: somebody starts
# it by hand, once, before the system keyring is switched on by default
# (docs/BLOCKED.md, "System-Schlüsselbund: nach der Prüfung", VK-M4).
#
# What it is for: Mimir's client of the Secret Service API
# (crates/mimir-core/src/keyring_system.rs) has only ever spoken to a
# stand-in that uses Mimir's own code for the encrypted session. This runs
# it against a real gnome-keyring-daemon: more than a thousand sessions (a
# shared secret with a zero byte in front comes about once in 256, and a
# client that pads it wrongly fails exactly then), keeping, reading,
# listing, replacing and forgetting.
#
# Why it cannot touch anything of the user (finding KR-M3): the bus, the
# keyring daemon and the test all run in one sandbox of bwrap that is built
# from nothing. What is not named below does not exist in there:
# - of the machine's files /usr, the list of users and groups, and the cache
#   of the linker, all read-only; the test program, read-only; this script,
#   read-only;
# - no home of the user: an own HOME, new and in memory. Where the user's
#   keyrings and the user's runtime directory (session bus, control socket
#   of the real keyring) would be are empty file systems in memory;
# - no variable of the caller's environment (--clearenv);
# - no network, and no process of the machine to be seen or signalled
#   (own namespaces). Everything started in there ends with the sandbox,
#   also what this script does not know of.
# So the script neither reads nor compares any directory of the user: there
# is nothing to compare. Without bwrap it refuses to start.
#
# Outside the sandbox runs only cargo, which builds the test and does not
# start it, with an environment that names no bus and no runtime directory.
#
# Not covered, and to be tried by hand in a desktop session of a test user
# (never the owner's): the keyring's own question when it is locked (this
# bus has no prompter), KWallet, and KeePassXC with a locked database.
#
# Written without being run (the writer may start no programs): read it
# before the first run.
#
# Usage: e2e/keyring-gnome-manual.sh [rounds]     (default 1200)
set -euo pipefail

BWRAP=/usr/bin/bwrap
DBUS_DAEMON=/usr/bin/dbus-daemon
DBUS_SEND=/usr/bin/dbus-send
KEYRING_DAEMON=/usr/bin/gnome-keyring-daemon
# The places inside the sandbox. The bus is the one address the test takes
# (crates/mimir-core/tests/keyring_real.rs).
INSIDE=/mimir-keyring-e2e
BUS="$INSIDE/bus/socket"

inside() {
  local rounds="$1" status=0 bus_pid keyring_pid

  # Only in the sandbox made below: its first process is bwrap, and this
  # script lies where only the sandbox has it.
  if [ "$(cat /proc/1/comm)" != bwrap ] || [ "$0" != "$INSIDE/run.sh" ]; then
    echo "REFUSED: this part runs only in the sandbox this script makes" >&2
    exit 2
  fi
  umask 077
  mkdir -m 700 "$INSIDE/bus" "$HOME" "$XDG_RUNTIME_DIR" \
    "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"

  # Not `--session`, and no directory of services: this bus starts nothing.
  cat >"$INSIDE/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$BUS</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONF
  "$DBUS_DAEMON" --config-file="$INSIDE/bus.conf" --nofork >"$INSIDE/bus.log" 2>&1 &
  bus_pid=$!
  for _ in $(seq 1 100); do
    [ -S "$BUS" ] && break
    sleep 0.1
  done
  if [ ! -S "$BUS" ]; then
    echo "the private bus did not come up:" >&2
    tail -n 20 "$INSIDE/bus.log" >&2 || true
    exit 1
  fi

  # A keyring of its own, new, opened with a throwaway password: the daemon
  # reads it from its input and makes the login keyring with it.
  printf 'throwaway-password-of-a-test' >"$INSIDE/password"
  DBUS_SESSION_BUS_ADDRESS="unix:path=$BUS" \
    "$KEYRING_DAEMON" --foreground --unlock --components=secrets \
    <"$INSIDE/password" >"$INSIDE/keyring.log" 2>&1 &
  keyring_pid=$!
  for _ in $(seq 1 100); do
    has_owner && break
    sleep 0.1
  done
  if ! has_owner; then
    echo "the throwaway keyring did not come up:" >&2
    tail -n 20 "$INSIDE/keyring.log" >&2 || true
    exit 1
  fi
  # It took the runtime directory it was given.
  if [ ! -S "$XDG_RUNTIME_DIR/keyring/control" ]; then
    echo "the throwaway keyring has no control socket in $XDG_RUNTIME_DIR: where is it?" >&2
    exit 1
  fi

  # The bound every test program of this project has (CLAUDE.md).
  ulimit -v 4194304
  MIMIR_E2E_KEYRING_BUS="unix:path=$BUS" MIMIR_E2E_KEYRING_ROUNDS="$rounds" \
    "$INSIDE/keyring_real" --ignored --nocapture --test-threads 1 || status=$?
  if [ "$status" -ne 0 ]; then
    echo "What the keyring daemon said:" >&2
    tail -n 20 "$INSIDE/keyring.log" >&2 || true
  fi
  kill "$keyring_pid" "$bus_pid" 2>/dev/null || true
  exit "$status"
}

has_owner() {
  "$DBUS_SEND" --bus="unix:path=$BUS" --print-reply --dest=org.freedesktop.DBus \
    /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner \
    string:org.freedesktop.secrets 2>/dev/null | grep -q 'boolean true'
}

if [ "${1:-}" = --inside ]; then
  inside "${2:?rounds}"
fi

ROUNDS="${1:-1200}"
case "$ROUNDS" in '' | *[!0-9]* | 0) echo "rounds must be a whole number above 0" >&2; exit 2 ;; esac
if [ ! -x "$BWRAP" ]; then
  echo "REFUSED: $BWRAP is not installed. Without it nothing keeps the test away from your own keyring." >&2
  exit 2
fi
for program in "$DBUS_DAEMON" "$DBUS_SEND" "$KEYRING_DAEMON" /usr/bin/python3; do
  if [ ! -x "$program" ]; then
    echo "SKIP: $program is not installed; nothing was tested" >&2
    exit 77
  fi
done
cd "$(dirname "${BASH_SOURCE[0]}")/.."
SCRIPT="$PWD/e2e/keyring-gnome-manual.sh"

# Built, not run. cargo says where the program is.
PROGRAM="$(
  env -i HOME="$HOME" PATH="$HOME/.cargo/bin:/usr/bin:/bin" LANG=C.UTF-8 \
    nice -n 19 cargo test -p mimir-core --features system-keyring --jobs 2 \
    --test keyring_real --no-run --message-format=json \
    | /usr/bin/python3 -I -c '
import json, sys
found = ""
for line in sys.stdin:
    if not line.startswith("{"):
        continue
    said = json.loads(line)
    if said.get("target", {}).get("name") == "keyring_real" and said.get("executable"):
        found = said["executable"]
print(found)'
)"
if [ ! -x "$PROGRAM" ]; then
  echo "the test program was not built" >&2
  exit 1
fi

# Where the user's keyrings and runtime directory are, as text alone: empty
# file systems are laid there in the sandbox. Nothing looks at them here.
HIDDEN_RUNTIME="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
HIDDEN_KEYRINGS="$HOME/.local/share/keyrings"

sandbox=("$BWRAP"
  --unshare-all --die-with-parent --new-session --clearenv
  --ro-bind /usr /usr
  --symlink usr/bin /bin --symlink usr/sbin /sbin --symlink usr/lib /lib)
if [ -e /lib64 ]; then sandbox+=(--symlink usr/lib64 /lib64); fi
sandbox+=(
  --ro-bind-try /etc/ld.so.cache /etc/ld.so.cache
  --ro-bind-try /etc/alternatives /etc/alternatives
  --ro-bind /etc/passwd /etc/passwd
  --ro-bind /etc/group /etc/group
  --ro-bind-try /etc/nsswitch.conf /etc/nsswitch.conf
  --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run
  --perms 0700 --tmpfs "$HIDDEN_RUNTIME"
  --perms 0700 --tmpfs "$HIDDEN_KEYRINGS"
  --perms 0700 --tmpfs "$INSIDE"
  --ro-bind "$SCRIPT" "$INSIDE/run.sh"
  --ro-bind "$PROGRAM" "$INSIDE/keyring_real"
  --setenv PATH /usr/bin:/bin
  --setenv LANG C.UTF-8
  --setenv HOME "$INSIDE/home"
  --setenv XDG_DATA_HOME "$INSIDE/data"
  --setenv XDG_CONFIG_HOME "$INSIDE/config"
  --setenv XDG_CACHE_HOME "$INSIDE/cache"
  --setenv XDG_RUNTIME_DIR "$INSIDE/runtime"
  --chdir "$INSIDE")

status=0
nice -n 19 /usr/bin/timeout --kill-after=10 3600 \
  "${sandbox[@]}" /usr/bin/bash "$INSIDE/run.sh" --inside "$ROUNDS" </dev/null || status=$?
if [ "$status" -ne 0 ]; then
  echo "keyring-gnome-manual: FAILED ($status)" >&2
  exit "$status"
fi
echo "keyring-gnome-manual: ok, $ROUNDS sessions against $(dpkg-query -W gnome-keyring 2>/dev/null || echo gnome-keyring)"
