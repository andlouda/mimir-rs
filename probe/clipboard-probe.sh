#!/usr/bin/env bash
# Probe 4 (docs/PROBE-RESULTS.md): the clipboard under X11 and Wayland.
#
# Starts a private Xvfb and a private headless labwc, then moves text, the
# primary selection and PNG images between the GPUI probe program
# (probe/src/bin/clipboard.rs) and independent clients: clipboard-helper.py
# and, under X11, xsel. Every transfer crosses a process boundary and the
# bytes are compared with cmp.
#
# The user's own session is never touched: every program runs with an empty
# environment, its own HOME and its own XDG_RUNTIME_DIR.
#
# Build first (in probe/):  CARGO_TARGET_DIR=../target cargo build --bin clipboard
# Usage:                    probe/clipboard-probe.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/headless.sh"
PROBE="${CLIPBOARD_PROBE:-$REPO/target/debug/clipboard}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/probe4}"

[ -x "$PROBE" ] || { echo "missing $PROBE; build it first" >&2; exit 2; }
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,15p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

probe() { run timeout 60 "$PROBE" "$@" 2>>"$W/probe.log"; }

# The GPUI program writes, an independent client reads.
gpui_writes() { # <name> <clipboard|primary> <text|image> <file>
  local name="$1" selection="$2" what="$3" file="$4" action type pid i status types
  rm -f "$W/ready" "$W/stop" "$W/out"
  case "$selection-$what" in
    clipboard-text) action=write-text-file type="$TEXT_TYPE" ;;
    primary-text) action=write-primary-file type="$TEXT_TYPE" ;;
    clipboard-image) action=write-image type=image/png ;;
  esac
  [ "$KIND" = x11 ] && [ "$what" = text ] && type=UTF8_STRING
  local -a options=(--ready-file "$W/ready" --stop-file "$W/stop" --hold-ms 30000 --activate-ms 2000)
  # GPUI's Wayland backend needs the serial of a key press to set a selection.
  [ "$KIND" = wayland ] && options+=(--wait-key --key-ms 15000)
  probe "$action" "$file" "${options[@]}" &
  pid=$!
  if [ "$KIND" = wayland ]; then
    for i in $(seq 30); do
      [ -e "$W/ready" ] && break
      helper wl-key --count 1 --settle-ms 200
      sleep 0.3
    done
  fi
  if ! wait_file "$W/ready"; then
    record FAIL "$name" "the GPUI program never settled"
    touch "$W/stop"
    wait "$pid"
    return
  fi
  status="$(cat "$W/ready")"
  types="$(helper "$PASTE" --selection "$selection" --list-types | tr '\n' ' ')"
  if [ "$what" = image ] && [[ " $types" != *" image/"* ]]; then
    # GPUI 0.3.0 puts only the text of an item on the clipboard.
    record GAP "$name" "no image type on offer; ${status#wrote }; offers: ${types% }"
  else
    helper "$PASTE" --selection "$selection" --type "$type" --out "$W/out"
    compare "$name" "$file" "$W/out" "${status#wrote }; offers: ${types% }"
  fi
  touch "$W/stop"
  wait "$pid"
}

# An independent client writes, the GPUI program reads.
gpui_reads() { # <name> <clipboard|primary> <text|image> <file> [extra options of the writer]
  local name="$1" selection="$2" what="$3" file="$4" pid rc
  shift 4
  rm -f "$W/ready" "$W/stop" "$W/out"
  local -a offer=(--type image/png --file "$file")
  [ "$what" = text ] && offer=(--type "$TEXT_TYPE" --file "$file" --type UTF8_STRING --file "$file")
  helper "$COPY" --selection "$selection" "${offer[@]}" \
    --ready-file "$W/ready" --stop-file "$W/stop" --hold-ms 30000 "$@" &
  pid=$!
  if ! wait_file "$W/ready"; then
    record FAIL "$name" "the helper never owned the selection"
    wait "$pid"
    return
  fi
  case "$selection-$what" in
    clipboard-text) probe read-text --out "$W/out" --read-ms 5000 --activate-ms 2000 ;;
    primary-text) probe read-primary --out "$W/out" --read-ms 5000 --activate-ms 2000 ;;
    clipboard-image) probe read-image "$W/out" --read-ms 5000 --activate-ms 2000 ;;
  esac
  rc=$?
  compare "$name" "$file" "$W/out" "reader exit $rc${*:+; writer $*}"
  touch "$W/stop"
  wait "$pid"
}

# Two GPUI processes.
gpui_to_gpui() { # <name> <file>
  local name="$1" file="$2" pid i rc
  rm -f "$W/ready" "$W/stop" "$W/out"
  local -a options=(--ready-file "$W/ready" --stop-file "$W/stop" --hold-ms 30000 --activate-ms 2000)
  [ "$KIND" = wayland ] && options+=(--wait-key --key-ms 15000)
  probe write-text-file "$file" "${options[@]}" &
  pid=$!
  if [ "$KIND" = wayland ]; then
    for i in $(seq 30); do
      [ -e "$W/ready" ] && break
      helper wl-key --count 1 --settle-ms 200
      sleep 0.3
    done
  fi
  if ! wait_file "$W/ready"; then
    record FAIL "$name" "the writing GPUI program never settled"
  else
    probe read-text --out "$W/out" --read-ms 5000 --activate-ms 2000
    rc=$?
    compare "$name" "$file" "$W/out" "reader exit $rc"
  fi
  touch "$W/stop"
  wait "$pid"
}

fixtures() {
  : >"$W/probe.log"
  printf 'hällo → wörld\nline2\ttab 日本語 🎉\n' >"$W/short.txt"
  "$PY" -I -c 'import sys
for i in range(5000):
    sys.stdout.write("%05d | äöü ✓ %s\n" % (i, "x" * (i % 97)))' >"$W/long.txt"
  "$PY" -I "$HELPER" make-png --width 64 --height 48 --out "$W/small.png"
  "$PY" -I "$HELPER" make-png --width 700 --height 500 --noise --out "$W/big.png"
}

series() {
  local rc
  # Nothing owns the clipboard yet.
  probe read-text --out "$W/out" --read-ms 500 --activate-ms 2000
  rc=$?
  if [ "$rc" = 3 ]; then
    record PASS "empty clipboard" "reader exit 3 (nothing available)"
  else
    record FAIL "empty clipboard" "reader exit $rc, expected 3"
  fi

  gpui_writes "GPUI -> helper, text" clipboard text "$W/short.txt"
  gpui_reads "helper -> GPUI, text" clipboard text "$W/short.txt"
  gpui_writes "GPUI -> helper, 5000 lines" clipboard text "$W/long.txt"
  gpui_reads "helper -> GPUI, 5000 lines" clipboard text "$W/long.txt"
  gpui_writes "GPUI -> helper, primary" primary text "$W/short.txt"
  gpui_reads "helper -> GPUI, primary" primary text "$W/short.txt"
  gpui_writes "GPUI -> helper, PNG 64x48" clipboard image "$W/small.png"
  gpui_reads "helper -> GPUI, PNG 64x48" clipboard image "$W/small.png"
  gpui_writes "GPUI -> helper, PNG 700x500" clipboard image "$W/big.png"
  gpui_reads "helper -> GPUI, PNG 700x500" clipboard image "$W/big.png"
  gpui_to_gpui "GPUI -> GPUI, text" "$W/short.txt"
}

run_x11() {
  W="$WORK/x11"
  prepare_work_dir
  start_x11 || return
  fixtures

  series

  # INCR: the helper sends the selection in pieces whatever its size.
  gpui_reads "helper -> GPUI, 5000 lines, INCR" clipboard text "$W/long.txt" --incr
  gpui_reads "helper -> GPUI, PNG 700x500, INCR" clipboard image "$W/big.png" --incr

  # A second independent client: xsel.
  if command -v xsel >/dev/null; then
    local rc
    rm -f "$W/out"
    run xsel -b -i <"$W/short.txt"
    sleep 0.3
    probe read-text --out "$W/out" --read-ms 5000 --activate-ms 2000
    rc=$?
    compare "xsel -> GPUI, text" "$W/short.txt" "$W/out" "reader exit $rc"
    run xsel -b -c

    rm -f "$W/ready" "$W/stop" "$W/out"
    probe write-text-file "$W/short.txt" --ready-file "$W/ready" --stop-file "$W/stop" \
      --hold-ms 30000 --activate-ms 2000 &
    local writer=$!
    if wait_file "$W/ready"; then
      run timeout 20 xsel -b -o >"$W/out"
      compare "GPUI -> xsel, text" "$W/short.txt" "$W/out" "xsel exit $?"
    else
      record FAIL "GPUI -> xsel, text" "the GPUI program never settled"
    fi
    touch "$W/stop"
    wait "$writer"
  fi
  stop_server
}

run_wayland() {
  W="$WORK/wayland"
  prepare_work_dir
  start_wayland || return
  fixtures

  series

  # A Wayland client may only set a selection with the serial of an input
  # event. What happens when the program writes without any key press?
  local rc types
  rm -f "$W/ready" "$W/stop"
  probe write-text-file "$W/short.txt" --ready-file "$W/ready" --stop-file "$W/stop" \
    --hold-ms 4000 --activate-ms 2000 &
  local writer=$!
  wait_file "$W/ready"
  types="$(helper "$PASTE" --list-types | tr '\n' ' ')"
  touch "$W/stop"
  wait "$writer"
  rc=$?
  record NOTE "GPUI writes without a key press" "exit $rc; $(cat "$W/ready" 2>/dev/null); other clients see: ${types:-nothing}"

  stop_server
}

[ "$WHICH" = x11 ] || [ "$WHICH" = all ] && run_x11
[ "$WHICH" = wayland ] || [ "$WHICH" = all ] && run_wayland

echo
echo "backends: $(grep -h -o 'backend=.*' "$WORK"/*/probe.log 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ';')"
echo "${#RESULTS[@]} lines, $FAILS failed, $GAPS known gaps of GPUI; logs in $WORK"
[ "$FAILS" = 0 ]
