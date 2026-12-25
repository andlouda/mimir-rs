#!/usr/bin/env bash
# Whole-application test: does the program open its window as large as it
# was left, maximised if it was, and under X11 where it was left
# (docs/SPEC.md, "Mimir merkt sich Größe und Ort des Fensters")? Private
# display servers, empty environment, own HOME, as in e2e/run.sh.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/window-place.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e-window}"

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,8p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

# The program chooses software rendering by itself where it has to.
ICD=""

# One request to the test interface; prints the answer.
ask() { # <json>
  "$PY" -I - "$SOCKET" "$1" <<'PYEOF'
import socket, sys, time
path, request = sys.argv[1], sys.argv[2]
deadline = time.time() + 30
while True:
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(path)
        break
    except OSError:
        if time.time() > deadline:
            raise
        time.sleep(0.2)
f = s.makefile("rwb")
f.write(request.encode() + b"\n")
f.flush()
print(f.readline().decode().strip())
PYEOF
}
# A field of a JSON object on standard input, numbers without ".0".
field() { # <name>
  "$PY" -I -c 'import json, sys
try:
    value = json.load(sys.stdin).get(sys.argv[1])
except Exception:
    value = None
print(int(value) if isinstance(value, float) and value == int(value) else value)' "$1"
}
# The size of the window as the program says it: "<width>x<height>".
window_size() {
  local answer
  answer="$(ask '{"type":"window_info"}')"
  echo "$(echo "$answer" | field width)x$(echo "$answer" | field height)"
}
# The part about the window in the geometry file, as "<width>x<height> <state> <x>,<y>".
kept() {
  "$PY" -I -c 'import json, sys
try:
    part = json.load(open(sys.argv[1])).get("window") or {}
except Exception as error:
    print("no file:", type(error).__name__)
    sys.exit()
number = lambda name: int(part[name]) if isinstance(part.get(name), (int, float)) else None
width, height, x, y = (number(name) for name in ("width", "height", "x", "y"))
print("%sx%s %s %s,%s" % (width, height, part.get("state"), x, y))' "$FILE"
}
# Changes the part about the window in the geometry file.
keep() { # <json of the part>
  "$PY" -I -c 'import json, sys
path, part = sys.argv[1], json.loads(sys.argv[2])
whole = json.load(open(path))
whole["window"] = part
json.dump(whole, open(path, "w"))' "$FILE" "$1"
}
expect() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then record PASS "$1" "$3"; else record FAIL "$1" "expected $2, got $3"; fi
}
start_in_test() { # sets APP; the test interface fixes the position
  rm -f "$SOCKET"
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$SOCKET"
}
start_as_a_user() { # sets APP; nothing about the window is fixed
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR"
}
stop() { kill "$APP" 2>/dev/null; wait "$APP" 2>/dev/null; }
# Where the X server has the window: "<width>x<height> <x>,<y>".
seen_by_the_server() {
  local answer
  answer="$(run timeout 40 "$PY" -I "$REPO/e2e/input-helper.py" x-window mimir --wait-ms 30000 \
    --i-know-this-is-a-test-server 2>>"$W/helper.log")"
  echo "$(echo "$answer" | field width)x$(echo "$answer" | field height) $(echo "$answer" | field x),$(echo "$answer" | field y)"
}

series() { # <x11|wayland>
  W="$WORK/$1"
  prepare_work_dir
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  if [ "$1" = x11 ]; then start_x11 || return; else start_wayland || return; fi
  SOCKET="$W/xdg/mimir-test.sock"
  FILE="$W/home/.local/state/mimir-rs/geometry.json"

  start_in_test
  expect "first start" 1000x650 "$(window_size)"
  ask '{"type":"resize_window","width":820,"height":510}' >/dev/null
  sleep 2
  expect "the size is written" "820x510 windowed None,None" "$(kept)"
  stop
  expect "still there after the end" "820x510 windowed None,None" "$(kept)"

  start_in_test
  expect "second start, as it was left" 820x510 "$(window_size)"
  stop

  # Every value of the part is nonsense: none of them is used, the window
  # opens all the same, and the arrangement of the panes is still read.
  keep '{"width":-5,"height":"tall","state":"sideways","x":1e9}'
  start_in_test
  expect "nonsense is dropped" 1000x650 "$(window_size)"
  expect "the pane is there" '{"type":"panes","panes":[1]}' "$(ask '{"type":"list_panes"}')"
  stop

  if [ "$1" = wayland ]; then
    # labwc maximises with Super+A, and gives the window back with it.
    keep '{"width":820,"height":510,"state":"windowed"}'
    start_in_test
    expect "before maximising" 820x510 "$(window_size)"
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-key chord super+a 2>>"$W/helper.log"
    sleep 2
    local large
    large="$(window_size)"
    if [ "$large" != 820x510 ]; then record PASS "maximised" "$large"; else record FAIL "maximised" "still $large"; fi
    expect "the state is written, the size kept" "820x510 maximized None,None" "$(kept)"
    stop
    start_in_test
    expect "comes back maximised" "$large" "$(window_size)"
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-key chord super+a 2>>"$W/helper.log"
    sleep 2
    expect "and back to the size before" 820x510 "$(window_size)"
    stop
  else
    # Without the test interface nothing is fixed: the place comes back.
    # GPUI puts an X11 window two pixels right of where it is asked to.
    keep '{"width":820,"height":510,"state":"windowed","x":140,"y":90}'
    start_as_a_user
    expect "the place comes back" "820x510 142,90" "$(seen_by_the_server)"
    sleep 2
    stop
    expect "and does not wander" "820x510 windowed 140,90" "$(kept)"
    start_as_a_user
    expect "nor at the next start" "820x510 142,90" "$(seen_by_the_server)"
    stop
  fi
  run tmux -L mimir -f /dev/null kill-server 2>/dev/null
  stop_server
}

case "$WHICH" in
  all) series x11; series wayland ;;
  *) series "$WHICH" ;;
esac
echo "window place: $FAILS failed"
[ "$FAILS" -eq 0 ]
