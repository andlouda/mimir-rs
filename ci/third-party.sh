#!/bin/bash -p
# What Mimir is built from: every package that is in a build for Linux, with
# its version and the licence its own manifest names (finding S1 of the
# supply-chain audit; RC-2, RC-3 and RC-7 of the review of this script).
# Offline: it reads Cargo.lock and the sources cargo has fetched already
# (registry/src below the cargo home), and starts neither cargo nor
# anything of the network.
#
# Usage:
#   ci/third-party.sh           writes THIRD-PARTY.md anew
#   ci/third-party.sh --check   compares instead of writing, and fails
#                               - when THIRD-PARTY.md is not what this
#                                 script writes (a new package, a new
#                                 version, another licence),
#                               - when a package of the build is not
#                                 fetched, so that nobody read its licence,
#                               - when a licence that is taken is not in
#                                 ci/licences-allowed.txt
#   ci/third-party.sh --texts   prints the licence and notice files of every
#                               package of the list, each text once: the
#                               file that goes with every copy of the
#                               program
#
# Which packages: Cargo.lock names every package for every system. This
# script walks from the crates of the workspace along the dependencies of
# Cargo.lock and leaves out an edge that the manifest of the package names
# only for systems Mimir is not built for (`[target.'cfg(windows)'...]`).
# The systems are aarch64 and x86-64 Linux with glibc, both at once, so the
# list is the same on both. An optional dependency counts as one: whether a
# feature switches it on is not worked out, so the list can hold a package
# that is in no program, never the other way round.
#
# The same on every machine: the list depends on Cargo.lock and on the
# manifests of the packages it names, on nothing else. A package of the list
# whose source is not fetched is a failure, not a line: its licence was read
# by nobody. `cargo fetch --locked`, where the network is allowed, fetches
# everything Cargo.lock names; after it this script gives the same list
# everywhere.
#
# Where a manifest gives a choice ("A OR B"), the list names the one that
# is taken: the first of ci/licences-allowed.txt that is offered. What the
# audit named for the owner to decide is marked in the last column.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
export LC_ALL=C
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"
cd -- "$ROOT"

readonly LIST=THIRD-PARTY.md
readonly ALLOWED=ci/licences-allowed.txt
readonly CRATES_IO='registry+https://github.com/rust-lang/crates.io-index'

mode=write
case "${1:-}" in
  '') ;;
  --check) mode=check ;;
  --texts) mode=texts ;;
  *)
    echo "ci/third-party.sh: unknown: $1 (nothing, --check or --texts)" >&2
    exit 2
    ;;
esac
if [ $# -gt 1 ]; then
  echo "ci/third-party.sh: one word at most" >&2
  exit 2
fi

fail() {
  printf 'ci/third-party.sh: %s\n' "$*" >&2
  exit 1
}

[ -f Cargo.lock ] || fail "Cargo.lock is missing"
[ -f "$ALLOWED" ] || fail "$ALLOWED is missing"

mkdir -p target
work="$(mktemp -d -- "$ROOT/target/third-party.XXXXXXXX")"
trap 'rm -rf -- "${work:?}"' EXIT

# --- The packages and the edges of Cargo.lock -------------------------------

# `P name version kind` for a package (`registry`, or `own` for a crate of
# this workspace) and `E name version dependency [version]` for each of its
# dependencies. Anything but crates.io (a git source, another registry) is
# refused: the list could not say what it is.
awk -v crates_io="$CRATES_IO" '
  function flush(   i) {
    if (name == "") return
    if (source == "") kind = "own"
    else if (source == crates_io) kind = "registry"
    else { printf "%s %s comes from %s\n", name, version, source > "/dev/stderr"; bad = 1 }
    print "P", name, version, kind
    for (i = 1; i <= edges; i++) print "E", name, version, edge[i]
    name = ""; version = ""; source = ""; edges = 0; inside = 0
  }
  /^\[\[package\]\]$/ { flush(); next }
  /^name = "/ { name = $3; gsub(/"/, "", name) }
  /^version = "/ { version = $3; gsub(/"/, "", version) }
  /^source = "/ { source = $3; gsub(/"/, "", source) }
  /^dependencies = \[$/ { inside = 1; next }
  inside && /^\]$/ { inside = 0; next }
  # ` "name",`, ` "name version",` or ` "name version (source)",`
  inside { line = $0; gsub(/^[[:space:]]*"|",?[[:space:]]*$/, "", line); split(line, part, " ")
           edge[++edges] = part[1] (part[2] != "" ? " " part[2] : "") }
  END { flush(); exit bad }
' Cargo.lock >"$work/lock" \
  || fail "Cargo.lock names a source that is not crates.io; that is a decision, not a line of this list"
grep -q '^P ' "$work/lock" || fail "Cargo.lock names no package"

# --- What the manifests say -------------------------------------------------

# Where each package of the registry lies among the fetched sources:
# `name version directory`, the directory empty where it is not fetched.
while read -r mark name version kind; do
  if [ "$mark" != P ] || [ "$kind" != registry ]; then continue; fi
  place=''
  for directory in "$CARGO_PLACE"/registry/src/index.crates.io-*/"$name-$version"; do
    if [ -f "$directory/Cargo.toml" ]; then
      place="$directory"
      break
    fi
  done
  printf '%s %s\t%s\n' "$name" "$version" "$place"
done <"$work/lock" >"$work/places"

# The manifests of the workspace's own crates leave no edge out: what they
# name for tests counts too. So only the fetched ones are read.
manifests=()
while IFS=$'\t' read -r _ place; do
  if [ -n "$place" ]; then manifests+=("$place/Cargo.toml"); fi
done <"$work/places"

# Reads every fetched manifest once:
#   `L directory<TAB>licence`      the licence of its table `[package]`, or
#                                  `file: NAME` for `license-file`
#   `X directory<TAB>dependency`   a dependency it names for other systems
#                                  only: this edge of Cargo.lock is left out
# A dependency is left out only if every place the manifest names it is a
# table `[target.…]` that holds for neither Linux target. What cannot be
# told (a setting of the compiler nobody passes is false; a question about
# a feature of the processor is "perhaps") keeps the edge.
: >"$work/manifests"
if [ "${#manifests[@]}" -gt 0 ]; then
  awk '
    # --- cfg(...) for one processor: 1 yes, 0 no, 2 perhaps ---------------
    function blanks() { while (substr(src, pos, 1) ~ /[ \t]/) pos++ }
    function word(   start) {
      start = pos
      while (substr(src, pos, 1) ~ /[A-Za-z0-9_]/) pos++
      return substr(src, start, pos - start)
    }
    function text(   start, value) {
      pos++; start = pos
      while (pos <= length(src) && substr(src, pos, 1) != "\"") pos++
      value = substr(src, start, pos - start); pos++
      return value
    }
    function holds(key, value) {
      if (key == "target_os") return value == "linux"
      if (key == "target_family") return value == "unix"
      if (key == "target_arch") return value == arch
      if (key == "target_env") return value == "gnu"
      if (key == "target_vendor") return value == "unknown"
      if (key == "target_pointer_width") return value == "64"
      if (key == "target_endian") return value == "little"
      if (key == "target_has_atomic") return 1
      # What else the compiler says of a target (a feature of the
      # processor, the way a panic goes): not worked out here.
      if (key ~ /^target_/ || key == "panic") return 2
      # A setting somebody would have to pass to the compiler
      # (`--cfg curve25519_dalek_backend="fiat"`): see below.
      return 0
    }
    function predicate(   key, kind, result, one, seen) {
      blanks(); key = word(); blanks()
      if (key == "") { broken = 1; return 2 }
      if (substr(src, pos, 1) == "=") {
        pos++; blanks()
        if (substr(src, pos, 1) != "\"") { broken = 1; return 2 }
        return holds(key, text())
      }
      if (substr(src, pos, 1) != "(") {
        if (key == "unix") return 1
        if (key == "windows") return 0
        # In tests yes, in the programs no.
        if (key == "debug_assertions" || key == "test") return 2
        # A setting somebody would have to pass to the compiler
        # (`--cfg loom`); neither ci/check.sh nor ci/build-release.sh does.
        return 0
      }
      pos++; kind = key
      if (kind != "all" && kind != "any" && kind != "not") { broken = 1; return 2 }
      result = (kind == "any") ? 0 : 1; seen = 0
      while (1) {
        blanks()
        if (substr(src, pos, 1) == ")") { pos++; break }
        if (pos > length(src)) { broken = 1; return 2 }
        one = predicate(); seen++
        if (kind == "all") { if (one == 0) result = 0; else if (one == 2 && result != 0) result = 2 }
        else if (kind == "any") { if (one == 1) result = 1; else if (one == 2 && result != 1) result = 2 }
        else result = (one == 2) ? 2 : 1 - one
        blanks()
        if (substr(src, pos, 1) == ",") pos++
      }
      if (kind == "not" && seen != 1) { broken = 1; return 2 }
      return result
    }
    function for_processor(expression, processor,   result) {
      src = expression; pos = 1; arch = processor; broken = 0
      result = predicate(); blanks()
      if (broken || pos <= length(src)) return 2
      return result
    }
    # Whether a table `[target.KEY…]` holds for a Linux target: 0 only if
    # it holds for neither.
    function target_holds(key,   inner) {
      if (key in known) return known[key]
      if (key ~ /^cfg\(.*\)$/) {
        inner = substr(key, 5, length(key) - 5)
        known[key] = (for_processor(inner, "aarch64") != 0 || for_processor(inner, "x86_64") != 0)
      } else {
        known[key] = (key == "aarch64-unknown-linux-gnu" || key == "x86_64-unknown-linux-gnu")
      }
      return known[key]
    }
    function unquote(value) {
      if (value ~ /^".*"$/) { value = substr(value, 2, length(value) - 2); gsub(/\\"/, "\"", value) }
      else if (value ~ /^\047.*\047$/) value = substr(value, 2, length(value) - 2)
      return value
    }
    # A dependency was named: in a place that holds (1) or not (0).
    function named(dependency, counts) {
      if (counts) kept[directory, dependency] = 1
      else if (!((directory, dependency) in dropped)) { dropped[directory, dependency] = 1; order[++orders] = directory SUBSEP dependency }
    }
    function end_of_table() {
      if (table_dependency != "") named(real != "" ? real : table_dependency, table_counts)
      table_dependency = ""; real = ""
    }
    function end_of_file() {
      end_of_table()
      if (directory == "") return
      if (licence != "") print "L", directory "\t" licence
      else if (file != "") print "L", directory "\tfile: " file
      else print "L", directory "\t"
    }
    FNR == 1 {
      end_of_file()
      directory = FILENAME; sub(/\/Cargo\.toml$/, "", directory)
      licence = ""; file = ""; section = ""; list = 0
    }
    /^\[/ {
      end_of_table()
      header = $0; sub(/[[:space:]]*(#.*)?$/, "", header)
      section = ""; list = 0
      if (header == "[package]") { section = "package"; next }
      counts = 1; rest = header
      if (rest ~ /^\[target\./) {
        rest = substr(rest, 9)
        first = substr(rest, 1, 1)
        if (first == "\047") { stop = index(substr(rest, 2), "\047"); key = substr(rest, 1, stop + 1) }
        else if (first == "\"") {
          stop = 2
          while (stop <= length(rest) && !(substr(rest, stop, 1) == "\"" && substr(rest, stop - 1, 1) != "\\")) stop++
          key = substr(rest, 1, stop)
        } else { stop = index(rest, "."); key = substr(rest, 1, stop - 1) }
        rest = "[" substr(rest, length(key) + 2)
        counts = target_holds(unquote(key))
      }
      # What a package names for its own tests is not in Cargo.lock.
      if (rest ~ /^\[(dependencies|build-dependencies)\]$/) { section = "list"; list = 1; list_counts = counts }
      else if (rest ~ /^\[(dependencies|build-dependencies)\./) {
        section = "one"
        table_dependency = rest; sub(/^\[[a-z-]*\./, "", table_dependency); sub(/\]$/, "", table_dependency)
        table_dependency = unquote(table_dependency); table_counts = counts
      }
      next
    }
    section == "package" && /^license = "/ {
      value = $0; sub(/^license = "/, "", value); sub(/"[[:space:]]*$/, "", value); licence = value
    }
    section == "package" && /^license-file = "/ {
      value = $0; sub(/^license-file = "/, "", value); sub(/"[[:space:]]*$/, "", value); file = value
    }
    section == "one" && /^package = "/ {
      real = $0; sub(/^package = "/, "", real); sub(/".*$/, "", real)
    }
    # `name = "1"` or `name = { version = "1", package = "real" }`
    section == "list" && /^["\047]?[A-Za-z0-9_-]+["\047]?[[:space:]]*=/ {
      dependency = $0; sub(/[[:space:]]*=.*$/, "", dependency); dependency = unquote(dependency)
      if (match($0, /package[[:space:]]*=[[:space:]]*"[^"]*"/)) {
        dependency = substr($0, RSTART, RLENGTH); sub(/^[^"]*"/, "", dependency); sub(/"$/, "", dependency)
      }
      named(dependency, list_counts)
    }
    END {
      end_of_file()
      for (n = 1; n <= orders; n++) {
        if (order[n] in kept) continue
        split(order[n], both, SUBSEP)
        print "X", both[1] "\t" both[2]
      }
    }
  ' "${manifests[@]}" >"$work/manifests"
fi

# --- The walk, and one line per package of the build ------------------------

# The licences that may be taken, in the order of preference.
found_in -vE '^[[:space:]]*(#|$)' -- "$ALLOWED" >"$work/allowed" || true
[ -s "$work/allowed" ] || fail "$ALLOWED names no licence"

# Walks from the crates of the workspace. Prints, divided by tabs: name,
# version, licence, the licence that is taken, note, directory. A package
# that is reached and not fetched has the licence `-` and no directory.
#
# Which of a manifest's words is taken: a plain choice ("A OR B", in the old
# spelling "A/B") gives the first allowed licence that is offered;
# everything else (one licence, "A AND B", brackets) is taken as a whole,
# because all of it holds. Where nothing that is offered is allowed, it is
# said as it stands, and the check refuses it.
awk -F '\t' '
  function trimmed(value) { sub(/^[ ]+/, "", value); sub(/[ ]+$/, "", value); return value }
  function taken_of(stated,   offered, count, i, j) {
    if (stated ~ /\(/ || stated ~ / AND /) return stated
    gsub(/ OR /, "|", stated); gsub(/\//, "|", stated)
    count = split(stated, offered, "|")
    for (i = 1; i <= allowed; i++)
      for (j = 1; j <= count; j++)
        if (trimmed(offered[j]) == allow[i]) return allow[i]
    gsub(/\|/, " OR ", stated)
    return stated
  }
  # What the audit named for the owner to decide.
  function note_of(name, stated, taken) {
    if (name == "self_cell" || name == "r-efi") return "owner to confirm: " taken " of the choice"
    if (name == "option-ext") return "owner to confirm: MPL-2.0 (file-level copyleft) in the program"
    if (name == "hidapi") return "owner to confirm: carries the C code of HIDAPI, with a licence file of its own (etc/hidapi)"
    if (stated ~ /GPL|MPL|EUPL|CDDL|OSL/) return "owner to confirm: " taken
    return ""
  }
  FILENAME == ARGV[1] { allow[++allowed] = $0; next }
  FILENAME == ARGV[2] {
    place[$1] = $2
    if ($2 != "") of_place[$2] = $1
    next
  }
  FILENAME == ARGV[3] {
    mark = substr($1, 1, 1); directory = substr($1, 3)
    if (mark == "L") licence[of_place[directory]] = $2
    else if (mark == "X") left_out[of_place[directory], $2] = 1
    next
  }
  {
    split($0, part, " ")
    if (part[1] == "P") {
      key = part[2] " " part[3]
      kind[key] = part[4]
      # In two steps: an awk may make the entry before it reads the right
      # side, and then "is it there" is always yes.
      if (part[2] in versions) versions[part[2]] = versions[part[2]] "\t" part[3]
      else versions[part[2]] = part[3]
      if (part[4] == "own") queue[++last] = key
    } else {
      key = part[2] " " part[3]
      if (key in edges) edges[key] = edges[key] "\t" part[4] " " part[5]
      else edges[key] = part[4] " " part[5]
    }
  }
  END {
    for (i = 1; i <= last; i++) reached[queue[i]] = 1
    for (i = 1; i <= last; i++) {
      from = queue[i]
      count = split(edges[from], to, "\t")
      for (j = 1; j <= count; j++) {
        split(to[j], dependency, " ")
        if ((from, dependency[1]) in left_out) continue
        # Cargo.lock names the version only where there are several.
        key = dependency[1] " " (dependency[2] != "" ? dependency[2] : versions[dependency[1]])
        if (!(key in kind)) { printf "Cargo.lock: %s depends on %s, which it does not hold\n", from, to[j] > "/dev/stderr"; bad = 1; continue }
        if (!(key in reached)) { reached[key] = 1; queue[++last] = key }
      }
    }
    for (key in reached) {
      if (kind[key] != "registry") continue
      split(key, part, " ")
      if (place[key] == "") { printf "%s\t%s\t-\t-\t\t\n", part[1], part[2]; continue }
      stated = licence[key]; if (stated == "") stated = "none stated"
      taken = taken_of(stated)
      printf "%s\t%s\t%s\t%s\t%s\t%s\n", part[1], part[2], stated, taken, note_of(part[1], stated, taken), place[key]
    }
    exit bad
  }
' "$work/allowed" "$work/places" "$work/manifests" "$work/lock" >"$work/unsorted" \
  || fail "Cargo.lock does not hold together"
sort -t $'\t' -k 1,1 -k 2,2 "$work/unsorted" >"$work/rows"

# A package of the build that nobody could read. No line of the list, and
# no exemption from the licences: a failure, in every mode.
missing="$(awk -F '\t' '$3 == "-" { printf "  %s %s\n", $1, $2 }' "$work/rows")"
if [ -n "$missing" ]; then
  echo "third-party: these packages are in a build for Linux, and their source is not fetched here," >&2
  echo "third-party: so nobody has read their licence:" >&2
  printf '%s\n' "$missing" >&2
  echo "third-party: fetch them where the network is allowed, then start this again: cargo fetch --locked" >&2
  exit 1
fi

# --- The licence files, for a program that is handed on ---------------------

if [ "$mode" = texts ]; then
  # Each text once, with the packages it came with.
  : >"$work/texts"
  # Every list is written down before it is read: a program that fails inside
  # `< <(...)` leaves a shorter list and tells nobody (finding L1 of the review
  # of the fixes of 25 December 2026). Here it ends the script (`set -e`).
  awk -F '\t' '{ printf "%s\t%s\t%s\n", $1, $2, $6 }' "$work/rows" >"$work/packages"
  while IFS=$'\t' read -r name version place; do
    find "$place" -maxdepth 1 -type f \
      \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' \
      -o -iname 'unlicense*' -o -iname 'copyright*' -o -iname 'authors*' \) >"$work/found"
    sort -o "$work/found" "$work/found"
    while IFS= read -r file; do
      line="$(sha256sum <"$file")"
      printf '%s\t%s\t%s %s\n' "${line%% *}" "$file" "$name" "$version" >>"$work/texts"
    done <"$work/found"
    # The C code inside the hardware key's HID library has its own.
    if [ "$name" = hidapi ] && [ -d "$place/etc/hidapi" ]; then
      find "$place/etc/hidapi" -maxdepth 1 -type f -iname 'licen[sc]e*' >"$work/found"
      sort -o "$work/found" "$work/found"
      while IFS= read -r file; do
        line="$(sha256sum <"$file")"
        printf '%s\t%s\t%s %s (C code of HIDAPI)\n' "${line%% *}" "$file" "$name" "$version" \
          >>"$work/texts"
      done <"$work/found"
    fi
  done <"$work/packages"
  echo "Licence and notice files of the packages Mimir is built from."
  echo "Each text stands once, below the packages that carry it. The list of"
  echo "all packages with the licence that is taken is THIRD-PARTY.md."
  # By the checksum of the text: the same order on every machine.
  sort -t $'\t' -k 1,1 -k 3,3 "$work/texts" | awk -F '\t' '
    function show(   line, got) {
      if (file == "") return
      print ""
      print "================================================================"
      printf "%s", owners
      print "================================================================"
      while ((got = (getline line < file)) > 0) { sub(/\r$/, "", line); print line }
      # Below 0 it could not be read: a text that is missing is a failure,
      # never a shorter file.
      if (got < 0) {
        printf "third-party: %s could not be read\n", file > "/dev/stderr"
        unread = 1
        exit 1
      }
      close(file)
    }
    $1 != sum { show(); sum = $1; file = $2; owners = "" }
    { owners = owners $3 "\n" }
    END { if (unread) exit 1; show() }
  '
  exit 0
fi

# --- The list ---------------------------------------------------------------

{
  cat <<'HEAD'
# What Mimir is built from

Written by `ci/third-party.sh` from `Cargo.lock` and from the manifest of
every package; not edited by hand. `ci/check.sh` and `ci/build-release.sh`
fail when it no longer fits, and when a licence is taken that
`ci/licences-allowed.txt` does not name. The program shows this list from
its settings page and prints it with `mimir --third-party`.

- These are the packages of a build for Linux (aarch64 and x86-64), and of
  its tests. What `Cargo.lock` names for other systems only is not here: it
  is in no program. An optional part of a package counts as taken, so a
  line can stand here for something that is in no program, never the other
  way round.
- **Licence** is what the package's own manifest says.
- **Taken** is the licence Mimir uses the package under where the manifest
  gives a choice: the first one of `ci/licences-allowed.txt` that is offered.
- The licence texts themselves are written by `ci/third-party.sh --texts`;
  `ci/build-release.sh` puts them beside the programs.

| Crate | Version | Licence | Taken | Note |
| --- | --- | --- | --- | --- |
HEAD
  # Not padded to columns: the list is carried inside the program.
  awk -F '\t' '{ printf "| %s | %s | %s | %s | %s |\n", $1, $2, $3, $4, $5 }' "$work/rows"
  printf '\n## Counted by the licence that is taken\n\n'
  cut -f 4 "$work/rows" | sort | uniq -c | sort -k 1,1nr -k 2 \
    | awk '{ count = $1; $1 = ""; sub(/^ /, ""); printf "- %s: %d\n", $0, count }'
} >"$work/list"

# A licence that is taken and not allowed.
cut -f 4 "$work/rows" | sort -u >"$work/taken"
found_in -vxF -f "$work/allowed" -- "$work/taken" >"$work/not-allowed" || true
not_allowed="$(<"$work/not-allowed")"
say_not_allowed() {
  awk -F '\t' 'NR == FNR { bad[$0] = 1; next } ($4 in bad) { printf "  %s %s: %s\n", $1, $2, $4 }' \
    <(printf '%s\n' "$not_allowed") "$work/rows" >&2
}

if [ "$mode" = write ]; then
  mv -f -- "$work/list" "$LIST"
  echo "third-party: $(wc -l <"$work/rows") packages in $LIST"
  if [ -n "$not_allowed" ]; then
    echo "third-party: not in $ALLOWED, so ci/check.sh will fail:" >&2
    say_not_allowed
  fi
  exit 0
fi

# --- The check --------------------------------------------------------------

failed=0
if [ ! -f "$LIST" ]; then
  fail "$LIST is missing; write it with ci/third-party.sh"
fi
if ! cmp -s -- "$work/list" "$LIST"; then
  echo "third-party: $LIST does not fit Cargo.lock and the manifests any more:" >&2
  diff -- "$LIST" "$work/list" | grep -E '^[<>]' | head -n 20 >&2 || true
  echo "third-party: look at what changed (a new package, a new licence), then write it anew: ci/third-party.sh" >&2
  failed=1
fi
if [ -n "$not_allowed" ]; then
  echo "third-party: a licence is taken that $ALLOWED does not name:" >&2
  say_not_allowed
  echo "third-party: allowing a licence is a decision of the owner, not a line to add in passing" >&2
  failed=1
fi
if [ "$failed" = 0 ]; then
  echo "third-party: $(wc -l <"$work/rows") packages, every licence taken is allowed"
fi
exit "$failed"
