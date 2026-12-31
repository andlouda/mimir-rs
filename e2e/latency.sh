#!/usr/bin/env bash
# Measures how long a typed character takes to appear in a pane
# (e2e/latency.py): the real program under a private Xvfb or labwc with
# software rendering, real key presses, the time to the first changed
# pixel. Once with the machine at rest and once with every core busy,
# without and with tmux. Nothing touches the session of the user.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/latency.sh [work-dir]
# Environment:  MODES ("none tmux"), LOADS ("0 4": busy loops beside the
#               program), SAMPLES (60), LIMIT_MS (none: only measure),
#               DISPLAY_SERVER ("x11" or "wayland": a private labwc whose
#               pixels are read through wlr-screencopy), WINDOW_BAR
#               ("mimir", "system" or "auto": the setting of that name; none:
#               as it comes), TITLE_HEIGHT (0; under labwc: it draws the bar of
#               the window, this many pixels high above what Mimir draws),
#               BAR_HIDDEN (none; "1": under labwc its bar is hidden by a window
#               rule, `SetDecorations border`: the window is still decorated by
#               the system, and Mimir does not hear that no bar is seen),
#               FILLS (none; "1920x1080": under labwc a screen of this size,
#               which the window fills: painting costs by the area)
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
W="${1:-$REPO/target/e2e/latency}"
MODES="${MODES:-none tmux}"
LOADS="${LOADS:-0 4}"
SAMPLES="${SAMPLES:-60}"
WINDOW_X=0
WINDOW_Y=0
TITLE_HEIGHT="${TITLE_HEIGHT:-0}"
DECORATION=no
[ "$TITLE_HEIGHT" = 0 ] || DECORATION=yes
HIDE=""
if [ -n "${BAR_HIDDEN:-}" ]; then
  [ "$TITLE_HEIGHT" = 0 ] || { echo "a hidden bar has no height: BAR_HIDDEN or TITLE_HEIGHT, not both" >&2; exit 2; }
  DECORATION=yes
  HIDE='<action name="SetDecorations" decorations="border" />'
fi
FILL=""
[ -z "${FILLS:-}" ] || FILL='<action name="Maximize" />'
FAILS=0

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"

# The program chooses software rendering by itself where it has to.
ICD=""
prepare_work_dir
SERVER="${DISPLAY_SERVER:-x11}"
if [ "$SERVER" = wayland ]; then
  # labwc puts every window at the top left, where the measurement looks.
  mkdir -p "$W/labwc-config"
  cat >"$W/labwc-config/rc.xml" <<XML
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="*" serverDecoration="$DECORATION">
      <action name="MoveTo" x="$WINDOW_X" y="$WINDOW_Y" />
      $FILL
      $HIDE
    </windowRule>
  </windowRules>
</labwc_config>
XML
  start_wayland || exit 1
  if [ -n "${FILLS:-}" ]; then
    run wlr-randr --output HEADLESS-1 --custom-mode "$FILLS" || { echo "no screen of $FILLS" >&2; exit 1; }
  fi
  WHERE=(--wayland)
else
  mkdir -p "$W/fb"
  # The server keeps its screen in a file, where the measurement reads it.
  XVFB_ARGS=(-fbdir "$W/fb")
  start_x11 || exit 1
  WHERE=(--framebuffer "$W/fb/Xvfb_screen0")
fi
printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
mkdir -p "$W/home/.config/mimir-rs"

measure() { # <none|tmux> <busy loops>
  local mode="$1" load="$2" socket="$W/xdg/mimir-test.sock" burners=() pid i limit=()
  # Every run begins as a first start. What a run before it remembered
  # (layout, sessions, settings taken over) would bring its pane back
  # "started anew" with a line above the grid that goes at the first key
  # and moves the grid, so the cells watched would be the wrong ones.
  rm -rf "$W/home/.local" "$W/home/.cache" "$W/home/.config/mimir-rs"
  mkdir -p "$W/home/.config/mimir-rs"
  printf '{"persistence": "%s"%s}\n' "$mode" "${WINDOW_BAR:+, \"window_bar\": \"$WINDOW_BAR\"}" >"$W/home/.config/mimir-rs/settings.json"
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$socket" \
    --test-position "$WINDOW_X,$WINDOW_Y"
  wait_file "$socket" || { echo "LATENCY $mode: the program did not start, see $W/mimir.log"; FAILS=$((FAILS + 1)); return; }
  env_for "$W"
  for i in $(seq 1 "$load"); do
    (exec "${CLEAN[@]}" sh -c 'while :; do :; done') &
    burners+=("$!")
    PIDS+=("$!")
  done
  [ -n "${LIMIT_MS:-}" ] && limit=(--limit-ms "$LIMIT_MS")
  run timeout 600 "$PY" -I "$REPO/e2e/latency.py" --socket "$socket" \
    "${WHERE[@]}" --window-x "$WINDOW_X" --window-y "$((WINDOW_Y + TITLE_HEIGHT))" \
    --samples "$SAMPLES" --label "$SERVER, $mode, $load busy loops${WINDOW_BAR:+, bar: $WINDOW_BAR}${BAR_HIDDEN:+ (hidden by a rule)}${FILLS:+, fills $FILLS}" --pid "$APP" "${limit[@]}" |
    tee -a "$W/results.txt"
  [ "${PIPESTATUS[0]}" = 0 ] || FAILS=$((FAILS + 1))
  for pid in "${burners[@]}"; do kill "$pid" 2>/dev/null; done
  # Only the program this run started, by its number.
  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
  [ "$mode" = tmux ] && run tmux -L mimir -f /dev/null kill-server 2>/dev/null
}

for mode in $MODES; do
  for load in $LOADS; do
    measure "$mode" "$load"
  done
done
echo "$FAILS failed; results in $W/results.txt"
[ "$FAILS" = 0 ]
