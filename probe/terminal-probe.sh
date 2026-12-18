#!/usr/bin/env bash
# Probe 2 (docs/PROBE-RESULTS.md): the terminal element in a real window.
#
# Starts a private Xvfb and a private headless labwc, opens the prototype
# (probe/src/bin/terminal.rs) in each and lets it perform acceptance tests 1
# and 2 from docs/SPEC.md by dragging. An independent client then reads the
# clipboard and the primary selection, and the bytes are compared with the
# source. A screenshot of every run is kept in the work directory.
#
# Build first (in probe/):  CARGO_TARGET_DIR=../target cargo build --bin terminal
# Usage:                    probe/terminal-probe.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/headless.sh"
TERMINAL="${TERMINAL_PROBE:-$REPO/target/debug/terminal}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/probe2}"

[ -x "$TERMINAL" ] || { echo "missing $TERMINAL; build it first" >&2; exit 2; }
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,11p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

fixtures() {
  : >"$W/terminal.log"
  # Acceptance test 1: a 300 character command line after a prompt.
  "$PY" -I -c 'import sys
command = "".join(chr(ord("a") + i % 26) for i in range(300))
open(sys.argv[1], "w").write("$ " + command)
open(sys.argv[2], "w").write(command)' "$W/wrapped.feed" "$W/wrapped.txt"
  # Acceptance test 2: 5,000 lines of different lengths with non-ASCII text.
  "$PY" -I -c 'import sys
lines = ["%05d | äöü ✓ → │ %s" % (i, "x" * (10 + (i * 7) % 150)) for i in range(5000)]
open(sys.argv[1], "w", newline="").write("\r\n".join(lines))
open(sys.argv[2], "w", newline="").write("\n".join(lines))' "$W/history.feed" "$W/history.txt"
}

screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}

script() { # <wrapped|history> <name of the acceptance test>
  local name="$1" title="$2" pid i type="$TEXT_TYPE" status started
  [ "$KIND" = x11 ] && type=UTF8_STRING
  rm -f "$W/ready" "$W/stop" "$W/clipboard.out" "$W/primary.out"
  local -a options=(--feed "$W/$name.feed" --script "$name" --ready-file "$W/ready"
    --stop-file "$W/stop" --hold-ms 170000)
  # GPUI's Wayland backend needs the serial of a key press to set a selection.
  [ "$KIND" = wayland ] && options+=(--wait-key)
  started="$(grep -c 'script starts' "$W/terminal.log")"
  run timeout 180 "$TERMINAL" "${options[@]}" 2>>"$W/terminal.log" &
  pid=$!
  if [ "$KIND" = wayland ]; then
    # Press a key until the window has taken one; it may not be up yet.
    for i in $(seq 60); do
      [ "$(grep -c 'script starts' "$W/terminal.log")" -gt "$started" ] && break
      helper wl-key --count 1 --settle-ms 200
      sleep 0.3
    done
  fi
  if ! wait_file "$W/ready" 150; then
    record FAIL "$title" "the prototype did not finish the script; see $W/terminal.log"
    screenshot "$W/$name-stuck.png"
    touch "$W/stop"
    wait "$pid"
    return
  fi
  status="$(cat "$W/ready")"
  helper "$PASTE" --type "$type" --out "$W/clipboard.out"
  compare "$title, clipboard" "$W/$name.txt" "$W/clipboard.out" "$status"
  helper "$PASTE" --selection primary --type "$type" --out "$W/primary.out"
  compare "$title, primary" "$W/$name.txt" "$W/primary.out" ""
  screenshot "$W/$name.png"
  touch "$W/stop"
  wait "$pid"
}

series() {
  fixtures
  script wrapped "test 1: 300 characters"
  script history "test 2: 5000 lines"
}

if [ "$WHICH" = x11 ] || [ "$WHICH" = all ]; then
  W="$WORK/x11"
  prepare_work_dir
  start_x11 && series
  stop_server
fi
if [ "$WHICH" = wayland ] || [ "$WHICH" = all ]; then
  W="$WORK/wayland"
  prepare_work_dir
  start_wayland && series
  stop_server
fi

echo
echo "backends: $(grep -h -o 'backend=.*' "$WORK"/*/terminal.log 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ';')"
echo "${#RESULTS[@]} lines, $FAILS failed; logs and screenshots in $WORK"
[ "$FAILS" = 0 ]
