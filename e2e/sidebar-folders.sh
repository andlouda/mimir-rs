#!/usr/bin/env bash
# Whole-application test: can the user sort panes into folders by dragging
# their rows in the sidebar, take them out again, and are they still in
# their folder after a restart (docs/SPEC.md, "Sidebar", "Ordner",
# "Ziehen")? Two local panes in tmux sessions, a folder made from the menu
# of a row, real pointer drags in many small steps, a picture of the screen
# in the middle of a drag. Private display servers and an own HOME, as in
# e2e/agent-panel.sh; no SSH.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/sidebar-folders.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e-sidebar-folders}"

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,11p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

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

# Reads the answer of `sidebar_rows` and prints one thing of it:
#   center KIND [pane N | folder ID | first]   the middle of a line, as X,Y
#   folder-of N                                 the folder of pane N, or "none"
#   in-folder ID                                how many panes are in folder ID
#   folders                                     the ids of the folder headings
#   panes                                       how many panes the sidebar has
#   first-choice                                the middle of the first choice
# Prints "missing" where there is no such thing. The window stands at 0,0 of
# the screen (--test-position), so window pixels are screen pixels.
rows() { # <what...>
  ask '{"type":"sidebar_rows"}' | "$PY" -I -c '
import json, sys
what = sys.argv[1:]
try:
    answer = json.load(sys.stdin)
    lines, panes = answer["lines"], answer["panes"]
except Exception as error:
    print("missing", type(error).__name__)
    sys.exit(0)
def middle(line):
    return "%d,%d" % (round(line["x"] + line["width"] / 2), round(line["y"] + line["height"] / 2))
def find(kind, key=None, value=None):
    for line in lines:
        if line["kind"] != kind:
            continue
        if key is None or str(line.get(key)) == value:
            return line
    return None
if what[0] == "center":
    kind = what[1]
    line = find(kind, what[2], what[3]) if len(what) > 3 else find(kind)
    print(middle(line) if line else "missing")
elif what[0] == "folder-of":
    pane = [p for p in panes if str(p["pane"]) == what[1]]
    print(pane[0].get("folder") or "none" if pane else "missing")
elif what[0] == "in-folder":
    print(sum(1 for p in panes if p.get("folder") == what[1]))
elif what[0] == "folders":
    print(" ".join(line["folder"] for line in lines if line["kind"] == "folder") or "missing")
elif what[0] == "panes":
    print(len(panes))
elif what[0] == "last-pane":
    found = [line for line in lines if line["kind"] == "pane" and line.get("pane") is not None]
    print(found[-1]["pane"] if found else "missing")
elif what[0] == "y-of":
    line = find("pane", "pane", what[1])
    print(round(line["y"] + line["height"] / 2) if line else "missing")
elif what[0] == "first-choice":
    line = find("choice")
    print(middle(line) if line else "missing")
' "$@"
}

# Waits until `rows <what...>` prints the expected text, at most so many
# seconds; records the outcome.
until_rows() { # <name> <expected> <seconds> <what...>
  local name="$1" expected="$2" seconds="$3" got="" began=$SECONDS
  shift 3
  while [ $((SECONDS - began)) -lt "$seconds" ]; do
    got="$(rows "$@")"
    [ "$got" = "$expected" ] && { record PASS "$name" "$got (after $((SECONDS - began)) s)"; return 0; }
    sleep 0.5
  done
  record FAIL "$name" "expected $expected, got $got after $seconds s"
  return 1
}

pointer() { # <steps of the input helper>
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-pointer "$@" 2>>"$W/helper.log"
  else
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-pointer "$@" 2>>"$W/helper.log"
  fi
}
keys() { # <steps of the input helper>
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-key "$@" 2>>"$W/helper.log"
  else
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-key "$@" 2>>"$W/helper.log"
  fi
}

# A picture of the screen of the private display server, to look at.
screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}

# Drags with the left button from one place to another in many small moves
# and lets go there. With a picture path, the picture is taken while the
# button is still held over the target. One call of the helper for the
# whole drag: under Wayland a virtual pointer cannot hold a button beyond
# the call that pressed it.
drag() { # <from X,Y> <to X,Y> [picture]
  local helper
  pointer move "$1" press 1 move "$2" --steps 24 --step-ms 15 wait 2500 release 1 &
  helper=$!
  # The labwc helper waits 400 ms for its device; the moves take 360 ms.
  sleep 1.5
  [ -n "${3:-}" ] && screenshot "$3"
  wait "$helper"
  sleep 0.5
}

# Starts the program in the work directory of the series; sets APP.
start_app() { # [size W,H]
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$SOCKET" \
    --test-position 0,0 --test-size "${1:-1000,650}"
}
stop_app() {
  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
}

series() { # <x11|wayland>
  local label="$1: " pane1 pane2 host choice heading folder
  W="$WORK/$1"
  prepare_work_dir
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  mkdir -p "$W/home/.config/mimir-rs"
  # A folder of a pane outlives a restart only with the pane's session.
  printf '{"persistence": "tmux"}\n' >"$W/home/.config/mimir-rs/settings.json"

  # Under Wayland a program cannot place its window; the compositor puts it
  # at 0,0 without a frame, as in e2e/run.sh, so that window pixels are
  # screen pixels there too.
  mkdir -p "$W/labwc-config"
  cat >"$W/labwc-config/rc.xml" <<'XML'
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="*" serverDecoration="no">
      <action name="MoveTo" x="0" y="0" />
    </windowRule>
  </windowRules>
</labwc_config>
XML
  if [ "$1" = x11 ]; then start_x11 || return; else start_wayland || return; fi
  SOCKET="$W/xdg/mimir-test.sock"
  start_app
  until_rows "${label}the first pane has its row" "none" 30 folder-of 1 || { stop_app; stop_server; return; }

  # A second pane, by its key, with the pointer in the window.
  pointer move 520,320 click 1
  keys chord ctrl+shift+d
  until_rows "${label}the second pane has its row" "none" 20 folder-of 2 || { stop_app; stop_server; return; }

  # A folder, made from the menu of the first pane's row: "Into a new
  # folder", a name, Enter. Pane 1 is in it then.
  pane1="$(rows center pane pane 1)"
  pointer move "$pane1" click 3
  sleep 0.5
  choice="$(rows first-choice)"
  pointer move "$choice" click 1
  sleep 0.3
  keys type "proj" key Return
  sleep 0.5
  folder="$(rows folder-of 1)"
  case "$folder" in
    none | missing | "") record FAIL "${label}a folder made from the menu" "pane 1 is in $folder"; stop_app; stop_server; return ;;
    *) record PASS "${label}a folder made from the menu" "pane 1 is in $folder" ;;
  esac

  # Pane 2 dragged onto the heading of the folder: the picture shows the
  # folder marked, the row faint and its ghost beside the pointer.
  pane2="$(rows center pane pane 2)"
  heading="$(rows center folder folder "$folder")"
  drag "$pane2" "$heading" "$W/drag-into.png"
  until_rows "${label}a pane dragged onto a folder is in it" "$folder" 5 folder-of 2
  screenshot "$W/after-into.png"

  # And out again, onto the heading of this machine.
  pane2="$(rows center pane pane 2)"
  host="$(rows center host)"
  drag "$pane2" "$host" "$W/drag-out.png"
  until_rows "${label}a pane dragged onto its host is out of the folder" "none" 5 folder-of 2

  # A drag that ends beside the sidebar changes nothing.
  pane2="$(rows center pane pane 2)"
  drag "$pane2" 700,320
  until_rows "${label}a drag that ends on the panes changes nothing" "none" 3 folder-of 2
  until_rows "${label}and leaves pane 1 where it was" "$folder" 3 folder-of 1

  # In once more, then a restart: both come back with their sessions, and
  # each is where it was put. A pane that comes back may have another
  # number, so the folder is counted.
  pane2="$(rows center pane pane 2)"
  heading="$(rows center folder folder "$folder")"
  drag "$pane2" "$heading"
  until_rows "${label}pane 2 is in the folder again" "$folder" 5 folder-of 2
  stop_app
  start_app
  until_rows "${label}after a restart both panes are in their folder" "2" 30 in-folder "$folder"
  until_rows "${label}and the sidebar has no other pane" "2" 5 panes
  screenshot "$W/after-restart.png"

  # A list longer than its room: a low window and six more panes. The last
  # pane, held at the top edge of the list, scrolls the list up to the
  # folder by itself, and goes into it where it is let go.
  stop_app
  start_app 1000,300
  until_rows "${label}the low window has both panes" "2" 30 in-folder "$folder"
  heading="$(rows center folder folder "$folder")"
  pointer move 520,200 click 1
  for _ in 1 2 3 4 5 6; do keys chord ctrl+shift+d; sleep 0.6; done
  until_rows "${label}eight panes" "8" 20 panes
  local last first_y wheel_y
  last="$(rows last-pane)"
  first_y="$(rows center folder folder "$folder")"
  pointer move "$(rows center host)" click 5 click 5 click 5 click 5 click 5 click 5 click 5 click 5
  sleep 0.5
  wheel_y="$(rows center folder folder "$folder")"
  if [ "$first_y" != "$wheel_y" ]; then
    record PASS "${label}the wheel scrolls the low list" "folder from $first_y to $wheel_y"
  else
    record FAIL "${label}the wheel scrolls the low list" "folder stays at $first_y"
  fi
  local from
  from="$(rows center pane pane "$last")"
  pointer move "$from" press 1 move "$heading" --steps 24 --step-ms 15 wait 4000 release 1 &
  local helper=$!
  sleep 3
  screenshot "$W/drag-edge-scroll.png"
  wait "$helper"
  until_rows "${label}held at the top edge, the last pane reaches the folder" "$folder" 5 folder-of "$last"
  until_rows "${label}and the list stands at its start" "$first_y" 3 center folder folder "$folder"

  stop_app
  run tmux -L mimir -f /dev/null kill-server 2>/dev/null
  stop_server
}

case "$WHICH" in
  all) series x11; series wayland ;;
  *) series "$WHICH" ;;
esac
echo "sidebar folders: $FAILS failed"
[ "$FAILS" -eq 0 ]
