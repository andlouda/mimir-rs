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

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROBE="${CLIPBOARD_PROBE:-$REPO/target/debug/clipboard}"
HELPER="$REPO/probe/clipboard-helper.py"
PY=/usr/bin/python3
WHICH="${1:-all}"
WORK="${2:-$REPO/target/probe4}"
# Software rendering where the Mesa CPU driver is installed (needed on the Pi).
ICD="$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -n 1)"
TEXT_TYPE='text/plain;charset=utf-8'

[ -x "$PROBE" ] || { echo "missing $PROBE; build it first" >&2; exit 2; }
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,15p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

PIDS=()
RESULTS=()
FAILS=0
GAPS=0
W=""
KIND=""
ENVV=()

cleanup() {
  local pid
  for pid in "${PIDS[@]:-}"; do
    [ -n "$pid" ] && kill "$pid" 2>/dev/null
  done
  pkill -P $$ 2>/dev/null
}
trap cleanup EXIT

env_for() { # <work dir>: fills CLEAN with the command line of an empty environment
  CLEAN=(env -i PATH=/usr/bin:/bin HOME="$1/home" XDG_RUNTIME_DIR="$1/xdg"
    XDG_CONFIG_HOME="$1/home/.config" XDG_CACHE_HOME="$1/home/.cache"
    XDG_DATA_HOME="$1/home/.local/share" LC_ALL=C.UTF-8)
  [ -n "$ICD" ] && CLEAN+=(VK_ICD_FILENAMES="$ICD")
}
clean_env() { # <work dir> <command...>
  local w="$1"
  shift
  env_for "$w"
  "${CLEAN[@]}" "$@"
}
# Starts a server in the background. `exec` makes SERVER_PID the server
# itself, so that the kill at the end reaches it.
spawn_server() { # <work dir> <log file> <command...>
  local w="$1" log="$2"
  shift 2
  env_for "$w"
  (exec "${CLEAN[@]}" "$@") >"$log" 2>&1 &
  SERVER_PID=$!
  PIDS+=("$SERVER_PID")
}
run() { clean_env "$W" "${ENVV[@]}" "$@"; }
probe() { run timeout 60 "$PROBE" "$@" 2>>"$W/probe.log"; }
helper() { run timeout 60 "$PY" -I "$HELPER" "$@" 2>>"$W/helper.log"; }

wait_file() { # <path>: up to 20 s
  local i
  for i in $(seq 200); do
    [ -e "$1" ] && return 0
    sleep 0.1
  done
  return 1
}

# PASS and FAIL are checks. GAP is something GPUI 0.3.0 is known not to do,
# NOTE an observation without an expectation; neither fails the run.
record() { # <PASS|FAIL|GAP|NOTE> <name> <detail>
  RESULTS+=("$1")
  [ "$1" = FAIL ] && FAILS=$((FAILS + 1))
  [ "$1" = GAP ] && GAPS=$((GAPS + 1))
  printf '%-4s  %-7s  %-34s  %s\n' "$1" "$KIND" "$2" "$3"
}

compare() { # <name> <expected file> <actual file> <detail>
  if [ -e "$3" ] && cmp -s "$2" "$3"; then
    record PASS "$1" "$(stat -c %s "$2") bytes identical; $4"
  else
    record FAIL "$1" "expected $(stat -c %s "$2") bytes, got $(stat -c %s "$3" 2>/dev/null || echo none); $4"
  fi
}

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
  mkdir -p "$W/home" "$W/xdg"
  chmod 700 "$W/xdg"
  : >"$W/probe.log"
  : >"$W/helper.log"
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
  KIND=x11
  W="$WORK/x11"
  COPY=x-copy
  PASTE=x-paste
  rm -rf "$W"
  fixtures
  local n display="" pid i
  for n in 91 92 93 94 95 96 97 98 99; do
    if [ ! -e "/tmp/.X$n-lock" ] && [ ! -e "/tmp/.X11-unix/X$n" ]; then
      display=":$n"
      break
    fi
  done
  [ -n "$display" ] || { record FAIL "start Xvfb" "no free display between :91 and :99"; return; }
  spawn_server "$W" "$W/xvfb.log" Xvfb "$display" -screen 0 1280x800x24 -nolisten tcp -noreset
  pid=$SERVER_PID
  ENVV=(DISPLAY="$display")
  for i in $(seq 50); do
    run xdpyinfo >/dev/null 2>&1 && break
    sleep 0.1
  done
  run xdpyinfo >/dev/null 2>&1 || { record FAIL "start Xvfb" "see $W/xvfb.log"; return; }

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
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
}

run_wayland() {
  KIND=wayland
  W="$WORK/wayland"
  COPY=wl-copy
  PASTE=wl-paste
  rm -rf "$W"
  fixtures
  mkdir -p "$W/labwc-config"
  local pid i socket=""
  spawn_server "$W" "$W/labwc.log" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
    WLR_RENDERER=pixman LABWC_UPDATE_ACTIVATION_ENV=0 labwc -C "$W/labwc-config"
  pid=$SERVER_PID
  for i in $(seq 50); do
    socket="$(find "$W/xdg" -maxdepth 1 -type s -name 'wayland-*' | head -n 1)"
    [ -n "$socket" ] && break
    sleep 0.1
  done
  [ -n "$socket" ] || { record FAIL "start labwc" "see $W/labwc.log"; return; }
  ENVV=(WAYLAND_DISPLAY="$(basename "$socket")")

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

  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
}

[ "$WHICH" = x11 ] || [ "$WHICH" = all ] && run_x11
[ "$WHICH" = wayland ] || [ "$WHICH" = all ] && run_wayland

echo
echo "backends: $(grep -h -o 'backend=.*' "$WORK"/*/probe.log 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ';')"
echo "${#RESULTS[@]} lines, $FAILS failed, $GAPS known gaps of GPUI; logs in $WORK"
[ "$FAILS" = 0 ]
