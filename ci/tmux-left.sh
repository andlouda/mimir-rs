#!/bin/bash -p
# Lists the sockets of tmux servers that listen in a temporary directory of a
# test, one a line, sorted. ci/check.sh calls it before and after the tests and
# fails when there is a new one: a server a test leaves behind runs until the
# machine is started anew, and over fifty of them were found in December 2026.
# The guard that ends them is crates/mimir-testkit/src/tmux.rs.
#
# A socket counts if a part of its path begins with "tmux", and whatever its
# name if the program behind it is a tmux: a test may name it `a.socket`.
#
# Only looks. It never ends anything: another run, or a person, may have
# started what it finds. Fails where the kernel does not say what listens:
# "nothing is left" would be a guess then.
#
# Usage: ci/tmux-left.sh [the list of the kernel, for the test]
set -euo pipefail
list="${1:-/proc/net/unix}"
if [ ! -r "$list" ]; then
  echo "tmux-left: $list cannot be read, so nobody can say what a test left behind" >&2
  exit 1
fi

# Whether a tmux of this user holds the socket with this inode.
held_by_tmux() {
  local held process
  while read -r held; do
    process="${held#/proc/}"
    process="${process%%/*}"
    case "$(cat "/proc/$process/comm" 2>/dev/null || true)" in tmux*) return 0 ;; esac
  done < <(find /proc/[0-9]*/fd -maxdepth 1 -lname "socket:\[$1\]" 2>/dev/null || true)
  return 1
}

# The directories of `tempfile` (.tmp and six characters), and those of
# crates/mimir-term/tests/tmux_control.rs. State 01 with the flag of a
# listener (00010000): not the ends of connections.
awk -v place="${TMPDIR:-/tmp}" '
  $4 == "00010000" && $6 == "01" && index($8, place "/") == 1 {
    rest = substr($8, length(place) + 2)
    if (rest ~ /^(\.tmp[A-Za-z0-9]+|mimir-probe-[0-9]+-[0-9]+)\//)
      print (rest ~ /\/(.*\/)?tmux/ ? "named" : "other"), $7, $8
  }' "$list" | while read -r kind inode socket; do
  if [ "$kind" = named ] || held_by_tmux "$inode"; then printf '%s\n' "$socket"; fi
done | LC_ALL=C sort -u
