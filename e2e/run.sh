#!/usr/bin/env bash
# Whole-application test: starts the real program under a private Xvfb and a
# private headless labwc with software rendering and runs the acceptance
# tests of docs/SPEC.md against it (e2e/acceptance.py). Nothing touches the
# session of the user: own servers, empty environment, own HOME.
#
# Test 6 (`!243` opens the merge request) clicks for real; what would open a
# browser is a stand-in the program is told of (--test-link-opener): it opens
# nothing and writes its words into a file. Not by PATH: the program takes its
# helpers from where only the administrator writes, whatever stands first.
#
# With MIMIR_REQUIRE_ALL=1 a step that is skipped fails the run.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/run.sh [x11|wayland|all] [work-dir]
set -u
REQUIRE_ALL="${MIMIR_REQUIRE_ALL:-}"

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e}"
# Where the window is put: room above it for dragging out of the pane.
WINDOW_X=0
WINDOW_Y=260

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,9p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

# The program chooses software rendering by itself where it has to.
ICD=""

screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}

# The tmux of a test run: the server behind the private socket directory.
test_tmux() { run tmux -L mimir -f /dev/null "$@"; }

# The stand-in for the browser: the number of its words and then each word, a
# line each, appended to $W/opened. Nothing is opened.
stand_in_opener() {
  mkdir -p "$W/bin"
  cat >"$W/bin/opener" <<OPENER
#!/bin/sh
printf '%s\\n' "\$#" "\$@" >>'$W/opened'
OPENER
  chmod 700 "$W/bin/opener"
}

start_mimir() { # sets APP
  stand_in_opener
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$SOCKET" \
    --test-link-opener "$W/bin/opener" --test-position "$WINDOW_X,$WINDOW_Y"
}

acceptance() { # <label> <phase>
  local status more=()
  [ "$REQUIRE_ALL" = 1 ] && more+=(--require-all)
  run timeout 900 "$PY" -I "$REPO/e2e/acceptance.py" --kind "$KIND" --socket "$SOCKET" \
    --work "$W" --window-x "$WINDOW_X" --window-y "$WINDOW_Y" --label "$1" --phase "$2" \
    --opened "$W/opened" "${more[@]}" |
    tee -a "$W/results.txt"
  status=${PIPESTATUS[0]}
  [ "$status" = 0 ] || FAILS=$((FAILS + 1))
}

# The program must end by itself on a signal and leave nothing behind.
stop_mimir() { # <label>
  local status
  # APP is the program this run started; never one found by its name.
  kill "$APP" 2>/dev/null
  wait "$APP"
  status=$?
  if [ "$status" = 0 ] && [ ! -e "$SOCKET" ] && ! pgrep -P "$APP" >/dev/null; then
    record PASS "$1clean end on SIGTERM" "exit 0, socket removed, no process left"
  else
    record FAIL "$1clean end on SIGTERM" "exit $status; see $W/mimir.log"
  fi
}

series() { # <none|tmux>
  local mode="$1" label="$1: " sessions
  SOCKET="$W/xdg/mimir-test.sock"
  : >"$W/mimir.log"
  # A shell that behaves the same everywhere: plain prompt, no history file.
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  mkdir -p "$W/home/.config/mimir-rs"
  printf '{"persistence": "%s"}\n' "$mode" >"$W/home/.config/mimir-rs/settings.json"

  start_mimir
  acceptance "$label" tests
  screenshot "$W/$mode-end.png"
  stop_mimir "$label"
  [ "$mode" = tmux ] || return 0

  # The session of the pane is still there, and a new start shows it again.
  sessions="$(test_tmux list-sessions -F '#{session_name}' 2>/dev/null | tr '\n' ' ')"
  if [ "$sessions" = "pane-1 " ]; then
    record PASS "${label}session outlives the program" "tmux still has: $sessions"
  else
    record FAIL "${label}session outlives the program" "tmux has: '$sessions'"
  fi
  start_mimir
  acceptance "$label" restored
  stop_mimir "${label}second run, "
  test_tmux kill-server 2>/dev/null
}

both() {
  series none
  series tmux
}

if [ "$WHICH" = x11 ] || [ "$WHICH" = all ]; then
  W="$WORK/x11"
  prepare_work_dir
  start_x11 && both
  stop_server
fi
if [ "$WHICH" = wayland ] || [ "$WHICH" = all ]; then
  W="$WORK/wayland"
  prepare_work_dir
  # Under Wayland a program cannot place its window; the compositor does it
  # here, without a frame, so that the test knows where the window is.
  mkdir -p "$W/labwc-config"
  cat >"$W/labwc-config/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="*" serverDecoration="no">
      <action name="MoveTo" x="$WINDOW_X" y="$WINDOW_Y" />
    </windowRule>
  </windowRules>
</labwc_config>
XML
  start_wayland && both
  stop_server
fi

echo
echo "$FAILS failed; logs, results and screenshots in $WORK"
[ "$FAILS" = 0 ]
