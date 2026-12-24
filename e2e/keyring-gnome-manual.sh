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
# Nothing of the user is touched:
# - The bus is a dbus-daemon started here, with a configuration written
#   here. The only service it could start is the one file written here,
#   which names the keyring daemon and nothing else. Not `--session`: that
#   reads the service directories of the system.
# - The keyring daemon runs with an empty environment and its own HOME,
#   XDG_DATA_HOME, XDG_CONFIG_HOME, XDG_CACHE_HOME and XDG_RUNTIME_DIR, all
#   in the work directory. XDG_RUNTIME_DIR matters: without it the daemon
#   puts its control socket beside the one of the user's own daemon. Its
#   keyring is new, made here with a throwaway password, and is removed
#   with the work directory.
# - The address of the user's session bus is never used: the test gets the
#   address of this bus in a variable of its own (MIMIR_E2E_KEYRING_BUS),
#   and refuses any address outside a work directory of this script.
# - Before and after, the names, sizes and times of the user's own keyring
#   files are compared (never their contents): the script fails loudly if
#   anything there changed while it ran.
# - Everything started here is stopped by its pid; every wait is bounded.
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

cd "$(dirname "${BASH_SOURCE[0]}")/.."
ROUNDS="${1:-1200}"
case "$ROUNDS" in '' | *[!0-9]* | 0) echo "rounds must be a whole number above 0" >&2; exit 2 ;; esac

DBUS_DAEMON=/usr/bin/dbus-daemon
KEYRING_DAEMON=/usr/bin/gnome-keyring-daemon
for program in "$DBUS_DAEMON" "$KEYRING_DAEMON" /usr/bin/dbus-send; do
  if [ ! -x "$program" ]; then
    echo "SKIP: $program is not installed; nothing was tested" >&2
    exit 77
  fi
done

WORK="$(mktemp -d "${TMPDIR:-/tmp}/mimir-keyring-e2e.XXXXXX")"
chmod 700 "$WORK"
mkdir -m 700 "$WORK/home" "$WORK/data" "$WORK/config" "$WORK/cache" "$WORK/runtime" "$WORK/services"
bus_pid=''
keyring_pid=''
cleanup() {
  [ -n "$keyring_pid" ] && kill "$keyring_pid" 2>/dev/null || true
  [ -n "$bus_pid" ] && kill "$bus_pid" 2>/dev/null || true
  case "$WORK" in */mimir-keyring-e2e.*) rm -rf -- "$WORK" ;; esac
}
trap cleanup EXIT

# The user's own keyring files: names, sizes and times only, as a tripwire.
real_keyrings="${XDG_DATA_HOME:-$HOME/.local/share}/keyrings"
fingerprint() {
  if [ -d "$real_keyrings" ]; then
    find "$real_keyrings" -maxdepth 1 -printf '%f %s %T@\n' 2>/dev/null | sort | sha256sum
  else
    echo none
  fi
}
before="$(fingerprint)"

# The environment of everything started here: nothing of the caller's.
isolated=(env -i
  PATH=/usr/bin:/bin
  HOME="$WORK/home"
  XDG_DATA_HOME="$WORK/data"
  XDG_CONFIG_HOME="$WORK/config"
  XDG_CACHE_HOME="$WORK/cache"
  XDG_RUNTIME_DIR="$WORK/runtime")

cat >"$WORK/services/org.freedesktop.secrets.service" <<SERVICE
[D-BUS Service]
Name=org.freedesktop.secrets
Exec=$KEYRING_DAEMON --foreground --components=secrets
SERVICE

cat >"$WORK/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$WORK/bus</listen>
  <auth>EXTERNAL</auth>
  <servicedir>$WORK/services</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONF

"${isolated[@]}" "$DBUS_DAEMON" --config-file="$WORK/bus.conf" --nofork >"$WORK/bus.log" 2>&1 &
bus_pid=$!
ADDRESS="unix:path=$WORK/bus"
for _ in $(seq 1 100); do
  [ -S "$WORK/bus" ] && break
  sleep 0.1
done
[ -S "$WORK/bus" ] || {
  echo "the private bus did not come up:" >&2
  tail -n 20 "$WORK/bus.log" >&2 || true
  exit 1
}

# A keyring of its own, new, opened with a throwaway password: the daemon
# reads it from its input and makes the login keyring with it.
printf 'throwaway-password-of-a-test' >"$WORK/password"
"${isolated[@]}" DBUS_SESSION_BUS_ADDRESS="$ADDRESS" \
  "$KEYRING_DAEMON" --foreground --unlock --components=secrets \
  <"$WORK/password" >"$WORK/keyring.log" 2>&1 &
keyring_pid=$!

has_owner() {
  "${isolated[@]}" /usr/bin/dbus-send --bus="$ADDRESS" --print-reply --dest=org.freedesktop.DBus \
    /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner string:org.freedesktop.secrets 2>/dev/null \
    | grep -q 'boolean true'
}
for _ in $(seq 1 100); do
  has_owner && break
  sleep 0.1
done
has_owner || {
  echo "the throwaway keyring did not come up:" >&2
  tail -n 20 "$WORK/keyring.log" >&2 || true
  exit 1
}

# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
status=0
MIMIR_E2E_KEYRING_BUS="$ADDRESS" MIMIR_E2E_KEYRING_ROUNDS="$ROUNDS" \
  nice -n 19 cargo test -p mimir-core --jobs 2 --test keyring_real -- \
  --ignored --nocapture --test-threads 1 || status=$?

after="$(fingerprint)"
if [ "$before" != "$after" ]; then
  echo "ALARM: the user's own keyring directory ($real_keyrings) changed while this ran." >&2
  echo "This script must never touch it. Stop, and find out why before running it again." >&2
  exit 3
fi
if [ "$status" -ne 0 ]; then
  echo "keyring-gnome-manual: FAILED. What the keyring daemon said:" >&2
  tail -n 20 "$WORK/keyring.log" >&2 || true
  exit "$status"
fi
echo "keyring-gnome-manual: ok, $ROUNDS sessions against $("$KEYRING_DAEMON" --version 2>/dev/null | head -n 1)"
