#!/bin/bash -p
# Lists the sockets of tmux servers that listen in a temporary directory of a
# test, one a line, sorted. ci/check.sh calls it before and after the tests and
# fails when there is a new one: a server a test leaves behind runs until the
# machine is started anew, and over fifty of them were found in December 2026.
# The guard that ends them is crates/mimir-testkit/src/tmux.rs.
#
# Only looks. It never ends anything: another run, or a person, may have
# started what it finds.
#
# Usage: ci/tmux-left.sh [the list of the kernel, for the test]
set -euo pipefail
list="${1:-/proc/net/unix}"
[ -r "$list" ] || exit 0
# The directories of `tempfile` (.tmp and six characters), and those of
# crates/mimir-term/tests/tmux_control.rs. State 01 with the flag of a
# listener (00010000): not the ends of connections.
awk -v place="${TMPDIR:-/tmp}" '
  $4 == "00010000" && $6 == "01" && index($8, place "/") == 1 {
    rest = substr($8, length(place) + 2)
    if (rest ~ /^(\.tmp[A-Za-z0-9]+|mimir-probe-[0-9]+-[0-9]+)\/(.*\/)?tmux/) print $8
  }' "$list" | LC_ALL=C sort -u
