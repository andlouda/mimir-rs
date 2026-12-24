#!/bin/bash -p
# What Mimir is built from: every package of Cargo.lock with its version and
# the licence its own manifest names (finding S1 of the supply-chain audit).
# Offline: it reads Cargo.lock and the sources cargo has fetched already
# (registry/src below the cargo home), and starts neither cargo nor
# anything of the network.
#
# Usage:
#   ci/third-party.sh           writes THIRD-PARTY.md anew
#   ci/third-party.sh --check   compares instead of writing, and fails
#                               - when a package or version of Cargo.lock is
#                                 not in THIRD-PARTY.md, or one too many is,
#                               - when a manifest that lies here names
#                                 another licence than the list,
#                               - when a licence that is taken is not in
#                                 ci/licences-allowed.txt
#   ci/third-party.sh --texts   prints the licence and notice files of every
#                               package that lies here, each text once, for
#                               whoever hands a built program on
#
# Cargo.lock is the superset over all platforms and features; a package for
# another system is never fetched on this one. Such a line keeps what the
# list said for the same version before, or says "not fetched". The check
# compares what it can read here, so a list written on one machine holds on
# another.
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

# --- The packages of Cargo.lock ---------------------------------------------

# One line each: name, version, and where it is from (`registry`, `own` for
# the crates of this workspace). Anything else (a git source, another
# registry) is refused: the list could not say what it is.
awk -v crates_io="$CRATES_IO" '
  function flush() {
    if (name == "") return
    if (source == "") kind = "own"
    else if (source == crates_io) kind = "registry"
    else { printf "%s %s comes from %s\n", name, version, source > "/dev/stderr"; bad = 1 }
    print name, version, kind
    name = ""; version = ""; source = ""
  }
  /^\[\[package\]\]$/ { flush(); next }
  /^name = "/ { name = $3; gsub(/"/, "", name) }
  /^version = "/ { version = $3; gsub(/"/, "", version) }
  /^source = "/ { source = $3; gsub(/"/, "", source) }
  END { flush(); exit bad }
' Cargo.lock >"$work/packages" \
  || fail "Cargo.lock names a source that is not crates.io; that is a decision, not a line of this list"
[ -s "$work/packages" ] || fail "Cargo.lock names no package"

# --- What the manifests say -------------------------------------------------

# The directory of a package among the fetched sources, or nothing.
place_of() { # <name> <version>
  local directory
  for directory in "$CARGO_PLACE"/registry/src/index.crates.io-*/"$1-$2"; do
    if [ -f "$directory/Cargo.toml" ]; then
      printf '%s' "$directory"
      return 0
    fi
  done
  return 0
}

# The licence of a manifest: the field `license` of its table `[package]`,
# else `file: NAME` for `license-file`, else nothing.
licence_of() { # <Cargo.toml>
  awk '
    /^\[/ { inside = ($0 == "[package]") }
    inside && /^license = "/ {
      value = $0; sub(/^license = "/, "", value); sub(/"[[:space:]]*$/, "", value)
      licence = value
    }
    inside && /^license-file = "/ {
      value = $0; sub(/^license-file = "/, "", value); sub(/"[[:space:]]*$/, "", value)
      file = value
    }
    END {
      if (licence != "") print licence
      else if (file != "") print "file: " file
    }
  ' "$1"
}

# What the list said before, for a package that does not lie here:
# `name version` and then the licence, the choice and the note, divided by
# tabs.
: >"$work/before"
if [ -f "$LIST" ]; then
  awk -F '|' '
    /^\| / && NF >= 7 && $2 !~ /^ *(Crate|-+) *$/ {
      for (i = 2; i <= 6; i++) { gsub(/^ +| +$/, "", $i) }
      printf "%s %s\t%s\t%s\t%s\n", $2, $3, $4, $5, $6
    }
  ' "$LIST" >"$work/before"
fi

# The licences that may be taken, in the order of preference.
grep -vE '^[[:space:]]*(#|$)' -- "$ALLOWED" >"$work/allowed" || true
[ -s "$work/allowed" ] || fail "$ALLOWED names no licence"

# Which of a manifest's words is taken. A plain choice ("A OR B", in the
# old spelling "A/B") gives the first allowed licence that is offered;
# everything else (one licence, "A AND B", brackets) is taken as a whole,
# because all of it holds.
taken_of() { # <licence>
  local stated="$1" offered=() candidate wanted
  case "$stated" in
    *'('* | *' AND '*)
      printf '%s' "$stated"
      return 0
      ;;
  esac
  stated="${stated// OR /|}"
  stated="${stated//\//|}"
  IFS='|' read -r -a offered <<<"$stated"
  while IFS= read -r wanted; do
    for candidate in "${offered[@]}"; do
      # Blanks around a part do not count.
      candidate="${candidate#"${candidate%%[![:space:]]*}"}"
      candidate="${candidate%"${candidate##*[![:space:]]}"}"
      if [ "$candidate" = "$wanted" ]; then
        printf '%s' "$wanted"
        return 0
      fi
    done
  done <"$work/allowed"
  # Nothing that is offered is allowed: said as it stands, and the check
  # refuses it.
  printf '%s' "$1"
}

# What the audit named for the owner to decide, by package.
note_of() { # <name> <stated> <taken>
  case "$1" in
    self_cell | r-efi)
      printf 'owner to confirm: %s of the choice' "$3"
      return 0
      ;;
    option-ext)
      printf 'owner to confirm: MPL-2.0 (file-level copyleft) in the program'
      return 0
      ;;
    hidapi)
      printf 'owner to confirm: carries the C code of HIDAPI, with a licence file of its own (etc/hidapi)'
      return 0
      ;;
  esac
  case "$2" in
    *GPL* | *MPL* | *EUPL* | *CDDL* | *OSL*) printf 'owner to confirm: %s' "$3" ;;
  esac
}

# One line per package: name, version, licence, choice, note, and whether
# it was read here (`here`) or kept (`kept`, `missing`). Divided by tabs.
: >"$work/rows"
while read -r name version kind; do
  if [ "$kind" = own ]; then continue; fi
  place="$(place_of "$name" "$version")"
  if [ -n "$place" ]; then
    stated="$(licence_of "$place/Cargo.toml")"
    if [ -z "$stated" ]; then stated='none stated'; fi
    taken="$(taken_of "$stated")"
    printf '%s\t%s\t%s\t%s\t%s\there\n' "$name" "$version" "$stated" "$taken" \
      "$(note_of "$name" "$stated" "$taken")" >>"$work/rows"
    continue
  fi
  kept="$(awk -F '\t' -v key="$name $version" '$1 == key { print; exit }' "$work/before")"
  if [ -n "$kept" ] && [ "$(cut -f 2 <<<"$kept")" != 'not fetched' ]; then
    printf '%s\t%s\t%s\tkept\n' "$name" "$version" "$(cut -f 2-4 <<<"$kept")" >>"$work/rows"
  else
    printf '%s\t%s\tnot fetched\tnot fetched\t\tmissing\n' \
      "$name" "$version" >>"$work/rows"
  fi
done <"$work/packages"

# --- The licence files, for a program that is handed on ---------------------

if [ "$mode" = texts ]; then
  # Each text once, with the packages it came with.
  : >"$work/texts"
  # Through awk: a line with an empty note has two tabs in a row, which
  # `read` would take for one.
  while read -r name version; do
    place="$(place_of "$name" "$version")"
    while IFS= read -r file; do
      line="$(sha256sum <"$file")"
      printf '%s\t%s\t%s %s\n' "${line%% *}" "$file" "$name" "$version" >>"$work/texts"
    done < <(find "$place" -maxdepth 1 -type f \
      \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' \
      -o -iname 'unlicense*' -o -iname 'copyright*' -o -iname 'authors*' \) | sort)
    # The C code inside the hardware key's HID library has its own.
    if [ "$name" = hidapi ] && [ -d "$place/etc/hidapi" ]; then
      while IFS= read -r file; do
        line="$(sha256sum <"$file")"
        printf '%s\t%s\t%s %s (C code of HIDAPI)\n' "${line%% *}" "$file" "$name" "$version" \
          >>"$work/texts"
      done < <(find "$place/etc/hidapi" -maxdepth 1 -type f -iname 'licen[sc]e*' | sort)
    fi
  done < <(awk -F '\t' '$6 == "here" { print $1, $2 }' "$work/rows")
  echo "Licence and notice files of the packages Mimir is built from."
  echo "Each text stands once, below the packages that carry it. The list of"
  echo "all packages with the licence that is taken is THIRD-PARTY.md."
  sort -t $'\t' -k 1,1 -k 3,3 "$work/texts" | awk -F '\t' '
    function show() {
      if (file == "") return
      print ""
      print "================================================================"
      printf "%s", owners
      print "================================================================"
      while ((getline line < file) > 0) { sub(/\r$/, "", line); print line }
      close(file)
    }
    $1 != sum { show(); sum = $1; file = $2; owners = "" }
    { owners = owners $3 "\n" }
    END { show() }
  '
  exit 0
fi

# --- The list ---------------------------------------------------------------

{
  cat <<'HEAD'
# What Mimir is built from

Written by `ci/third-party.sh` from `Cargo.lock` and from the manifest of
every package; not edited by hand. `ci/check.sh` fails when it no longer
fits, and when a licence is taken that `ci/licences-allowed.txt` does not
name. The program shows this list on its settings page and prints it with
`mimir --third-party`.

- **Licence** is what the package's own manifest says.
- **Taken** is the licence Mimir uses the package under where the manifest
  gives a choice: the first one of `ci/licences-allowed.txt` that is offered.
- `Cargo.lock` covers every platform and feature. A package for another
  system is never fetched on a Linux machine and is in no program built
  there; where no machine has read its manifest yet the line says
  "not fetched".
- The licence texts themselves: `ci/third-party.sh --texts`.

HEAD
  # Not padded to columns: the list is carried inside the program.
  printf '| Crate | Version | Licence | Taken | Note |\n| --- | --- | --- | --- | --- |\n'
  awk -F '\t' '{ printf "| %s | %s | %s | %s | %s |\n", $1, $2, $3, $4, $5 }' "$work/rows"
  printf '\n## Counted by the licence that is taken\n\n'
  cut -f 4 "$work/rows" | sort | uniq -c | sort -k 1,1nr -k 2 \
    | awk '{ count = $1; $1 = ""; sub(/^ /, ""); printf "- %s: %d\n", $0, count }'
} >"$work/list"

# A licence that is taken and not allowed. "not fetched" is none: such a
# package is in no program built here, and the machine that fetches it
# reads its manifest and checks it then.
not_allowed="$(cut -f 4 "$work/rows" | sort -u | grep -vxF -e 'not fetched' \
  | grep -vxF -f "$work/allowed" || true)"

if [ "$mode" = write ]; then
  mv -f -- "$work/list" "$LIST"
  echo "third-party: $(wc -l <"$work/rows") packages in $LIST"
  if [ -n "$not_allowed" ]; then
    echo "third-party: not in $ALLOWED, so ci/check.sh will fail:" >&2
    printf '  %s\n' "$not_allowed" >&2
    awk -F '\t' 'NR == FNR { bad[$0] = 1; next } ($4 in bad) { printf "    %s %s\n", $1, $2 }' \
      <(printf '%s\n' "$not_allowed") "$work/rows" >&2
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
  awk -F '\t' 'NR == FNR { bad[$0] = 1; next } ($4 in bad) { printf "  %s %s: %s\n", $1, $2, $4 }' \
    <(printf '%s\n' "$not_allowed") "$work/rows" >&2
  echo "third-party: allowing a licence is a decision of the owner, not a line to add in passing" >&2
  failed=1
fi
if [ "$failed" = 0 ]; then
  echo "third-party: $(wc -l <"$work/rows") packages, every licence taken is allowed"
fi
exit "$failed"
