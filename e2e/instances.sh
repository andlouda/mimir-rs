#!/usr/bin/env bash
# Whole-application test of docs/SPEC.md, "Instanzen": the user's own Mimir
# and one started with `--instance dev` run at the same time, as real
# programs with the same HOME and XDG directories, under a private Xvfb.
# They share no file, no socket and no tmux server, and ending the one
# leaves the other as it was.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/instances.sh [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
W="${1:-$REPO/target/e2e/instances}"
[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
# The program chooses software rendering by itself where it has to.
ICD=""

check() { # <name> <detail> <command...>
  local name="$1" detail="$2"
  shift 2
  if "$@"; then record PASS "$name" "$detail"; else record FAIL "$name" "$detail"; fi
}

ask() { # <socket> <request>
  "$PY" -I - "$1" "$2" <<'PYEOF'
import socket, sys, time
path, request = sys.argv[1], sys.argv[2]
deadline = time.time() + 60
while True:
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(path)
        break
    except OSError:
        if time.time() > deadline:
            raise
        time.sleep(0.2)
s.settimeout(60)
f = s.makefile("rwb")
f.write(request.encode() + b"\n")
f.flush()
print(f.readline().decode().strip())
PYEOF
}

# Everything the user's own Mimir has, with content, mode and time.
own_state() {
  (cd "$W" && find home xdg -path '*mimir-rs*' ! -path '*mimir-rs-dev*' -type f \
    ! -path '*/audit/*' -printf '%m %T@ %p ' -exec sha256sum {} \; | sort)
}
# Files and sockets that carry neither name.
strays() {
  (cd "$W" && find home xdg tmux \( -type f -o -type s \) ! -path '*mimir-rs*' \
    ! -path 'xdg/own.sock' ! -path 'xdg/dev.sock' ! -path 'tmux/*/mimir' \
    ! -path 'tmux/*/mimir-dev' ! -name '.bashrc' ! -path 'home/.cache/*')
}
server_has_session() { [ -n "$(run tmux -L "$1" -f /dev/null list-sessions 2>/dev/null)" ]; }
same() { [ "$1" = "$2" ]; }
there() { [ -e "$1" ]; }

prepare_work_dir
printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
start_x11 || exit 1
RUNTIME="$W/xdg"

spawn_app "$W/own.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$RUNTIME/own.sock" --test-position 0,0
OWN=$APP
ask "$RUNTIME/own.sock" '{"type":"list_panes"}' >/dev/null
sleep 4
before="$(own_state)"

spawn_app "$W/dev.log" env SHELL=/bin/bash "$MIMIR" --instance dev \
  --test-socket "$RUNTIME/dev.sock" --test-position 0,0
DEV=$APP
ask "$RUNTIME/dev.sock" '{"type":"list_panes"}' >/dev/null
sleep 4
run scrot -o "$W/dev.png" 2>>"$W/helper.log"

check "both run" "own $OWN, dev $DEV" kill -0 "$OWN" "$DEV"
for name in mimir-rs mimir-rs-dev; do
  check "sockets of $name" "control, hook, askpass" there "$RUNTIME/$name/control.sock"
  check "hook socket of $name" "" there "$RUNTIME/$name/hook.sock"
  check "data of $name" "" there "$W/home/.local/share/$name/device"
  check "state of $name" "" there "$W/home/.local/state/$name"
done
check "own tmux server" "tmux -L mimir" server_has_session mimir
check "tmux server of dev" "tmux -L mimir-dev" server_has_session mimir-dev
titles="$(run xwininfo -root -tree 2>/dev/null | grep -c 'Mimir')"
check "a window each" "$titles windows named Mimir" test "$titles" -ge 2
check "dev is named in its title" "[dev] Mimir" \
  grep -q '\[dev\] Mimir' <(run xwininfo -root -tree 2>/dev/null)
check "files of the own Mimir unchanged" "content, mode, time" same "$before" "$(own_state)"
found="$(strays)"
check "nothing without an owner" "${found:-none}" same "$found" ""
# The environment of a pane names its instance (`mimir mcp`).
check "a pane of dev says so" "MIMIR_INSTANCE=dev" grep -q '^MIMIR_INSTANCE=dev$' \
  <(run tmux -L mimir-dev -f /dev/null show-environment -t pane-1 2>/dev/null)

kill "$DEV"
wait "$DEV"
check "dev ends cleanly" "exit $?" test ! -e "$RUNTIME/mimir-rs-dev/control.sock"
check "the own Mimir goes on" "" kill -0 "$OWN"
check "with its socket" "" there "$RUNTIME/mimir-rs/control.sock"
check "and its session" "" server_has_session mimir

# A wrong name starts nothing, least of all the user's own Mimir.
run "$MIMIR" --instance ../x --test-socket "$RUNTIME/wrong.sock" >/dev/null 2>&1
check "a wrong name is refused" "exit $?" test ! -e "$RUNTIME/wrong.sock"

kill "$OWN"
wait "$OWN"
run tmux -L mimir -f /dev/null kill-server 2>/dev/null
run tmux -L mimir-dev -f /dev/null kill-server 2>/dev/null
stop_server
echo
echo "$FAILS failed; logs and a screenshot in $W"
[ "$FAILS" = 0 ]
