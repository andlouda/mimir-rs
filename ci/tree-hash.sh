#!/bin/bash -p
# Prints the hash git gives the tree of this checkout as it lies on the
# disk: every tracked file with its changes and every new file git does not
# ignore. A commit of exactly this state has the same tree hash, so a check
# that ran before a commit counts for the commit (ci/check.sh writes the
# hash into target/check-ok, ci/install-local.sh compares).
#
# Every file is read anew. The user's index is neither used nor touched: an
# entry in it can be marked so that git does not look at the file any more
# (`git update-index --skip-worktree`, `--assume-unchanged`), and then a
# changed file looks like the committed one. New objects go to a directory
# that is removed at the end, so that no untracked file stays behind in
# .git.
#
# It fails where files are hidden in another way than by the .gitignore of
# this repository: nobody would hear of them, and the build could use them.
#
# Usage: ci/tree-hash.sh
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"

refuse() {
  printf 'ci/tree-hash.sh: %s\n' "$*" >&2
  exit 1
}

# `core.worktree` in the settings of the repository could lead elsewhere.
if [ "$(git_here rev-parse --show-toplevel)" != "$ROOT" ]; then
  refuse "git looks at another directory than $ROOT"
fi
# Attributes there can name a filter that changes what git reads.
attributes="$(git_here rev-parse --path-format=absolute --git-path info/attributes)"
if [ -e "$attributes" ] && grep -qvE '^[[:space:]]*(#|$)' -- "$attributes"; then
  refuse "$attributes changes how git reads files; remove it first"
fi

objects="$(git_here rev-parse --path-format=absolute --git-path objects)"
mkdir -p -- "$ROOT/target"
draft="$(mktemp -d -- "$ROOT/target/tree-hash.XXXXXXXX")"
trap 'rm -rf -- "${draft:?}"' EXIT
mkdir -- "$draft/objects"
GIT_ALSO=(
  GIT_INDEX_FILE="$draft/index"
  GIT_OBJECT_DIRECTORY="$draft/objects"
  GIT_ALTERNATE_OBJECT_DIRECTORIES="$objects"
)
if git_here rev-parse --quiet --verify 'HEAD^{commit}' >/dev/null; then
  git_here read-tree HEAD
fi
git_here add -A

ignored=()
if [ -f "$ROOT/.gitignore" ]; then ignored=(--exclude-from="$ROOT/.gitignore"); fi
hidden="$(git_here ls-files --others "${ignored[@]}")"
if [ -n "$hidden" ]; then
  printf '%s\n' "$hidden" >&2
  refuse "these files are hidden from git, and not by the .gitignore of this repository"
fi
git_here write-tree
