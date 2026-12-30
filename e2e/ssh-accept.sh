#!/usr/bin/env bash
# Whole-application test: the acceptance tests 1 to 6 of docs/SPEC.md
# ("Terminal und Copy/Paste") in a pane on an SSH host, under X11 and
# Wayland, with the sessions in tmux on the host and without (bare).
#
# The host is a throwaway sshd of this user on 127.0.0.1 with throwaway keys;
# its home is a directory in the work directory. The program connects to it
# with a profile, as "Connect" on the page SSH does, its own pane on this
# machine is closed, and then e2e/acceptance.py runs exactly the steps and
# checks of e2e/run.sh in the pane on the host. Over SSH it also runs test 4
# as far as the test host allows (a picture in the clipboard lands on the
# host byte for byte and its path stands in the prompt, not run) and says as
# SKIP, with the reason, what cannot be checked here: test 3 and the agent
# attaching the picture in test 4. A SKIP is never a pass.
#
# Nothing of the user is touched: the program runs with its own HOME and
# XDG directories, its ssh reads only the configuration of this test
# (--test-ssh-config: known hosts and key of the test, never ~/.ssh), the
# tmux of the host has its own socket directory, and the display servers are
# private (probe/headless.sh). Every wait is bounded; everything started here
# is stopped by its pid.
#
# Test 6 (`!243` opens the merge request) runs here as well: the project is
# a directory on the "host", the remote is asked through the side channel,
# and what would open a browser is a stand-in the program is told of
# (--test-link-opener, as in e2e/run.sh).
#
# With MIMIR_REQUIRE_ALL=1 a step that is skipped fails the run.
#
# Build first:  ci/build-test-program.sh   (the program with test mode, in target/test-mode)
# Usage:        e2e/ssh-accept.sh [x11|wayland|all] [work-dir]
set -u
REQUIRE_ALL="${MIMIR_REQUIRE_ALL:-}"

. "$(dirname "${BASH_SOURCE[0]}")/../probe/headless.sh"
MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/e2e/ssh-accept}"
SSHD_PROGRAM=/usr/sbin/sshd
# Where the window is put: room above it for dragging out of the pane (as
# in e2e/run.sh).
WINDOW_X=0
WINDOW_Y=260

[ -x "$MIMIR" ] || { echo "missing $MIMIR; build it first" >&2; exit 2; }
require_test_mode "$MIMIR"
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,24p' "${BASH_SOURCE[0]}"; exit 2 ;; esac
for program in "$SSHD_PROGRAM" ssh ssh-keygen tmux; do
  command -v "$program" >/dev/null 2>&1 || { echo "missing $program" >&2; exit 2; }
done

# The program chooses software rendering by itself where it has to.
ICD=""

# Unix sockets have room for a short path only (the shared connection of
# ssh lies under <series>/xdg/mimir-rs/ssh). The series therefore run below
# a short link to the work directory, made here and only here.
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
RUN="$REPO/target/esa"
if [ -L "$RUN" ]; then
  [ "$(readlink "$RUN")" = "$WORK" ] || { echo "$RUN links elsewhere; not touched" >&2; exit 2; }
elif [ -e "$RUN" ]; then
  echo "$RUN is there and is no link of this script; not touched" >&2
  exit 2
else
  ln -s "$WORK" "$RUN"
fi
RESULTS_FILE="$WORK/results.txt"
: >"$RESULTS_FILE"

# As in probe/headless.sh, and every line in the results file as well.
record() { # <PASS|FAIL|GAP|NOTE|SKIP> <name> <detail>
  RESULTS+=("$1")
  [ "$1" = FAIL ] && FAILS=$((FAILS + 1))
  [ "$1" = GAP ] && GAPS=$((GAPS + 1))
  printf '%-4s  %-7s  %-34s  %s\n' "$1" "$KIND" "$2" "$3" | tee -a "$RESULTS_FILE"
}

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
# The tmux of the "host", by its own socket directory: never the user's.
host_tmux() { env -i PATH=/usr/bin:/bin TMUX_TMPDIR="$W/ht" tmux -L mimir "$@"; }
stop_host_tmux() {
  [ -n "${W:-}" ] && [ -d "$W/ht" ] && host_tmux kill-server 2>/dev/null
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

# Evaluates a Python expression over the answer to `panes_shown` (as `a`,
# and its panes by number as `panes`); prints its value.
look() { # <expression>
  local shown
  shown="$(ask '{"type":"panes_shown"}')"
  "$PY" -I -c 'import json, sys
try:
    a = json.loads(sys.argv[1])
    panes = {pane["pane"]: pane for pane in a.get("panes", [])}
    print(eval(sys.argv[2], {"a": a, "panes": panes}))
except Exception as error:
    print("no answer:", type(error).__name__)' "$shown" "$1"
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
    run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" x-pointer \
      move "$((WINDOW_X + 100)),$((WINDOW_Y + 100))" 2>>"$W/helper.log"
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
SetEnv HOME=$d/h TMUX_TMPDIR=$d/ht PATH=/usr/local/bin:/usr/bin:/bin
EOF
  # A process group of its own, ended after twenty minutes in any case.
  setsid sh -c '(sleep 1200; kill -TERM 0) >/dev/null 2>&1 & exec "$1" -D -e -f "$2"' \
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

# The home of the "host": a shell that behaves the same everywhere (plain
# prompt, no history file), as a login shell and as any other.
prepare_host_home() {
  mkdir -p "$W/h" "$W/ht"
  chmod 700 "$W/h" "$W/ht"
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/h/.bashrc"
  cp "$W/h/.bashrc" "$W/h/.profile"
}

start_mimir() { # sets APP
  # The stand-in for the browser: the number of its words and then each word,
  # a line each, appended to $W/opened. Nothing is opened.
  mkdir -p "$W/bin"
  cat >"$W/bin/opener" <<OPENER
#!/bin/sh
printf '%s\\n' "\$#" "\$@" >>'$W/opened'
OPENER
  chmod 700 "$W/bin/opener"
  spawn_app "$W/mimir.log" env SHELL=/bin/bash "$MIMIR" \
    --test-socket "$SOCKET" --test-link-opener "$W/bin/opener" \
    --test-ssh-config "$W/ssh_config" --test-position "$WINDOW_X,$WINDOW_Y"
}

# The program must end by itself on a signal and leave nothing behind.
stop_mimir() { # <label>
  local status
  [ -n "${APP:-}" ] || return 0
  # APP is the program this run started; never one found by its name.
  kill "$APP" 2>/dev/null
  wait "$APP"
  status=$?
  if [ "$status" = 0 ] && [ ! -e "$SOCKET" ] && ! pgrep -P "$APP" >/dev/null; then
    record PASS "$1clean end on SIGTERM" "exit 0, socket removed, no process left"
  else
    record FAIL "$1clean end on SIGTERM" "exit $status; see $W/mimir.log"
  fi
  APP=""
}

acceptance() { # <label>
  local status more=()
  [ "$REQUIRE_ALL" = 1 ] && more+=(--require-all)
  run timeout 900 "$PY" -I "$REPO/e2e/acceptance.py" --kind "$KIND" --socket "$SOCKET" \
    --work "$W" --window-x "$WINDOW_X" --window-y "$WINDOW_Y" --label "$1" --phase tests \
    --host-home "$W/h" --opened "$W/opened" "${more[@]}" | tee -a "$RESULTS_FILE"
  status=${PIPESTATUS[0]}
  [ "$status" = 0 ] || FAILS=$((FAILS + 1))
}

# Stops what a series started, by pid, when it cannot go on.
abort_series() {
  if [ -n "${APP:-}" ]; then
    kill "$APP" 2>/dev/null
    wait "$APP" 2>/dev/null
    APP=""
  fi
  stop_host_tmux
  stop_sshd
  stop_server
}

series() { # <x11|wayland> <none|tmux>
  local mode="$2" tmux=false local_pane profile id opened began sessions
  LABEL="ssh $2: "
  W="$RUN/${1:0:1}${2:0:1}"
  [ "$mode" = tmux ] && tmux=true
  prepare_work_dir
  KIND="$1"
  if [ ${#W} -gt 40 ]; then
    record FAIL "${LABEL}work directory" "$W is too long for the sockets (${#W} > 40 bytes)"
    return
  fi
  # The pane of this machine the program opens first; it is closed below.
  mkdir -p "$W/home/.config/mimir-rs"
  printf '%s\n' "PS1='\$ '" 'unset HISTFILE' >"$W/home/.bashrc"
  # Without a box: the home of this run is reached over the short link above,
  # and Mimir makes no box behind a link the user can move (docs/SPEC.md,
  # "Laufzeit eines Panes"). What is tested here runs on the "host".
  printf '{"persistence": "none", "pane_runtime": "plain"}\n' >"$W/home/.config/mimir-rs/settings.json"
  prepare_host_home
  start_sshd || { stop_sshd; return; }

  if [ "$1" = x11 ]; then
    start_x11
  else
    # Under Wayland a program cannot place its window; the compositor does
    # it here, without a frame, so that the test knows where the window is.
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
    start_wayland
  fi || { abort_series; return; }
  SOCKET="$W/xdg/mimir-test.sock"
  : >"$W/mimir.log"
  start_mimir
  until_look "${LABEL}the window answers" 'a["page"]' "none" 30 || { abort_series; return; }
  local_pane="$(look 'a["panes"][0]["pane"]')"

  # The profile of the test host: key login, tmux as the series wants it.
  profile="$("$PY" -I -c 'import json, sys
print(json.dumps({"type": "save_profile", "profile": {
    "id": "", "name": "Accept-Host", "host": "127.0.0.1", "port": int(sys.argv[1]),
    "user": sys.argv[2], "auth": "key", "key_path": sys.argv[3], "jump": None,
    "tmux": sys.argv[4] == "true", "agent_host": True, "layout_on_host": False,
    "shell": "host", "shell_settings": "", "clipboard_write": False,
    "purpose": "agent_host"}}))' \
    "$PORT" "$(id -un)" "$W/user_key" "$tmux")"
  id="$(ask "$profile" | "$PY" -I -c 'import json, sys
print(json.load(sys.stdin).get("profile", {}).get("id", ""))')"
  if [ -z "$id" ]; then
    record FAIL "${LABEL}save the profile" "the core kept no profile"
    abort_series; return
  fi
  record PASS "${LABEL}save the profile" "key login, tmux $tmux"

  # The window reads the profiles when the page "SSH" opens: its key, then
  # back to the panes, then "Connect".
  pointer_into_the_window
  keys chord ctrl+shift+s
  sleep 1
  ask '{"type":"show_page","page":"panes"}' >/dev/null
  opened="" began=$SECONDS
  while [ $((SECONDS - began)) -lt 15 ]; do
    opened="$(ask "{\"type\":\"open_profile_pane\",\"profile\":\"$id\"}")"
    case "$opened" in *'"done"'*) break ;; esac
    sleep 0.5
  done
  case "$opened" in
    *'"done"'*) record PASS "${LABEL}connect" "as Connect on the page SSH" ;;
    *) record FAIL "${LABEL}connect" "$opened"; abort_series; return ;;
  esac
  until_look "${LABEL}a pane on the host" 'len(panes)' "2" 30 || { abort_series; return; }

  # Only the pane on the host is left: acceptance.py takes the first pane.
  ask "{\"type\":\"close_pane\",\"pane\":$local_pane}" >/dev/null
  until_look "${LABEL}only the pane on the host" \
    "len(panes) == 1 and $local_pane not in panes" "True" 15 || { abort_series; return; }

  acceptance "$LABEL"
  screenshot "$W/$mode-end.png"
  stop_mimir "$LABEL"

  if [ "$mode" = tmux ]; then
    # The session of the pane is still there on the host.
    sessions="$(host_tmux list-sessions -F '#{session_name}' 2>/dev/null | tr '\n' ' ')"
    if [ -n "$sessions" ]; then
      record PASS "${LABEL}session outlives the program" "tmux on the host still has: $sessions"
    else
      record FAIL "${LABEL}session outlives the program" "tmux on the host has no session"
    fi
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

passed="$(grep -c '^PASS' "$RESULTS_FILE")"
failed="$(grep -c '^FAIL' "$RESULTS_FILE")"
skipped="$(grep -c '^SKIP' "$RESULTS_FILE")"
echo
echo "ssh acceptance: $passed passed, $failed failed, $skipped skipped ($FAILS failed steps); results in $RESULTS_FILE, logs and screenshots in $WORK"
[ "$FAILS" -eq 0 ] && [ "$failed" -eq 0 ] && [ "$passed" -gt 0 ]
