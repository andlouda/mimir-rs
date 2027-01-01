#!/usr/bin/env bash
# Whole-application test: the hooks of Claude Code over SSH, from end to end
# (docs/SPEC.md, "Hooks über SSH"). A throwaway sshd of this user on
# 127.0.0.1 is the "agent VM"; its home is a directory in the work
# directory. The program connects to it with a profile whose hooks are off,
# offers the setup in the pane, shows the plan on the page "Hooks", writes
# it only on "Yes, write exactly this" given with the keys, and then follows
# a made-up Claude Code (a script called "claude") that runs exactly the
# hook commands Mimir wrote, the way Claude Code runs command hooks. The
# sidebar, the overview and the agent panel must agree after every event.
# The profile also checks ("Hooks prüfen (PreToolUse)"): made-up tool calls
# go through the checking hook (a key is denied, rm is asked about, ls gets
# no decision, each within six seconds), the sidebar counts the denial and
# says when Mimir made Claude Code ask, no command stands in a file of
# Mimir, and with Mimir stopped the hook makes Claude Code ask.
# The record of the agents ("Aufzeichnung der Agenten") comes with the
# setup: a made-up PostToolUse stands in the record on this machine with its
# command and never with its output, the denial of the check as well, and
# no command stands in any log. The page "Verlauf" of the host shows the
# record, and its delete asks first and then removes the files.
# Last the hooks are removed through the page, and the settings file on the
# host must be byte for byte what it was before.
#
# Nothing of the user is touched: the program runs with its own HOME and
# XDG directories, its ssh reads only the configuration of this test
# (--test-ssh-config: known hosts, key and agent of the test, never
# ~/.ssh), and the display servers are private (probe/headless.sh). Every
# wait is bounded; everything started here is stopped by its pid.
#
# Two series per display server: tmux off (German) and tmux on (English).
# Screenshots, 1200x800 and 640x800, are left in the work directory of each
# series.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/ssh-hooks.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e-ssh-hooks}"
SSHD_PROGRAM=/usr/sbin/sshd

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,26p' "${BASH_SOURCE[0]}"; exit 2 ;; esac
for program in "$SSHD_PROGRAM" ssh ssh-keygen tmux; do
  command -v "$program" >/dev/null 2>&1 || { echo "missing $program" >&2; exit 2; }
done

# The program chooses software rendering by itself where it has to.
ICD=""

# Unix sockets have room for a short path only: the shared connection of
# ssh under <series>/xdg/mimir-rs/ssh (at most 90 bytes) and the socket of
# the hooks under <home of the host>/.mimir-rs (at most 100). The series
# therefore run below a short link to the work directory, made here and
# only here.
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
RUN="$REPO/target/esh"
if [ -L "$RUN" ]; then
  [ "$(readlink "$RUN")" = "$WORK" ] || { echo "$RUN links elsewhere; not touched" >&2; exit 2; }
elif [ -e "$RUN" ]; then
  echo "$RUN is there and is no link of this script; not touched" >&2
  exit 2
else
  ln -s "$WORK" "$RUN"
fi

SSHD=""
stop_sshd() {
  if [ -n "$SSHD" ]; then
    # Its own process group: sshd, the connections it serves and the guard.
    kill -TERM -- "-$SSHD" 2>/dev/null
    kill -TERM "$SSHD" 2>/dev/null
    wait "$SSHD" 2>/dev/null
    SSHD=""
  fi
}
# The tmux server of the "host" (sessions of the profile with tmux), by
# its own socket directory: never the user's.
stop_host_tmux() {
  [ -n "${W:-}" ] && [ -d "$W/ht" ] &&
    env -i PATH=/usr/bin:/bin TMUX_TMPDIR="$W/ht" tmux -L mimir kill-server 2>/dev/null
  return 0
}
trap 'stop_sshd; stop_host_tmux; cleanup' EXIT

# One request to the test interface; prints the answer.
ask() { # <json>
  "$PY" -I - "$SOCKET" "$1" <<'PYEOF'
import socket, sys, time
path, request = sys.argv[1], sys.argv[2]
deadline = time.time() + 30
while True:
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(60)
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

# Evaluates a Python expression over the answer to `panes_shown` (as `a`)
# and the answer to `agents_shown` (as `p`); prints its value.
look() { # <expression>
  local shown panel
  shown="$(ask '{"type":"panes_shown"}')"
  panel="$(ask '{"type":"agents_shown"}')"
  "$PY" -I -c 'import json, sys
try:
    a = json.loads(sys.argv[1])
    p = json.loads(sys.argv[2])
    panes = {pane["pane"]: pane for pane in a.get("panes", [])}
    print(eval(sys.argv[3], {"a": a, "p": p, "panes": panes}))
except Exception as error:
    print("no answer:", type(error).__name__)' "$shown" "$panel" "$1"
}

# Waits until an expression gives the expected value, at most so many
# seconds; records PASS or FAIL. Returns 1 on FAIL.
until_look() { # <name> <expression> <expected> <seconds>
  local got="" began=$SECONDS
  while [ $((SECONDS - began)) -lt "$4" ]; do
    got="$(look "$2")"
    [ "$got" = "$3" ] && { record PASS "$1" "$got (after $((SECONDS - began)) s)"; return 0; }
    sleep 0.5
  done
  record FAIL "$1" "expected $3, got $got after $4 s"
  return 1
}

keys() { # <steps of the input helper>
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-key "$@" 2>>"$W/helper.log"
  else
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" wl-key "$@" 2>>"$W/helper.log"
  fi
}
# Puts the pointer over the window without a click: under X11 without a
# window manager the keys go to the window under the pointer.
pointer_into_the_window() {
  if [ "$KIND" = x11 ]; then
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-pointer move 600,400 2>>"$W/helper.log"
  fi
  return 0
}

screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}
# The window at 1200x800 and at 640x800, a picture each.
pictures() { # <name>
  local size
  for size in 1200x800 640x800; do
    ask "{\"type\":\"resize_window\",\"width\":${size%x*},\"height\":${size#*x}}" >/dev/null
    sleep 1.5
    screenshot "$W/$1-$LANGUAGE_SHOWN-${size%x*}.png"
  done
  ask '{"type":"resize_window","width":1200,"height":800}' >/dev/null
  sleep 1
}

# Presses Tab on the page "Hooks" until the window says the keyboard is on
# a control of this kind, at most 40 times; then Enter, as the user does.
press_on_hooks_page() { # <name> <kind>
  local tabs=0 at
  pointer_into_the_window
  while [ "$tabs" -lt 40 ]; do
    at="$(look 'a["keyboard"]')"
    if [ "$at" = "$2" ]; then
      keys key Return
      record PASS "$1" "Enter on $2 after $tabs Tab"
      return 0
    fi
    keys key Tab
    tabs=$((tabs + 1))
    sleep 0.2
  done
  record FAIL "$1" "the keyboard never came to $2 (last: $at)"
  return 1
}

# A trigger line for the made-up Claude Code: "<Event> [matcher target]".
trigger() { # <line>
  timeout 15 sh -c 'printf "%s\n" "$1" >"$2"' trigger "$1" "$W/h/claude.fifo" ||
    record FAIL "trigger $1" "the made-up claude does not read"
}

# A tool call through the made-up Claude Code: the hooks of PreToolUse run,
# and the decision the checking hook printed must be the expected one, with
# its rule, within the bound (6 s: the hook's own 3 s and room for the
# interpreter on a busy Pi).
check_call() { # <name> <tool> <command> <deny|ask|none> <rule or ->
  local hex before after=0 got tool decision rule ms i
  hex="$(printf '%s' "$3" | od -An -tx1 | tr -d ' \n')"
  before="$(cat "$W/h/decisions.log" 2>/dev/null | wc -l)"
  trigger "PreToolUse $2 $hex"
  for i in $(seq 60); do
    after="$(cat "$W/h/decisions.log" 2>/dev/null | wc -l)"
    [ "$after" -gt "$before" ] && break
    sleep 0.25
  done
  if [ "$after" -le "$before" ]; then
    record FAIL "$LABEL$1" "no decision was written"
    return 1
  fi
  got="$(tail -n 1 "$W/h/decisions.log")"
  read -r tool decision rule ms <<<"$got"
  if [ "$tool $decision $rule" = "$2 $4 $5" ] && [ "$ms" -lt 6000 ]; then
    record PASS "$LABEL$1" "$decision $rule in $ms ms"
  else
    record FAIL "$LABEL$1" "expected $2 $4 $5 within 6000 ms, got $got"
  fi
}

# Waits until the log of the hooks has an entry with this word: what the core
# did with the question of a call, never the call itself.
until_hook_entry() { # <name> <word>
  local log="$W/home/.local/state/mimir-rs/audit/hooks/audit.log" began=$SECONDS
  while [ $((SECONDS - began)) -lt 15 ]; do
    grep -qs "\"tool\":\"$2\"" "$log" && { record PASS "$LABEL$1" "$2 (after $((SECONDS - began)) s)"; return 0; }
    sleep 0.5
  done
  record FAIL "$LABEL$1" "no entry $2 in the log of the hooks"
  return 1
}

# What the window must say of the pane of the agent, in the sidebar and in
# the overview alike, and what the agent panel says.
agrees() { # <name> <state> <waits_for or None> <subagents> <panel state>
  local expression
  expression="(panes[$AGENT_PANE]['sidebar'] == panes[$AGENT_PANE]['overview'] and panes[$AGENT_PANE]['sidebar']['state'], panes[$AGENT_PANE]['sidebar']['waits_for'], panes[$AGENT_PANE]['sidebar']['subagents'], panes[$AGENT_PANE]['source'], p['state'])"
  until_look "$LABEL$1" "$expression" "('$2', $3, $4, 'hooks', '$5')" 20
}

# Copies a file, or notes that there is none.
keep() { # <file> <copy>
  if [ -e "$1" ]; then cp -p -- "$1" "$2"; else : >"$2.absent"; fi
}
# Whether a file is again what it was when it was kept.
same_as_kept() { # <name> <file> <copy>
  if [ -e "$3.absent" ]; then
    if [ -e "$2" ]; then
      record FAIL "$1" "$2 was absent before and is there now"
    else
      record PASS "$1" "absent before and after"
    fi
  else
    compare "$1" "$3" "$2" "$2"
  fi
}

start_sshd() {
  local port d="$W" i
  for key in host_key user_key; do
    ssh-keygen -q -t ed25519 -N "" -C "mimir-e2e-$key" -f "$d/$key" || return 1
  done
  cp "$d/user_key.pub" "$d/authorized_keys"
  port="$("$PY" -I -c 'import socket
s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
  PORT="$port"
  cat >"$d/sshd_config" <<EOF
Port $port
ListenAddress 127.0.0.1
HostKey $d/host_key
PidFile $d/sshd.pid
AuthorizedKeysFile $d/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PrintMotd no
PrintLastLog no
AllowStreamLocalForwarding yes
SetEnv HOME=$d/h TMUX_TMPDIR=$d/ht PATH=/usr/local/bin:/usr/bin:/bin
EOF
  # A process group of its own, ended after ten minutes in any case.
  setsid sh -c '(sleep 600; kill -TERM 0) >/dev/null 2>&1 & exec "$1" -D -e -f "$2"' \
    sshd "$SSHD_PROGRAM" "$d/sshd_config" </dev/null >/dev/null 2>>"$d/sshd.log" &
  SSHD=$!
  for i in $(seq 100); do
    if "$PY" -I -c 'import socket, sys
socket.create_connection(("127.0.0.1", int(sys.argv[1])), 0.2)' "$port" 2>/dev/null; then
      printf '[127.0.0.1]:%s %s\n' "$port" "$(cut -d' ' -f1,2 "$d/host_key.pub")" >"$d/known_hosts"
      # The only configuration the program's ssh reads.
      cat >"$d/ssh_config" <<EOF
Host *
  UserKnownHostsFile $d/known_hosts
  GlobalKnownHostsFile /dev/null
  StrictHostKeyChecking yes
  IdentitiesOnly yes
  IdentityAgent none
  IdentityFile $d/user_key
  PasswordAuthentication no
  KbdInteractiveAuthentication no
EOF
      return 0
    fi
    sleep 0.1
  done
  record FAIL "${LABEL}start sshd" "see $d/sshd.log"
  return 1
}

# The home of the "host": the made-up Claude Code, its project and session.
prepare_host_home() {
  local project
  mkdir -p "$W/h/bin" "$W/h/proj" "$W/ht"
  chmod 700 "$W/h" "$W/ht"
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/h/.bashrc"
  cp "$W/h/.bashrc" "$W/h/.profile"
  mkfifo "$W/h/claude.fifo"
  project="$(printf '%s' "$W/h/proj" | sed 's/[^A-Za-z0-9]/-/g')"
  mkdir -p "$W/h/.claude/projects/$project"
  SESSION_ID=3f1d2c4b-8a7e-4c1d-9b2a-5e6f7a8b9c0d
  printf '{"type":"user","timestamp":"2026-12-21T10:00:00Z","message":{"role":"user","content":"made-up prompt"}}\n' \
    >"$W/h/.claude/projects/$project/$SESSION_ID.jsonl"
  # Started as "sh ~/bin/claude", which is how Mimir sees an agent in a
  # script. It reads one trigger at a time from the FIFO.
  cat >"$W/h/bin/claude" <<'EOF'
# made-up Claude Code for e2e/ssh-hooks.sh
echo made-up claude
while :; do
  if read -r line <"$HOME/claude.fifo"; then
    [ "$line" = quit ] && exit 0
    python3 -I "$HOME/bin/run-hooks.py" $line
  fi
done
EOF
  # Runs the command hooks of ~/.claude/settings.json for one event, as
  # Claude Code runs them: every matching command with `sh -c`, the event
  # as JSON on its input, in the directory of the session, with a timeout.
  cat >"$W/h/bin/run-hooks.py" <<EOF
import json, os, re, subprocess, sys, time

SESSION = "$SESSION_ID"
event = sys.argv[1]
target = sys.argv[2] if len(sys.argv) > 2 else ""
log = open(os.path.join(os.environ["HOME"], "hooks-run.log"), "a")
try:
    with open(os.path.join(os.environ["HOME"], ".claude", "settings.json")) as f:
        hooks = json.load(f).get("hooks", {})
except (OSError, ValueError):
    hooks = {}
cwd = os.getcwd()
data = {
    "session_id": SESSION,
    "transcript_path": "",
    "cwd": cwd,
    "permission_mode": "default",
    "hook_event_name": event,
}
if event == "Notification":
    data.update(notification_type=target, message="made-up notice")
elif event == "SessionStart":
    data.update(source=target or "startup")
elif event == "UserPromptSubmit":
    data.update(prompt="made-up prompt")
elif event in ("Stop", "SubagentStop"):
    data.update(stop_hook_active=False)
if event in ("SubagentStart", "SubagentStop"):
    data.update(agent_type=target or "general-purpose", agent_id=sys.argv[3] if len(sys.argv) > 3 else target or "a")
if event == "PreToolUse":
    # "PreToolUse <tool> <the command or path in hex>"
    said = bytes.fromhex(sys.argv[3]).decode() if len(sys.argv) > 3 else ""
    given = {"command": said, "description": "made-up"} if target == "Bash" else {"file_path": said}
    data.update(tool_name=target, tool_input=given, tool_use_id="toolu_e2e")
    # Where the hook of this pane sends, for the run without Mimir.
    with open(os.path.join(os.environ["HOME"], "hook-env"), "w") as kept:
        kept.write(os.environ.get("MIMIR_PANE_MARK", "") + "\n" + os.environ.get("MIMIR_HOOK_SOCKET", "") + "\n")
if event in ("PostToolUse", "PostToolUseFailure"):
    # "PostToolUse <tool> <the command in hex>": what the record keeps,
    # and an output it must never keep.
    said = bytes.fromhex(sys.argv[3]).decode() if len(sys.argv) > 3 else ""
    data.update(tool_name=target, tool_input={"command": said, "description": "made-up"},
                tool_response={"stdout": "e2e-output-never-kept"}, tool_use_id="toolu_e2e",
                duration_ms=7)
decision, rule = "none", "-"
started = time.monotonic()
ran = 0
for group in hooks.get(event, []):
    matcher = group.get("matcher", "")
    if matcher not in ("", "*"):
        if not target or not re.fullmatch(matcher, target):
            continue
    for hook in group.get("hooks", []):
        if hook.get("type") != "command":
            continue
        env = dict(os.environ, CLAUDE_PROJECT_DIR=cwd)
        try:
            done = subprocess.run(["sh", "-c", hook["command"]], input=json.dumps(data).encode(),
                                  cwd=cwd, env=env, timeout=hook.get("timeout", 60),
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
            code = done.returncode
            printed = done.stdout.decode(errors="replace").strip()
            if event == "PreToolUse" and code == 0 and printed:
                specific = json.loads(printed).get("hookSpecificOutput", {})
                decision = specific.get("permissionDecision", "unreadable")
                found = re.search(r"\(rule ([a-z_]+)\)", specific.get("permissionDecisionReason", ""))
                rule = found.group(1) if found else "-"
        except subprocess.TimeoutExpired:
            code = "timeout"
        except ValueError:
            decision = "unreadable"
        ran += 1
        log.write(f"{event} {target}: exit {code}\n")
log.write(f"{event} {target}: {ran} command(s)\n")
if event == "PreToolUse":
    took = int((time.monotonic() - started) * 1000)
    with open(os.path.join(os.environ["HOME"], "decisions.log"), "a") as decisions:
        decisions.write(f"{target} {decision} {rule} {took}\n")
EOF
}

start_app() {
  spawn_app "$W/mimir.log" env SHELL=/bin/bash LC_ALL="$LOCALE" "$MIMIR" \
    --test-socket "$SOCKET" --test-ssh-config "$W/ssh_config" \
    --test-position 0,0 --test-size 1200,800
}
stop_app() {
  [ -n "${APP:-}" ] || return 0
  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
  APP=""
}

# Stops what a series started, by pid, when it cannot go on.
abort_series() {
  stop_app
  stop_host_tmux
  stop_sshd
  stop_server
}

series() { # <x11|wayland> <none|tmux>
  local mode="$2" tmux=false local_pane profile id first before
  LABEL="$1 $2: "
  W="$RUN/${1:0:1}${2:0:1}"
  if [ "$mode" = tmux ]; then
    tmux=true LOCALE=en_US.UTF-8 LANGUAGE_SHOWN=en
  else
    LOCALE=de_DE.UTF-8 LANGUAGE_SHOWN=de
  fi
  prepare_work_dir
  if [ ${#W} -gt 40 ]; then
    record FAIL "${LABEL}work directory" "$W is too long for the sockets (${#W} > 40 bytes)"
    return
  fi
  mkdir -p "$W/home/.config/mimir-rs"
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  # Without a box: the home of this run is reached over the short link above,
  # and Mimir makes no box behind a link the user can move (docs/SPEC.md,
  # "Laufzeit eines Panes"). What is tested here runs on the "host".
  printf '{"persistence": "none", "pane_runtime": "plain"}\n' >"$W/home/.config/mimir-rs/settings.json"
  prepare_host_home
  start_sshd || { stop_sshd; return; }

  if [ "$1" = x11 ]; then start_x11; else start_wayland; fi || { abort_series; return; }
  SOCKET="$W/xdg/mimir-test.sock"
  start_app
  until_look "${LABEL}the window answers" 'a["page"]' "none" 30 || { abort_series; return; }
  local_pane="$(look 'a["panes"][0]["pane"]')"

  # The profile: agents are looked for on the host, its hooks are off.
  profile="$("$PY" -I -c 'import json, sys
print(json.dumps({"type": "save_profile", "profile": {
    "id": "", "name": "Agent-VM", "host": "127.0.0.1", "port": int(sys.argv[1]),
    "user": sys.argv[2], "auth": "key", "key_path": sys.argv[3], "jump": None,
    "tmux": sys.argv[4] == "true", "agent_host": True, "layout_on_host": False,
    "shell": "host", "shell_settings": "", "clipboard_write": False,
    "hooks_check": True, "purpose": "agent_host"}}))' \
    "$PORT" "$(id -un)" "$W/user_key" "$tmux")"
  id="$(ask "$profile" | "$PY" -I -c 'import json, sys
print(json.load(sys.stdin).get("profile", {}).get("id", ""))')"
  if [ -z "$id" ]; then
    record FAIL "${LABEL}save the profile" "the core kept no profile"
    abort_series; return
  fi
  record PASS "${LABEL}save the profile" "hooks off, checking wanted, tmux $tmux"

  # The window reads the profiles when the page "SSH" opens: its key, then
  # back to the panes.
  pointer_into_the_window
  keys chord ctrl+shift+s
  sleep 1
  ask '{"type":"show_page","page":"panes"}' >/dev/null
  local opened="" began=$SECONDS
  while [ $((SECONDS - began)) -lt 15 ]; do
    opened="$(ask "{\"type\":\"open_profile_pane\",\"profile\":\"$id\"}")"
    case "$opened" in *'"done"'*) break ;; esac
    sleep 0.5
  done
  case "$opened" in
    *'"done"'*) record PASS "${LABEL}connect" "as Connect on the page SSH" ;;
    *) record FAIL "${LABEL}connect" "$opened"; abort_series; return ;;
  esac

  # Claude Code is on the host (~/.claude is there) and its hooks are not:
  # the pane offers the setup.
  until_look "${LABEL}the pane offers the setup" 'a["hooks_offer"] is not None' "True" 60 ||
    { abort_series; return; }
  first="$(look 'a["hooks_offer"]')"
  ask "{\"type\":\"close_pane\",\"pane\":$local_pane}" >/dev/null
  until_look "${LABEL}only the SSH pane is left" "sorted(panes) == [$first]" "True" 15
  pictures offer

  # What is there before the setup, to compare after the removal.
  keep "$W/h/.claude/settings.json" "$W/host-settings.before"
  keep "$W/home/.config/mimir-rs/settings.json" "$W/app-settings.before"
  keep "$W/home/.local/share/mimir-rs/claude/settings.json" "$W/app-claude-settings.before"

  # "Set up": the page "Hooks" with the plan; nothing is written yet.
  ask '{"type":"answer_hooks_offer","set_up":true}' >/dev/null
  until_look "${LABEL}the page shows the plan" '(a["page"], a["host_plan"])' "('hooks', 'set_up')" 30 ||
    { abort_series; return; }
  if [ -e "$W/host-settings.before.absent" ] && [ -e "$W/h/.claude/settings.json" ]; then
    record FAIL "${LABEL}nothing before the yes" "the file on the host was written"
  else
    record PASS "${LABEL}nothing before the yes" "the file on the host is as it was"
  fi
  pictures plan

  # "Yes, write exactly this", with the keys of the user.
  press_on_hooks_page "${LABEL}yes to the plan" host_confirm
  until_look "${LABEL}the setup is done" '(a["host_outcome"], a["host_busy"])' "('set_up', False)" 30
  # Every command of Mimir's starts with "/bin/sh -c '...' mimir-hook".
  if grep -q 'mimir-hook' "$W/h/.claude/settings.json" 2>/dev/null; then
    record PASS "${LABEL}Mimir's entries on the host" "$(grep -o 'mimir-hook' "$W/h/.claude/settings.json" | wc -l) commands"
  else
    record FAIL "${LABEL}Mimir's entries on the host" "no entry of Mimir in ~/.claude/settings.json"
  fi
  pictures hooks-page

  # A new pane after the setup carries the socket of the hooks; the agent
  # starts there.
  ask '{"type":"show_page","page":"panes"}' >/dev/null
  before="$(look 'sorted(panes)')"
  ask "{\"type\":\"open_profile_pane\",\"profile\":\"$id\"}" >/dev/null
  until_look "${LABEL}a second pane on the host" 'len(panes)' "2" 30 ||
    { abort_series; return; }
  AGENT_PANE="$(look "[pane for pane in panes if pane not in $before][0]")"
  sleep 2
  "$PY" -I -c 'import json, sys
print(json.dumps({"type": "input", "pane": int(sys.argv[1]),
                  "bytes": list(b"cd ~/proj && sh ~/bin/claude\r")}))' "$AGENT_PANE" |
    { read -r request; ask "$request" >/dev/null; }
  until_look "${LABEL}the agent is found" "panes[$AGENT_PANE]['sidebar'] is not None" "True" 30
  pointer_into_the_window
  keys chord ctrl+shift+p
  until_look "${LABEL}the panel is out" 'p["panel"]' "True" 10

  trigger "SessionStart startup"
  trigger "UserPromptSubmit"
  agrees "a prompt: working" working None 0 working
  # As Claude Code does it: a call begins, its dialog is told, the user says
  # yes and the call ends. A notice without a call would stand over the end of
  # the turn (docs/SPEC.md, finding AS2-1). And each subagent has an id of its
  # own: by the id Mimir tells them apart.
  local call
  call="Bash $(printf '%s' 'make test' | od -An -tx1 | tr -d ' \n')"
  trigger "PreToolUse $call"
  trigger "Notification permission_prompt"
  agrees "a permission: waiting" waiting "'permission'" 0 waiting
  trigger "PostToolUse $call"
  agrees "the permission is answered: working" working None 0 working
  trigger "SubagentStart general-purpose s1"
  trigger "SubagentStart general-purpose s2"
  trigger "Stop"
  agrees "waits for 2 subagents" working "'subagents'" 2 working
  trigger "SubagentStop general-purpose s1"
  trigger "SubagentStop general-purpose s2"
  agrees "the subagents are done" done None 0 done
  until_look "${LABEL}the host says: hooks on" "panes[$AGENT_PANE]['host_tag']" "on" 10

  # Checking (docs/SPEC.md, "Hooks prüfen (PreToolUse)"): the made-up
  # Claude Code runs the hooks of PreToolUse as Claude Code does, and the
  # decision each one printed is in ~/decisions.log of the host.
  if grep -q 'mimir-check' "$W/h/.claude/settings.json" 2>/dev/null &&
    grep -q 'Read(~/.ssh/\*\*)' "$W/h/.claude/settings.json"; then
    record PASS "${LABEL}checking set up" "PreToolUse entry and deny rules on the host"
  else
    record FAIL "${LABEL}checking set up" "no checking entry or no deny rules in ~/.claude/settings.json"
  fi
  check_call "a key: denied" Bash 'cat ~/.ssh/id_ed25519' deny ssh_files
  check_call "rm: asked" Bash 'rm -rf x' ask rm
  # The hook of a host never allows: it tells the core of its call, and the same
  # question stands in Mimir's window (docs/SPEC.md, "Wer am Socket antwortet").
  until_hook_entry "the question of the host is in the window" hook_held
  check_call "ls: no decision" Bash 'ls' none -
  # The harmless call beside it does not end the question of the hook (docs/
  # SPEC.md, "Der Agent fragt gerade selbst etwas"): only the end of the call
  # that asked does, once its dialog was told, as Claude Code does it.
  until_look "${LABEL}a call beside it leaves the question" "panes[$AGENT_PANE]['check']" "asking rm" 15
  trigger "Notification permission_prompt"
  agrees "the dialog of the hook: waiting" waiting "'permission'" 0 waiting
  trigger "PostToolUse Bash $(printf '%s' 'rm -rf x' | od -An -tx1 | tr -d ' \n')"
  until_look "${LABEL}the sidebar counts the denial" "panes[$AGENT_PANE]['check']" "denied 1 ssh_files" 15
  # Its call is over, and nobody answered in the window: it was the terminal.
  until_hook_entry "answered by hand, the question leaves the window" hook_held_by_hand
  check_call "rm again: asked" Bash 'rm -rf y' ask rm
  until_look "${LABEL}the sidebar says Mimir asks" "panes[$AGENT_PANE]['check']" "asking rm" 15
  pictures checking
  ask '{"type":"show_page","page":"overview_agents"}' >/dev/null
  until_look "${LABEL}the overview of the agents with the check" '(a["page"], a["overview_view"])' "('overview', 'agents')" 10
  pictures overview-checking
  ask '{"type":"show_page","page":"panes"}' >/dev/null
  # The command of the checking entry, for the run without Mimir.
  "$PY" -I -c 'import json, sys
hooks = json.load(open(sys.argv[1])).get("hooks", {})
for group in hooks.get("PreToolUse", []):
    for hook in group.get("hooks", []):
        if "mimir-check" in hook.get("command", ""):
            print(hook["command"])' "$W/h/.claude/settings.json" >"$W/check-command"
  # The record of the agents ("Aufzeichnung der Agenten"): on by default
  # with the setup. A made-up tool call is kept with its command and its
  # time, never with its output; the denial and the questions of the
  # checking hook are kept as well. The record is the one place where a
  # command may stand (it is no log); it lies beside the data, for the user
  # alone.
  RECORD_DIR="$W/home/.local/share/mimir-rs-record"
  trigger "PostToolUse Bash $(printf '%s' 'make e2e-record' | od -An -tx1 | tr -d ' \n')"
  local began=$SECONDS
  until grep -rqs 'make e2e-record' "$RECORD_DIR" || [ $((SECONDS - began)) -ge 15 ]; do
    sleep 0.5
  done
  if grep -rqs 'make e2e-record' "$RECORD_DIR"; then
    record PASS "${LABEL}the record keeps the tool call" "after $((SECONDS - began)) s"
  else
    record FAIL "${LABEL}the record keeps the tool call" "no 'make e2e-record' below $RECORD_DIR"
  fi
  if grep -rqs 'e2e-output-never-kept' "$RECORD_DIR" "$W/home" "$W/xdg"; then
    record FAIL "${LABEL}no output in the record" "the output of a tool was kept"
  else
    record PASS "${LABEL}no output in the record" "command and time only"
  fi
  if grep -rqs 'ssh_files' "$RECORD_DIR"; then
    record PASS "${LABEL}the record keeps the denial" "Check deny ssh_files"
  else
    record FAIL "${LABEL}the record keeps the denial" "no verdict of the checking hook in the record"
  fi
  if [ "$(stat -c %a "$RECORD_DIR" 2>/dev/null)" = 700 ]; then
    record PASS "${LABEL}the record is the user's alone" "0700"
  else
    record FAIL "${LABEL}the record is the user's alone" "mode $(stat -c %a "$RECORD_DIR" 2>/dev/null)"
  fi
  # The page "Verlauf" of the host shows it, and its delete takes a second
  # step and removes the files.
  ask "{\"type\":\"show_record\",\"profile\":\"$id\"}" >/dev/null
  until_look "${LABEL}the page Verlauf" 'a["page"]' "record" 10
  local shown
  for _ in $(seq 30); do
    shown="$(ask '{"type":"record_shown"}')"
    case "$shown" in *'"tools":0'* | *'"record":null'*) sleep 0.5 ;; *) break ;; esac
  done
  if "$PY" -I -c 'import json, sys
r = json.loads(sys.argv[1])["record"]
sys.exit(0 if r and r["of"] == "host" and r["tools"] >= 1 and r["checks"] >= 1 and r["from_host"] == r["entries"] else 1)' "$shown"; then
    record PASS "${LABEL}the page Verlauf shows the record" "$shown"
  else
    record FAIL "${LABEL}the page Verlauf shows the record" "$shown"
  fi
  pictures record
  ask '{"type":"press_on_record_page","control":"delete"}' >/dev/null
  if ask '{"type":"record_shown"}' | grep -q '"delete_asked":true' &&
    grep -rqs 'make e2e-record' "$RECORD_DIR"; then
    record PASS "${LABEL}delete asks first" "nothing removed before the yes"
  else
    record FAIL "${LABEL}delete asks first" "no question, or removed at once"
  fi
  ask '{"type":"press_on_record_page","control":"confirm_delete"}' >/dev/null
  began=$SECONDS
  until ! grep -rqs 'make e2e-record' "$RECORD_DIR" || [ $((SECONDS - began)) -ge 10 ]; do
    sleep 0.5
  done
  if grep -rqs 'make e2e-record' "$RECORD_DIR"; then
    record FAIL "${LABEL}delete removes the record" "the command is still below $RECORD_DIR"
  else
    record PASS "${LABEL}delete removes the record" "$(ask '{"type":"record_shown"}')"
  fi
  ask '{"type":"show_page","page":"panes"}' >/dev/null
  # No command text in any log of Mimir; the record of the agents is no
  # log and is looked at above.
  if grep -rq --exclude-dir=mimir-rs-record -e 'id_ed25519' -e 'rm -rf' -e 'make e2e-record' \
    "$W/home" "$W/xdg" 2>/dev/null; then
    record FAIL "${LABEL}no command in a log" "a command stands in a file of Mimir"
  else
    record PASS "${LABEL}no command in a log" "only verdicts and rules"
  fi

  ask '{"type":"show_page","page":"overview_agents"}' >/dev/null
  until_look "${LABEL}the overview of the agents" '(a["page"], a["overview_view"])' "('overview', 'agents')" 10
  pictures overview-agents

  # Removal through the page: "Remove", then the yes to its plan.
  ask '{"type":"show_page","page":"hooks"}' >/dev/null
  until_look "${LABEL}the page Hooks again" 'a["page"]' "hooks" 10
  press_on_hooks_page "${LABEL}remove" host_remove
  until_look "${LABEL}the plan of the removal" 'a["host_plan"]' "remove" 30
  press_on_hooks_page "${LABEL}yes to the removal" host_confirm
  until_look "${LABEL}the removal is done" '(a["host_outcome"], a["host_busy"])' "('removed', False)" 30
  same_as_kept "${LABEL}the file on the host is as before" "$W/h/.claude/settings.json" "$W/host-settings.before"
  same_as_kept "${LABEL}Mimir's settings are as before" "$W/home/.config/mimir-rs/settings.json" "$W/app-settings.before"
  same_as_kept "${LABEL}Mimir's own Claude file is as before" \
    "$W/home/.local/share/mimir-rs/claude/settings.json" "$W/app-claude-settings.before"

  trigger quit
  stop_app

  # Mimir stopped: the checking hook of the pane (its command as it was
  # written, its socket and mark as the pane had them) makes Claude Code
  # ask, within the bound.
  if [ -s "$W/check-command" ] && [ -s "$W/h/hook-env" ]; then
    local stopped
    stopped="$("$PY" -I -c 'import json, os, subprocess, sys, time
command = open(sys.argv[1]).read().strip()
mark, socket = (open(sys.argv[2]).read().split("\n") + ["", ""])[:2]
event = {"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}}
env = dict(os.environ, HOME=sys.argv[3], MIMIR_PANE_MARK=mark, MIMIR_HOOK_SOCKET=socket)
started = time.monotonic()
done = subprocess.run(["sh", "-c", command], input=json.dumps(event).encode(), env=env,
                      stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=15)
took = int((time.monotonic() - started) * 1000)
said = json.loads(done.stdout or b"{}").get("hookSpecificOutput", {})
print(done.returncode, said.get("permissionDecision", "none"), took)' \
      "$W/check-command" "$W/h/hook-env" "$W/h" 2>&1)"
    case "$stopped" in
      "0 ask "*)
        if [ "${stopped##* }" -lt 6000 ]; then
          record PASS "${LABEL}Mimir stopped: asked" "$stopped"
        else
          record FAIL "${LABEL}Mimir stopped: asked" "too slow: $stopped"
        fi
        ;;
      *) record FAIL "${LABEL}Mimir stopped: asked" "$stopped" ;;
    esac
  else
    record FAIL "${LABEL}Mimir stopped: asked" "no checking command or no environment of the pane was kept"
  fi

  stop_host_tmux
  stop_sshd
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
echo "ssh hooks: $FAILS failed"
[ "$FAILS" -eq 0 ]
