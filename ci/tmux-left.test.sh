#!/bin/bash -p
# The tests of ci/tmux-left.sh. Each says what breaks when it fails.
set -euo pipefail
export LC_ALL=C
unset TMPDIR
here="$(cd -- "${BASH_SOURCE[0]%/*}" && pwd)"
place="$(mktemp -d /tmp/.tmpXXXXXX)"
server=''
cleanup() {
  if [ -n "$server" ]; then tmux -S "$place/a.socket" kill-server 2>/dev/null || true; fi
  rm -rf -- "$place"
}
trap cleanup EXIT
fail() { echo "tmux-left.test: $1" >&2; exit 1; }

# By the list of the kernel alone. Fails if a kind of directory is forgotten,
# if a connection counts as a listener, or if a place of the user's does.
cat >"$place/list" <<'LIST'
Num       RefCount Protocol Flags    Type St Inode Path
0: 00000002 00000000 00010000 0001 01 4294967201 /tmp/.tmpAbC123/tmux-1000/left
0: 00000002 00000000 00010000 0001 01 4294967202 /tmp/mimir-probe-12-3/tmux.sock
0: 00000002 00000000 00010000 0001 01 4294967203 /tmp/.tmpAbC123/other.socket
0: 00000003 00000000 00000000 0001 03 4294967204 /tmp/.tmpAbC123/tmux-1000/connection
0: 00000002 00000000 00010000 0001 01 4294967205 /tmp/tmux-1000/default
0: 00000002 00000000 00010000 0001 01 4294967206 /run/user/1000/tmux-1000/mimir
LIST
want='/tmp/.tmpAbC123/tmux-1000/left
/tmp/mimir-probe-12-3/tmux.sock'
[ "$("$here/tmux-left.sh" "$place/list")" = "$want" ] || fail "the list of the kernel was read wrongly"

# Fails if a list that cannot be read passes for "nothing is left".
if "$here/tmux-left.sh" "$place/not-there" >/dev/null 2>&1; then fail "no list passed for an empty one"; fi

# A real server on a socket without "tmux" in its path, as the test of the
# guard itself makes them. Fails if only the name of the socket counts.
if command -v tmux >/dev/null 2>&1; then
  server=yes
  env -u TMUX tmux -f /dev/null -S "$place/a.socket" new-session -d -s left 'sleep 60'
  "$here/tmux-left.sh" | grep -qxF -- "$place/a.socket" || fail "a server on a.socket was not seen"
fi
echo "tmux-left.test: ok"
