#!/bin/bash -p
# The whole-application tests: the acceptance tests of docs/SPEC.md
# ("Terminal und Copy/Paste", tests 1, 2, 5 and 6 on this machine, and 1, 2,
# 4 as far as it goes, 5 and 6 in a pane on a throwaway SSH host), with the
# real program under a private Xvfb and a private headless labwc, with and
# without tmux (e2e/run.sh, e2e/ssh-accept.sh).
#
# NOT part of ci/check.sh, on purpose: this needs display servers and their
# tools (Xvfb, xdpyinfo, scrot, labwc, grim) beside everything of
# ci/test-programs.txt, a program that is built already, and on the
# development machine about a quarter of an hour of software rendering with
# real pointer moves, next to which nobody can work. It is the step to run
# before a release and after a change to the window, the clipboard or the
# terminal element. It builds nothing: build first, one cargo at a time.
#
#   cargo build --locked --offline -p mimir-ui --bin mimir
#   ci/e2e.sh [x11|wayland|all]
#
# With MIMIR_REQUIRE_ALL=1 a step that is skipped fails the run (test 3 and
# "the agent attaches the picture" of test 4 are skipped today, with their
# reasons: such a run is red until they exist).
#
# A run that passed whole leaves a stamp, target/e2e-ok: the tree it ran on
# (ci/tree-hash.sh), the time, and which display servers. Nothing asks for
# the stamp yet; ci/install-local.sh could.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -uo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"
export PATH="$SYSTEM_PATH:/usr/sbin:/sbin"

WHICH="${1:-all}"
case "$WHICH" in
  x11 | wayland | all) ;;
  *)
    echo "usage: ci/e2e.sh [x11|wayland|all]" >&2
    exit 2
    ;;
esac
if [ ! -x target/debug/mimir ]; then
  echo "ci/e2e.sh: target/debug/mimir is missing; build it first (see the head of this file)" >&2
  exit 2
fi

tree_before="$(ci/tree-hash.sh || true)"
failed=0
MIMIR_REQUIRE_ALL="${MIMIR_REQUIRE_ALL:-}" /bin/bash e2e/run.sh "$WHICH" || failed=1
MIMIR_REQUIRE_ALL="${MIMIR_REQUIRE_ALL:-}" /bin/bash e2e/ssh-accept.sh "$WHICH" || failed=1
if [ "$failed" != 0 ]; then
  echo "e2e: failed; no stamp"
  exit 1
fi
tree_after="$(ci/tree-hash.sh || true)"
if [ -n "$tree_before" ] && [ "$tree_before" = "$tree_after" ]; then
  {
    if [ -f target/e2e-ok ]; then tail -n 19 target/e2e-ok; fi
    printf '%s %s %s\n' "$tree_after" "$(date +%s)" "$WHICH"
  } >target/e2e-ok.new
  mv -f target/e2e-ok.new target/e2e-ok
else
  echo "e2e: the files changed during the run, or git cannot say which they are; it counts for no commit"
fi
echo "e2e: ok"
