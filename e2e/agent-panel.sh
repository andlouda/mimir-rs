#!/usr/bin/env bash
# Whole-application test: does the program find a coding agent in a pane,
# light the lamp of the sidebar when it waits, and show what it said in the
# agent panel (docs/SPEC.md, "Agent-Panel" and "Wie der Agent eines Panes
# gefunden wird")? With a made-up agent (a script called "claude") and a
# made-up session file in an own HOME; nothing of the user is touched, and
# no real agent runs. Private display servers, as in e2e/run.sh.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/agent-panel.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e-agent}"

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,10p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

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
# What the window shows of agents, as "<panel> <agent> <state> <turns> <waiting>".
shown() {
  ask '{"type":"agents_shown"}' | "$PY" -I -c 'import json, sys
try:
    a = json.load(sys.stdin)
    print(str(a.get("panel")).lower(), a.get("agent"), a.get("state"), a.get("turns"), a.get("waiting"))
except Exception as error:
    print("no answer:", type(error).__name__)'
}
# Waits until the window shows this, at most so many seconds; says how long.
until_shown() { # <name> <expected> <seconds>
  local got="" began=$SECONDS
  while [ $((SECONDS - began)) -lt "$3" ]; do
    got="$(shown)"
    [ "$got" = "$2" ] && { record PASS "$1" "$got (after $((SECONDS - began)) s)"; return 0; }
    sleep 0.5
  done
  record FAIL "$1" "expected $2, got $got after $3 s"
}
# Types a line into pane 1, as the keyboard would.
type_line() { # <text>
  "$PY" -I -c 'import json, sys
print(json.dumps({"type": "input", "pane": 1, "bytes": list((sys.argv[1] + "\r").encode())}))' "$1" |
    { read -r request; ask "$request" >/dev/null; }
}
keys() { # <steps of the input helper>
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-key "$@" 2>>"$W/helper.log"
  else
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-key "$@" 2>>"$W/helper.log"
  fi
}
click_into_the_window() {
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-pointer move 520,320 click 1 2>>"$W/helper.log"
  else
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-pointer move 520,320 click 1 2>>"$W/helper.log"
  fi
}
# A line of a session file.
said() { # <user|assistant> <json of the message>
  printf '{"type":"%s","timestamp":"2026-12-20T13:00:00Z","message":%s}\n' "$1" "$2"
}

# A picture of the screen of the private display server, to look at.
screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}

# Starts the program in the work directory of the series; sets APP.
start_app() {
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" --test-socket "$SOCKET" \
    --test-position 0,0 --test-size 1000,650
}
# Ends the program this script started, and waits until it has ended.
stop_app() {
  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
}

series() { # <x11|wayland> <none|tmux>
  local mode="$2" label="$2: " project session
  W="$WORK/$1-$mode"
  prepare_work_dir
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  mkdir -p "$W/home/.config/mimir-rs" "$W/home/proj" "$W/home/bin"
  printf '{"persistence": "%s"}\n' "$mode" >"$W/home/.config/mimir-rs/settings.json"
  # The made-up agent: a script by the name of the agent that waits.
  printf '%s\n' 'echo made-up agent' 'sleep 600' >"$W/home/bin/claude"
  # Where Claude Code would keep the sessions of that directory.
  project="$(printf '%s' "$W/home/proj" | sed 's/[^A-Za-z0-9]/-/g')"
  mkdir -p "$W/home/.claude/projects/$project"
  session="$W/home/.claude/projects/$project/0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl"
  {
    said user '{"role":"user","content":"which version?"}'
    said assistant '{"id":"m1","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{"questions":[{"question":"Which one do you mean?"}]}}]}'
  } >"$session"

  if [ "$1" = x11 ]; then start_x11 || return; else start_wayland || return; fi
  SOCKET="$W/xdg/mimir-test.sock"
  start_app
  until_shown "${label}nothing before an agent runs" "false None None 0 0" 20

  # The agent starts in the pane: the lamp counts it as soon as the core
  # has found it, without the panel and without anything else being done.
  type_line "cd ~/proj && sh ~/bin/claude"
  until_shown "${label}the lamp counts the waiting agent" "false None None 0 1" 15

  # The panel is brought out by its key and shows the agent of the pane.
  click_into_the_window
  keys chord ctrl+shift+p
  until_shown "${label}the panel shows it" "true Claude Code waiting 2 1" 15
  screenshot "$W/panel-out.png"

  # The agent answers: the panel follows the file, and nobody waits.
  said user '{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"the second"}]}' >>"$session"
  said assistant '{"id":"m2","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Then it is 2.1."}]}' >>"$session"
  until_shown "${label}the panel follows the session" "true Claude Code done 3 0" 15

  # The same key puts the panel away; the sidebar keeps asking.
  keys chord ctrl+shift+p
  until_shown "${label}the panel is put away" "false None None 0 0" 10

  # The agent ends (Ctrl+C in the pane): it is gone from the window.
  click_into_the_window
  keys chord ctrl+shift+p
  until_shown "${label}the panel is back" "true Claude Code done 3 0" 15
  ask '{"type":"input","pane":1,"bytes":[3]}' >/dev/null
  until_shown "${label}an agent that ended is gone" "true None None 0 0" 15

  # The panel is as the user left it at the next start: out, and after it
  # was put away, put away (docs/SPEC.md, "Wie der Nutzer es verlassen hat").
  stop_app
  start_app
  until_shown "${label}the panel is out again after a restart" "true None None 0 0" 20
  click_into_the_window
  keys chord ctrl+shift+p
  until_shown "${label}put away once more" "false None None 0 0" 10
  screenshot "$W/panel-away.png"
  stop_app
  start_app
  until_shown "${label}and stays put away after a restart" "false None None 0 0" 20
  # Long enough for a panel that came out late to be seen.
  sleep 3
  until_shown "${label}and is still put away a moment later" "false None None 0 0" 5

  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
  run tmux -L mimir -f /dev/null kill-server 2>/dev/null
  stop_server
}

both() { # <x11|wayland>
  series "$1" none
  series "$1" tmux
}

case "$WHICH" in
  all) both x11; both wayland ;;
  *) both "$WHICH" ;;
esac
echo "agent panel: $FAILS failed"
[ "$FAILS" -eq 0 ]
