# Shared by the probe scripts: private X11 and Wayland servers and clients
# with an empty environment, their own HOME and their own XDG_RUNTIME_DIR, so
# that the user's session and clipboard are never touched.
#
# Source this file. The caller sets W (work directory of one environment)
# before it calls prepare_work_dir and start_x11 or start_wayland.

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HELPER="$REPO/probe/clipboard-helper.py"
PY=/usr/bin/python3
# Software rendering where the Mesa CPU driver is installed (needed on the Pi).
# The file is called after the processor on Debian 12 and `lvp_icd.json` on
# Debian 13; never the one of another processor.
ICD=""
for icd in "/usr/share/vulkan/icd.d/lvp_icd.$(uname -m).json" /usr/share/vulkan/icd.d/lvp_icd.json; do
  if [ -f "$icd" ]; then ICD="$icd"; break; fi
done
TEXT_TYPE='text/plain;charset=utf-8'

PIDS=()
RESULTS=()
FAILS=0
GAPS=0
W=""
KIND=""
ENVV=()
XVFB_ARGS=()
SERVER_PID=""

cleanup() {
  local pid
  for pid in "${PIDS[@]:-}"; do
    [ -n "$pid" ] && kill "$pid" 2>/dev/null
  done
  pkill -P $$ 2>/dev/null
}
trap cleanup EXIT

env_for() { # <work dir>: fills CLEAN with the command line of an empty environment
  # TMUX_TMPDIR: a tmux server started in a test gets a socket of its own
  # and never meets the tmux servers of the user.
  CLEAN=(env -i PATH=/usr/bin:/bin HOME="$1/home" XDG_RUNTIME_DIR="$1/xdg"
    XDG_CONFIG_HOME="$1/home/.config" XDG_CACHE_HOME="$1/home/.cache"
    XDG_DATA_HOME="$1/home/.local/share" TMUX_TMPDIR="$1/tmux" LC_ALL=C.UTF-8)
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
stop_server() {
  kill "$SERVER_PID" 2>/dev/null
  wait "$SERVER_PID" 2>/dev/null
}

# What every program built with test mode holds and no other
# (crates/mimir-ui/src/test_mode.rs, MARK).
TEST_MODE_MARK='mimir-test-interface-is-in-this-program'
# The tests of the whole program drive it through the test interface, which
# only a program built with test mode has (docs/SPEC.md, "Testmodus"). A
# release program refuses `--test-socket` as a wrong argument; said here,
# before a test waits for a socket that never comes.
require_test_mode() { # <program>
  if ! grep -a -q -F -e "$TEST_MODE_MARK" -- "$1"; then
    echo "$1 is not there or was built without test mode; build it with: ci/build-test-program.sh" >&2
    exit 2
  fi
}

# A command in the environment of the running test server.
run() { clean_env "$W" "${ENVV[@]}" "$@"; }
# Starts a program in the background in the clean environment. `exec` makes
# APP the program itself. A test stops what it started by this number and
# never a process it finds by name: the user's own Mimir may run on this
# machine at the same time.
spawn_app() { # <log file> <command...>: sets APP
  local log="$1"
  shift
  env_for "$W"
  (exec "${CLEAN[@]}" "${ENVV[@]}" "$@") >>"$log" 2>&1 &
  APP=$!
}
helper() { run timeout 60 "$PY" -I "$HELPER" "$@" 2>>"$W/helper.log"; }

wait_file() { # <path> [seconds, default 20]
  local i
  for i in $(seq $((${2:-20} * 10))); do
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

prepare_work_dir() {
  rm -rf "$W"
  mkdir -p "$W/home" "$W/xdg" "$W/tmux"
  chmod 700 "$W/xdg" "$W/tmux"
  : >"$W/helper.log"
}

# Both return 1 after recording a FAIL when the server does not come up.
start_x11() {
  KIND=x11
  COPY=x-copy
  PASTE=x-paste
  local n display="" i
  for n in 91 92 93 94 95 96 97 98 99; do
    if [ ! -e "/tmp/.X$n-lock" ] && [ ! -e "/tmp/.X11-unix/X$n" ]; then
      display=":$n"
      break
    fi
  done
  [ -n "$display" ] || { record FAIL "start Xvfb" "no free display between :91 and :99"; return 1; }
  # XVFB_ARGS: more arguments for the server, such as -fbdir for a test
  # that reads the screen from a file.
  spawn_server "$W" "$W/xvfb.log" Xvfb "$display" -screen 0 "${SCREEN:-1280x800x24}" -nolisten tcp -noreset \
    "${XVFB_ARGS[@]}"
  ENVV=(DISPLAY="$display")
  for i in $(seq 50); do
    run xdpyinfo >/dev/null 2>&1 && return 0
    sleep 0.1
  done
  record FAIL "start Xvfb" "see $W/xvfb.log"
  return 1
}

start_wayland() {
  KIND=wayland
  COPY=wl-copy
  PASTE=wl-paste
  mkdir -p "$W/labwc-config"
  local i socket=""
  spawn_server "$W" "$W/labwc.log" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
    WLR_RENDERER=pixman LABWC_UPDATE_ACTIVATION_ENV=0 labwc -C "$W/labwc-config"
  for i in $(seq 50); do
    socket="$(find "$W/xdg" -maxdepth 1 -type s -name 'wayland-*' | head -n 1)"
    [ -n "$socket" ] && break
    sleep 0.1
  done
  [ -n "$socket" ] || { record FAIL "start labwc" "see $W/labwc.log"; return 1; }
  ENVV=(WAYLAND_DISPLAY="$(basename "$socket")")
}
