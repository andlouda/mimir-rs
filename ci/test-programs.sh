#!/bin/bash -p
# The programs the tests need (ci/test-programs.txt), as the shell sees
# them: the same list and the same rule as the tests themselves use
# (crates/mimir-testkit/src/programs.rs). Sourced by ci/check.sh for
# `missing_test_programs`; run by itself it prints
#
#   ci/test-programs.sh found      name<TAB>path, or name<TAB> where missing
#   ci/test-programs.sh missing    name<TAB>package<TAB>class of every missing one
#   ci/test-programs.sh packages   the Debian packages, one a line, sorted
#
# It builds nothing and tests nothing.

TEST_PROGRAMS_LIST="${BASH_SOURCE[0]%/*}/test-programs.txt"

# Cuts the blanks at both ends of $1 into `trimmed`.
trim_field() {
  trimmed="$1"
  trimmed="${trimmed#"${trimmed%%[![:space:]]*}"}"
  trimmed="${trimmed%"${trimmed##*[![:space:]]}"}"
}

# Calls $1 with name, package, places, check and class for every line of
# the list.
each_test_program() { # <function>
  local name class package places check trimmed
  while IFS='|' read -r name class package places check; do
    trim_field "$name"
    name="$trimmed"
    case "$name" in '' | '#'*) continue ;; esac
    trim_field "$class"
    class="$trimmed"
    trim_field "$package"
    package="$trimmed"
    trim_field "$places"
    places="$trimmed"
    trim_field "$check"
    check="$trimmed"
    "$1" "$name" "$package" "$places" "$check" "$class"
  done <"$TEST_PROGRAMS_LIST"
}

# Whether the file $1 is this program: there, to be run, and its check
# (if it has one) ends with 0.
test_program_is() { # <path> <check>
  [ -f "$1" ] && [ -x "$1" ] || return 1
  [ -z "$2" ] || /bin/sh -c "$2" probe "$1" </dev/null >/dev/null 2>&1
}

# Prints where the program is, or nothing.
test_program_path() { # <name> <places> <check>
  local place directory
  if [ "$2" = PATH ]; then
    local IFS=:
    for directory in $PATH; do
      case "$directory" in /*) ;; *) continue ;; esac
      if test_program_is "$directory/$1" "$3"; then
        printf '%s' "$directory/$1"
        return 0
      fi
    done
  else
    for place in $2; do
      if test_program_is "$place" "$3"; then
        printf '%s' "$place"
        return 0
      fi
    done
  fi
  return 0
}

print_if_wanted() {
  [ "$1" != "$WANTED_TEST_PROGRAM" ] || test_program_path "$1" "$3" "$4"
}

# Prints where the program of this name is by the rule of the list, or
# nothing: for a shell test that needs one, so that it asks as the tests
# of cargo and ci/check.sh do and not with a `command -v` of its own.
found_test_program() { # <name>
  WANTED_TEST_PROGRAM="$1"
  each_test_program print_if_wanted
}

print_found() { # <name> <package> <places> <check>
  printf '%s\t%s\n' "$1" "$(test_program_path "$1" "$3" "$4")"
}

print_missing() {
  [ -n "$(test_program_path "$1" "$3" "$4")" ] || printf '%s\t%s\t%s\n' "$1" "$2" "$5"
}

print_package() {
  printf '%s\n' "$2"
}

# What ci/check.sh asks: every missing program with its package and class.
missing_test_programs() {
  each_test_program print_missing
}

print_missing_extra() {
  [ "$5" != extra ] || [ -n "$(test_program_path "$1" "$3" "$4")" ] || printf '%s ' "$1"
}

# The missing programs of the class `extra`, on one line with blanks
# between them; empty when all are there. What a check on this machine has
# not proven (ci/check.sh says it, ci/build-release.sh writes it down).
missing_extra_test_programs() {
  local names
  names="$(each_test_program print_missing_extra)"
  printf '%s' "${names% }"
}

# Run by itself, not sourced.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -euo pipefail
  case "${1:-}" in
    found) each_test_program print_found ;;
    missing) each_test_program print_missing ;;
    packages) each_test_program print_package | LC_ALL=C sort -u ;;
    *)
      echo "usage: ci/test-programs.sh found|missing|packages" >&2
      exit 2
      ;;
  esac
fi
