#!/usr/bin/env bash
# Prints the hash git gives the tree of this checkout as it lies on the
# disk: every tracked file with its changes and every new file git does not
# ignore. A commit of exactly this state has the same tree hash, so a check
# that ran before a commit counts for the commit (ci/check.sh writes the
# hash into target/check-ok, ci/install-local.sh compares).
#
# The user's index is not touched: git works on a copy of it.
#
# Usage: ci/tree-hash.sh
set -euo pipefail
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR CDPATH

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
index="$(git rev-parse --git-path index)"
mkdir -p target
draft="$(mktemp -d "$PWD/target/tree-hash.XXXXXXXX")"
trap 'rm -rf -- "${draft:?}"' EXIT
if [ -f "$index" ]; then
  cp -- "$index" "$draft/index"
fi
export GIT_INDEX_FILE="$draft/index"
git add -A
git write-tree
