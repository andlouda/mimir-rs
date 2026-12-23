#!/usr/bin/env bash
# Installs Mimir for the user who runs this, and for nobody else: no root,
# no service, no autostart, no file outside the user's home (docs/INSTALL.md,
# and docs/SPEC.md, "Installation je Nutzer").
#
# What keeps it stable:
#   - Every file is written beside its place, flushed and renamed. A program
#     that runs keeps the file it was started from.
#   - A change of several files is written down before it begins, in
#     <install directory>/transaction with what was there before. Whatever
#     ends the change halfway (an error, a signal, a power cut), the old
#     state is put back: by this run at its end, else by the next one. The
#     change is done with one rename: transaction -> previous.
#   - The version before is kept once, as `previous`.
# What keeps it safe:
#   - Only a commit whose check passed (target/check-ok), only the programs
#     built from it (target/release/mimir-build.txt).
#   - No link is followed, on no level below the home; nothing that belongs
#     to somebody else is used; a file this script did not install is never
#     replaced or removed.
#   - The manifest may only name the files of TARGETS below: whoever changes
#     it cannot make this script remove anything else.
#
# The texts are German: they speak to the owner.
#
# Functions that are asked in a condition ("if f", "f || ...") run without
# errexit. They say every failure with `return 1` themselves.
set -euo pipefail
umask 077
# One byte is one character: patterns and sorting are the same everywhere.
export LC_ALL=C
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY CDPATH

readonly APP_ID=io.github.andlouda.Mimir
# The directories of the production instance; a development instance has
# names of its own and is never touched here.
readonly PRODUCTION=mimir-rs

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT

COMMAND=''
FORCE=0
WITH_DATA=0
FROM=''

# Why the last question was answered with no.
PROBLEM=''
# Directories already warned about, each between bars.
WARNED='|'
# Whether this run holds the lock and changes things: then its end tidies.
CHANGING=0
# Directories this run made and has not written down yet.
CREATED=()

say() { printf '%s\n' "$*"; }
warn() { printf 'Achtung: %s\n' "$*" >&2; }
die() {
  printf 'Abbruch: %s\n' "$*" >&2
  exit 1
}
wrong_use() {
  printf 'ci/install-local.sh: %s (siehe --help)\n' "$*" >&2
  exit 2
}

show_help() {
  cat <<'HELP'
Installiert Mimir für dich allein, unter deinem Home-Verzeichnis, ohne root.

  ci/install-local.sh [install]     installieren oder auf den neuen Stand bringen
  ci/install-local.sh --verify      jede installierte Datei gegen das Manifest prüfen
  ci/install-local.sh --rollback    zur vorigen Version wechseln; noch einmal: wieder vor
  ci/install-local.sh --uninstall   genau die installierten Dateien entfernen
  ci/install-local.sh --help        diese Hilfe

Zusätze:
  --from VERZEICHNIS   Programme von dort statt aus target/release
  --force              auch Dateien ersetzen oder entfernen, die seit der
                       Installation verändert wurden (nie fremde Dateien)
  --with-data          nur mit --uninstall: auch Mimirs Daten löschen, samt
                       Tresor; fragt am Terminal nach einem Wort

Vorher nötig, im sauberen Arbeitsverzeichnis:
  ci/check.sh          die Prüfung dieses Stands
  ci/build-release.sh  die Programme dieses Stands
Mehr dazu in docs/INSTALL.md.
HELP
}

# --- What the user asked for -----------------------------------------------

set_command() {
  if [ -n "$COMMAND" ]; then
    wrong_use "nur ein Auftrag auf einmal"
  fi
  COMMAND="$1"
}

while [ $# -gt 0 ]; do
  case "$1" in
    install | --install) set_command install ;;
    --verify) set_command verify ;;
    --rollback) set_command rollback ;;
    --uninstall) set_command uninstall ;;
    -h | --help)
      show_help
      exit 0
      ;;
    --force) FORCE=1 ;;
    --with-data) WITH_DATA=1 ;;
    --from)
      if [ $# -lt 2 ] || [ -z "$2" ]; then
        wrong_use "--from braucht ein Verzeichnis"
      fi
      FROM="$2"
      shift
      ;;
    *) wrong_use "unbekannt: $1" ;;
  esac
  shift
done
if [ -z "$COMMAND" ]; then COMMAND=install; fi
if [ "$WITH_DATA" = 1 ] && [ "$COMMAND" != uninstall ]; then
  wrong_use "--with-data gibt es nur mit --uninstall"
fi
if [ -n "$FROM" ] && [ "$COMMAND" != install ]; then
  wrong_use "--from gibt es nur beim Installieren"
fi
if [ "$FORCE" = 1 ] && [ "$COMMAND" = verify ]; then
  wrong_use "--force gibt es nicht mit --verify"
fi

if [ "$(id -u)" -eq 0 ]; then
  die "nicht als root. Mimir wird je Nutzer installiert, ohne root und ohne sudo."
fi

# --- Places ----------------------------------------------------------------

# Whether a path is absolute and plain: no ".", "..", "//" or "/" at the
# end, nothing that would need escaping in the manifest, valid UTF-8.
is_plain_path() { # <path>
  case "$1" in
    /*) ;;
    *) return 1 ;;
  esac
  case "$1/" in
    *//* | */./* | */../*) return 1 ;;
  esac
  case "$1" in
    *[[:cntrl:]]* | *'"'* | *\\*) return 1 ;;
  esac
  printf '%s' "$1" | iconv -f UTF-8 -t UTF-8 >/dev/null 2>&1 || return 1
}

# The value of an XDG variable if it is absolute, else the default.
base_directory() { # <value> <default>
  case "$1" in
    /*) printf '%s' "${1%/}" ;;
    *) printf '%s' "$2" ;;
  esac
}

require_inside_home() { # <path>
  if ! is_plain_path "$1"; then
    die "der Pfad '$1' ist nicht einfach genug (kein '..', kein '//', keine Steuerzeichen, kein \" und kein \\)."
  fi
  case "$1" in
    "$HOME_DIR"/*) ;;
    *) die "$1 liegt nicht in deinem Home-Verzeichnis $HOME_DIR. Dorthin wird nichts installiert." ;;
  esac
}

HOME_DIR="${HOME:-}"
HOME_DIR="${HOME_DIR%/}"
if ! is_plain_path "$HOME_DIR"; then
  die "HOME ist kein einfacher absoluter Pfad: '${HOME:-}'"
fi
if [ ! -d "$HOME_DIR" ]; then
  die "HOME gibt es nicht: $HOME_DIR"
fi
DATA_HOME="$(base_directory "${XDG_DATA_HOME:-}" "$HOME_DIR/.local/share")"
readonly HOME_DIR DATA_HOME

# Not configurable: the one place for a user's own programs that systemd's
# file hierarchy and the XDG specification name.
readonly BIN="$HOME_DIR/.local/bin"
# Beside Mimir's data and not in it. No instance can have this directory:
# the word `install` is no instance name.
readonly INSTALL_DIR="$DATA_HOME/mimir-rs-install"
readonly MANIFEST="$INSTALL_DIR/manifest.json"

# Every file there is to install, in the order of the manifest.
readonly TARGETS=(
  "$BIN/mimir"
  "$BIN/mimir-hook"
  "$DATA_HOME/applications/$APP_ID.desktop"
  "$DATA_HOME/icons/hicolor/scalable/apps/$APP_ID.svg"
  "$DATA_HOME/metainfo/$APP_ID.metainfo.xml"
)
readonly MODES=(0755 0755 0644 0644 0644)

# By index of TARGETS. NEW: what shall be there. OLD: what the manifest
# says. WAS: what is on the disk, "-" where nothing is.
NEW_SHA=() NEW_MODE=() NEW_COMMIT='' NEW_AT=''
OLD_SHA=() OLD_COMMIT='' HAVE_OLD=0
WAS_SHA=() WAS_MODE=()
READ_SHA=() READ_MODE=() READ_COMMIT=''
# The files written beside their places, not renamed yet.
STAGED=()
BESIDE=''

# --- Looking at files ------------------------------------------------------

hash_of() { # <file>
  local line
  line="$(sha256sum <"$1")" || return 1
  printf '%s' "${line%% *}"
}

# The mode as four digits.
mode_of() { # <file>
  local mode
  mode="$(stat -c '%a' -- "$1")" || return 1
  printf '%04d' "$mode"
}

# Whether every directory from the home down to this one is a plain
# directory of the user, as far as it exists. Says in PROBLEM what is wrong.
# Warns where group or others may write; for the way to the programs a
# directory all may write to is a problem.
way_is_sound() { # <directory>
  local rest part mode at="$HOME_DIR"
  rest="${1#"$HOME_DIR"}"
  rest="${rest#/}"
  while :; do
    if [ -L "$at" ]; then
      PROBLEM="$at ist ein Link; Links wird nicht gefolgt"
      return 1
    fi
    if [ ! -e "$at" ]; then return 0; fi
    if [ ! -d "$at" ]; then
      PROBLEM="$at ist kein Verzeichnis"
      return 1
    fi
    if [ ! -O "$at" ]; then
      PROBLEM="$at gehört nicht dir"
      return 1
    fi
    if ! mode="$(mode_of "$at")"; then
      PROBLEM="$at lässt sich nicht ansehen"
      return 1
    fi
    case "$mode" in
      ???[2367])
        if [ "$1" = "$BIN" ]; then
          PROBLEM="in $at darf jeder schreiben (Rechte $mode); so könnte jeder das Programm austauschen. Abhilfe: chmod o-w"
          return 1
        fi
        warn_of_writers "$at" "$mode"
        ;;
      ??[2367]?) warn_of_writers "$at" "$mode" ;;
    esac
    if [ -z "$rest" ]; then return 0; fi
    part="${rest%%/*}"
    case "$rest" in
      */*) rest="${rest#*/}" ;;
      *) rest='' ;;
    esac
    at="$at/$part"
  done
}

warn_of_writers() { # <directory> <mode>
  case "$WARNED" in
    *"|$1|"*) return 0 ;;
  esac
  WARNED="$WARNED$1|"
  warn "in $1 dürfen auch andere schreiben (Rechte $2). Besser: chmod go-w"
}

# Whether nothing is at this place, or a plain file of the user.
target_is_sound() { # <file>
  if [ -L "$1" ]; then
    PROBLEM="$1 ist ein Link; Links wird nicht gefolgt"
    return 1
  fi
  if [ ! -e "$1" ]; then return 0; fi
  if [ ! -f "$1" ]; then
    PROBLEM="$1 ist keine gewöhnliche Datei"
    return 1
  fi
  if [ ! -O "$1" ]; then
    PROBLEM="$1 gehört nicht dir"
    return 1
  fi
}

require_sound_places() {
  local path
  way_is_sound "$INSTALL_DIR" || die "$PROBLEM."
  for path in "${TARGETS[@]}"; do
    way_is_sound "${path%/*}" || die "$PROBLEM."
    target_is_sound "$path" || die "$PROBLEM."
  done
}

# --- The manifest ----------------------------------------------------------

# Reads a manifest as write_manifest writes it, line by line; anything else
# is damage. The paths have to be those of TARGETS.
read_manifest() { # <file>
  local line number=0 count=0 all="${#TARGETS[@]}"
  local of_commit='^  "commit": "([0-9a-f]{40}|[0-9a-f]{64})",$'
  local of_time='^  "installed_at": [0-9]{1,12},$'
  local of_file='^    \{"path": "([^"]+)", "sha256": "([0-9a-f]{64})", "mode": "(0[0-7]{3})"\}(,?)$'
  READ_SHA=()
  READ_MODE=()
  READ_COMMIT=''
  PROBLEM="das Manifest $1 ist beschädigt oder gehört zu einer anderen Installation"
  if [ -L "$1" ] || [ ! -f "$1" ] || [ ! -O "$1" ]; then return 1; fi
  while IFS= read -r line; do
    number=$((number + 1))
    case "$number" in
      1) if [ "$line" != '{' ]; then return 1; fi ;;
      2) if [ "$line" != '  "version": 1,' ]; then return 1; fi ;;
      3)
        if ! [[ "$line" =~ $of_commit ]]; then return 1; fi
        READ_COMMIT="${BASH_REMATCH[1]}"
        ;;
      4) if ! [[ "$line" =~ $of_time ]]; then return 1; fi ;;
      5) if [ "$line" != '  "files": [' ]; then return 1; fi ;;
      *)
        if [ "$count" -lt "$all" ]; then
          if ! [[ "$line" =~ $of_file ]]; then return 1; fi
          if [ "${BASH_REMATCH[1]}" != "${TARGETS[$count]}" ]; then return 1; fi
          READ_SHA[count]="${BASH_REMATCH[2]}"
          READ_MODE[count]="${BASH_REMATCH[3]}"
          count=$((count + 1))
          # A comma after every file but the last.
          if [ "$count" -lt "$all" ] && [ "${BASH_REMATCH[4]}" != ',' ]; then return 1; fi
          if [ "$count" -eq "$all" ] && [ -n "${BASH_REMATCH[4]}" ]; then return 1; fi
        elif [ "$number" -eq $((6 + all)) ]; then
          if [ "$line" != '  ]' ]; then return 1; fi
        elif [ "$number" -eq $((7 + all)) ]; then
          if [ "$line" != '}' ]; then return 1; fi
        else
          return 1
        fi
        ;;
    esac
  done <"$1"
  if [ "$number" -ne $((7 + all)) ]; then return 1; fi
  PROBLEM=''
}

# The paths hold nothing that JSON would need escaped (is_plain_path).
write_manifest() { # <file>
  local index comma last=$((${#TARGETS[@]} - 1))
  {
    printf '{\n  "version": 1,\n  "commit": "%s",\n' "$NEW_COMMIT"
    printf '  "installed_at": %s,\n  "files": [\n' "$NEW_AT"
    for index in "${!TARGETS[@]}"; do
      comma=','
      if [ "$index" -eq "$last" ]; then comma=''; fi
      printf '    {"path": "%s", "sha256": "%s", "mode": "%s"}%s\n' \
        "${TARGETS[$index]}" "${NEW_SHA[$index]}" "${NEW_MODE[$index]}" "$comma"
    done
    printf '  ]\n}\n'
  } >"$1"
}

load_current() {
  HAVE_OLD=0
  if [ -e "$MANIFEST" ] || [ -L "$MANIFEST" ]; then
    read_manifest "$MANIFEST" || die "$PROBLEM. docs/INSTALL.md sagt, was dann zu tun ist."
    OLD_SHA=("${READ_SHA[@]}")
    OLD_COMMIT="$READ_COMMIT"
    HAVE_OLD=1
  fi
}

look_at_targets() {
  local index path
  for index in "${!TARGETS[@]}"; do
    path="${TARGETS[$index]}"
    WAS_SHA[index]='-'
    WAS_MODE[index]='-'
    if [ -e "$path" ]; then
      WAS_SHA[index]="$(hash_of "$path")"
      WAS_MODE[index]="$(mode_of "$path")"
    fi
  done
}

# Nothing is replaced that this script did not put there, unless it is the
# very same content.
require_own_targets() {
  local index was
  for index in "${!TARGETS[@]}"; do
    was="${WAS_SHA[$index]}"
    if [ "$was" = '-' ] || [ "$was" = "${NEW_SHA[$index]}" ]; then continue; fi
    if [ "$HAVE_OLD" = 0 ]; then
      die "${TARGETS[$index]} gibt es schon und stammt nicht von dieser Installation. Sieh sie dir an und räume sie selbst weg."
    fi
    if [ "$was" != "${OLD_SHA[$index]}" ] && [ "$FORCE" = 0 ]; then
      die "${TARGETS[$index]} wurde seit der Installation verändert. Sieh sie dir an; mit --force wird sie ersetzt."
    fi
  done
}

# --- Directories and the lock ----------------------------------------------

make_way() { # <directory>
  local rest part at="$HOME_DIR"
  way_is_sound "$1" || die "$PROBLEM."
  rest="${1#"$HOME_DIR"/}"
  while [ -n "$rest" ]; do
    part="${rest%%/*}"
    case "$rest" in
      */*) rest="${rest#*/}" ;;
      *) rest='' ;;
    esac
    at="$at/$part"
    if [ ! -d "$at" ]; then
      mkdir -- "$at"
      CREATED+=("$at")
    fi
  done
}

# Writes down which directories this script made, so that removing Mimir
# takes them away again if they are empty.
note_created() {
  local directory
  for directory in "${CREATED[@]}"; do
    printf '%s\n' "$directory" >>"$INSTALL_DIR/created"
  done
  CREATED=()
}

take_lock() {
  local descriptor
  if [ -L "$INSTALL_DIR/lock" ]; then
    die "$INSTALL_DIR/lock ist ein Link."
  fi
  exec {descriptor}>>"$INSTALL_DIR/lock"
  if ! flock -n "$descriptor"; then
    die "ein anderer Lauf dieses Skripts arbeitet gerade. Nichts wurde geändert."
  fi
  # A run that removed everything may have taken the file away meanwhile.
  if ! [ "$INSTALL_DIR/lock" -ef "/proc/self/fd/$descriptor" ]; then
    die "ein anderer Lauf hat gerade aufgeräumt. Bitte noch einmal starten."
  fi
}

# --- Changing files --------------------------------------------------------

# Writes a file beside its place, checks what was written, gives it its
# rights and flushes it. Its name is in BESIDE.
make_beside() { # <source> <sha256> <mode> <target>
  local now
  BESIDE="$(mktemp -- "${4%/*}/.mimir-install.XXXXXXXX")" || return 1
  cp -- "$1" "$BESIDE" || return 1
  now="$(hash_of "$BESIDE")" || return 1
  if [ "$now" != "$2" ]; then return 1; fi
  chmod -- "$3" "$BESIDE" || return 1
  sync -- "$BESIDE" || return 1
}

stage() { # <index> <source>
  make_beside "$2" "${NEW_SHA[$1]}" "${NEW_MODE[$1]}" "${TARGETS[$1]}" \
    || die "${TARGETS[$1]} ließ sich nicht vorbereiten. Nichts wurde geändert."
  STAGED[$1]="$BESIDE"
}

# Replaces what is there by what is staged, all of it or nothing.
carry_out() { # <install or rollback>
  local index was draft now whole="$HAVE_OLD" transaction="$INSTALL_DIR/transaction"

  # What is there now, whole and flushed, before the first change.
  draft="$(mktemp -d -- "$INSTALL_DIR/draft.XXXXXXXX")"
  mkdir -- "$draft/content"
  if [ "$HAVE_OLD" = 1 ]; then
    cp -- "$MANIFEST" "$draft/manifest.json"
    sync -- "$draft/manifest.json"
  fi
  : >"$draft/journal"
  for index in "${!TARGETS[@]}"; do
    was="${WAS_SHA[$index]}"
    if [ "$HAVE_OLD" = 1 ] && [ "$was" != "${OLD_SHA[$index]}" ]; then whole=0; fi
    if [ "$was" != '-' ]; then
      cp -- "${TARGETS[$index]}" "$draft/content/$was"
      now="$(hash_of "$draft/content/$was")"
      if [ "$now" != "$was" ]; then
        die "${TARGETS[$index]} ändert sich gerade. Nichts wurde geändert."
      fi
      sync -- "$draft/content/$was"
    fi
    printf '%s\t%s\t%s\t%s\n' "$was" "${WAS_MODE[$index]}" "${NEW_SHA[$index]}" \
      "${TARGETS[$index]}" >>"$draft/journal"
  done
  sync -- "$draft/journal" "$draft/content" "$draft"
  mv -T -- "$draft" "$transaction"
  sync -- "$INSTALL_DIR"

  # From here on, whatever goes wrong, put_back brings the old state back.
  for index in "${!TARGETS[@]}"; do
    if [ "${WAS_SHA[$index]}" = "${NEW_SHA[$index]}" ] \
      && [ "${WAS_MODE[$index]}" = "${NEW_MODE[$index]}" ]; then
      rm -f -- "${STAGED[$index]}"
    else
      mv -fT -- "${STAGED[$index]}" "${TARGETS[$index]}"
      sync -- "${TARGETS[$index]%/*}"
    fi
  done
  write_manifest "$INSTALL_DIR/manifest.new"
  sync -- "$INSTALL_DIR/manifest.new"
  mv -fT -- "$INSTALL_DIR/manifest.new" "$MANIFEST"
  sync -- "$INSTALL_DIR"

  # The rename of `transaction` is the moment the change is done.
  if [ "$whole" = 1 ]; then
    if [ -d "$INSTALL_DIR/previous" ]; then
      mv -T -- "$INSTALL_DIR/previous" "$INSTALL_DIR/previous.old"
    fi
    mv -T -- "$transaction" "$INSTALL_DIR/previous"
    sync -- "$INSTALL_DIR"
    rm -f -- "$INSTALL_DIR/previous/journal"
    rm -rf -- "$INSTALL_DIR/previous.old"
  else
    mv -T -- "$transaction" "$INSTALL_DIR/finished"
    sync -- "$INSTALL_DIR"
    if [ "$HAVE_OLD" = 1 ]; then
      warn "die bisherige Installation war nicht mehr vollständig; sie wird nicht als vorige Version aufgehoben."
    fi
    # After a rollback the copy is the version that is installed now.
    if [ "$1" = rollback ]; then rm -rf -- "$INSTALL_DIR/previous"; fi
  fi
}

# Brings back what `transaction` says was there. Asked in conditions only.
put_back() {
  local was_sha was_mode new_sha path now mode index=0 failed=0
  local transaction="$INSTALL_DIR/transaction"
  while IFS=$'\t' read -r was_sha was_mode new_sha path; do
    if [ "$path" != "${TARGETS[$index]:-}" ]; then
      warn "$transaction/journal ist beschädigt."
      return 1
    fi
    index=$((index + 1))
    if ! way_is_sound "${path%/*}" || ! target_is_sound "$path"; then
      warn "$PROBLEM."
      failed=1
      continue
    fi
    now='-'
    mode='-'
    if [ -e "$path" ]; then
      now="$(hash_of "$path")" || now='?'
      mode="$(mode_of "$path")" || mode='?'
    fi
    if [ "$was_sha" = '-' ]; then
      if [ "$now" = "$new_sha" ]; then
        rm -f -- "$path" || failed=1
      fi
    elif [ "$now" != "$was_sha" ] || [ "$mode" != "$was_mode" ]; then
      if make_beside "$transaction/content/$was_sha" "$was_sha" "$was_mode" "$path" \
        && mv -fT -- "$BESIDE" "$path"; then
        sync -- "${path%/*}" || failed=1
      else
        warn "$path ließ sich nicht zurückholen."
        failed=1
      fi
    fi
  done <"$transaction/journal"
  if [ "$failed" = 1 ] || [ "$index" -ne "${#TARGETS[@]}" ]; then return 1; fi
  if [ -f "$transaction/manifest.json" ]; then
    cp -- "$transaction/manifest.json" "$INSTALL_DIR/manifest.new" || return 1
    sync -- "$INSTALL_DIR/manifest.new" || return 1
    mv -fT -- "$INSTALL_DIR/manifest.new" "$MANIFEST" || return 1
  else
    rm -f -- "$MANIFEST" || return 1
  fi
  rm -rf -- "$INSTALL_DIR/finished" || return 1
  mv -T -- "$transaction" "$INSTALL_DIR/finished" || return 1
  sync -- "$INSTALL_DIR" || return 1
}

# Leaves the install directory in one of its two states: this version, or
# the one before. Asked in conditions only.
settle() {
  local left path directory failed=0
  if [ ! -d "$INSTALL_DIR" ]; then return 0; fi
  if [ -d "$INSTALL_DIR/transaction" ]; then
    put_back || return 1
    warn "der Wechsel wurde nicht fertig; der vorige Stand ist wieder da."
  fi
  if [ -d "$INSTALL_DIR/previous.old" ]; then
    if [ -d "$INSTALL_DIR/previous" ]; then
      rm -rf -- "$INSTALL_DIR/previous.old" || return 1
    else
      mv -T -- "$INSTALL_DIR/previous.old" "$INSTALL_DIR/previous" || return 1
    fi
  fi
  for left in "$INSTALL_DIR"/draft.* "$INSTALL_DIR/finished" "$INSTALL_DIR/manifest.new"; do
    if [ -e "$left" ]; then rm -rf -- "$left" || failed=1; fi
  done
  for path in "${TARGETS[@]}"; do
    directory="${path%/*}"
    if ! way_is_sound "$directory"; then continue; fi
    for left in "$directory"/.mimir-install.*; do
      if [ -f "$left" ] && [ ! -L "$left" ]; then rm -f -- "$left" || failed=1; fi
    done
  done
  return "$failed"
}

# Without a manifest nothing is installed: takes away what this script made
# for itself, and the directories it made if nothing else is in them. Never
# fails: what does not go stays.
leave_nothing() {
  local directory
  local made=()
  if [ ! -d "$INSTALL_DIR" ]; then return 0; fi
  if [ -f "$INSTALL_DIR/created" ] && [ ! -L "$INSTALL_DIR/created" ]; then
    # In reverse order a directory comes before the one it is in.
    mapfile -t made < <(sort -r -- "$INSTALL_DIR/created")
  fi
  rm -f -- "$INSTALL_DIR/created" "$INSTALL_DIR/lock" || true
  rmdir -- "$INSTALL_DIR" 2>/dev/null || true
  for directory in "${made[@]}"; do
    case "$directory" in
      "$HOME_DIR"/*) ;;
      *) continue ;;
    esac
    if way_is_sound "$directory" && [ -d "$directory" ]; then
      rmdir -- "$directory" 2>/dev/null || true
    fi
  done
}

at_the_end() {
  local status=$?
  trap - EXIT
  trap '' HUP INT TERM
  set +e
  if [ "$CHANGING" = 1 ]; then
    note_created
    if settle; then
      if [ ! -e "$MANIFEST" ]; then leave_nothing; fi
    else
      warn "der vorige Stand ließ sich nicht ganz herstellen. Der nächste Lauf versucht es wieder; was dazu nötig ist, liegt in $INSTALL_DIR/transaction."
      status=1
    fi
  fi
  exit "$status"
}
trap at_the_end EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# --- What a commit has to have shown ---------------------------------------

BUILT_COMMIT='' BUILT_MIMIR='' BUILT_HOOK=''

read_build_stamp() {
  local key value of_hash='^[0-9a-f]{64}$'
  if [ ! -f "$FROM/mimir-build.txt" ]; then
    die "$FROM/mimir-build.txt fehlt; so ist nicht bekannt, aus welchem Commit die Programme sind. Erst: ci/build-release.sh"
  fi
  while read -r key value; do
    case "$key" in
      commit) BUILT_COMMIT="$value" ;;
      mimir) BUILT_MIMIR="$value" ;;
      mimir-hook) BUILT_HOOK="$value" ;;
    esac
  done <"$FROM/mimir-build.txt"
  if ! [[ "$BUILT_MIMIR" =~ $of_hash && "$BUILT_HOOK" =~ $of_hash ]]; then
    die "$FROM/mimir-build.txt ist unvollständig. Erst: ci/build-release.sh"
  fi
}

require_program() { # <file> <sha256>
  local now
  if [ -L "$1" ] || [ ! -f "$1" ]; then
    die "$1 fehlt oder ist keine gewöhnliche Datei. Erst: ci/build-release.sh"
  fi
  now="$(hash_of "$1")"
  if [ "$now" != "$2" ]; then
    die "$1 ist nicht das Programm, das ci/build-release.sh gebaut hat (Prüfsumme anders). Erst: ci/build-release.sh"
  fi
}

require_checked_commit() {
  local changes tree stamp passed=0
  # A plain assignment: a git that fails ends the script instead of looking
  # like a clean tree.
  changes="$(git -C "$ROOT" status --porcelain --untracked-files=normal)"
  if [ -n "$changes" ]; then
    printf '%s\n' "$changes" >&2
    die "das Arbeitsverzeichnis hat Änderungen, die in keinem Commit stehen."
  fi
  NEW_COMMIT="$(git -C "$ROOT" rev-parse --verify 'HEAD^{commit}')"
  tree="$(git -C "$ROOT" rev-parse --verify 'HEAD^{tree}')"
  if [ -f "$ROOT/target/check-ok" ]; then
    while read -r stamp _; do
      if [ "$stamp" = "$tree" ]; then passed=1; fi
    done <"$ROOT/target/check-ok"
  fi
  if [ "$passed" = 0 ]; then
    die "für den Commit $NEW_COMMIT gibt es keinen grünen Prüflauf. Erst: ci/check.sh"
  fi
  read_build_stamp
  if [ "$BUILT_COMMIT" != "$NEW_COMMIT" ]; then
    die "die Programme in $FROM sind aus dem Commit '$BUILT_COMMIT', nicht aus $NEW_COMMIT. Erst: ci/build-release.sh"
  fi
  require_program "$FROM/mimir" "$BUILT_MIMIR"
  require_program "$FROM/mimir-hook" "$BUILT_HOOK"
}

# The path as the value of `Exec`: quoted as the Desktop Entry Specification
# says, with the backslash itself doubled because the value is a string,
# and with "%" doubled because it starts a field code. The path holds
# neither a quote nor a backslash (is_plain_path).
exec_value() { # <path>
  local out='' character index
  for ((index = 0; index < ${#1}; index++)); do
    character="${1:index:1}"
    case "$character" in
      '%') out+='%%' ;;
      '$') out+='\\$' ;;
      '`') out+='\\`' ;;
      *) out+="$character" ;;
    esac
  done
  printf '"%s"' "$out"
}

write_desktop_entry() { # <file>
  local line value filled=0
  value="$(exec_value "$BIN/mimir")"
  while IFS= read -r line; do
    if [ "$line" = 'Exec=@EXEC@' ]; then
      line="Exec=$value"
      filled=1
    fi
    printf '%s\n' "$line"
  done <"$ROOT/ci/install/$APP_ID.desktop" >"$1"
  if [ "$filled" = 0 ]; then
    die "ci/install/$APP_ID.desktop hat keine Zeile Exec=@EXEC@."
  fi
}

check_descriptions() { # <desktop entry>
  if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$1" || die "der Programmeintrag ist nicht gültig. Nichts wurde geändert."
  else
    say "Hinweis: desktop-file-validate fehlt; der Programmeintrag wurde nicht geprüft."
  fi
  if command -v appstreamcli >/dev/null 2>&1; then
    appstreamcli validate --no-net "$ROOT/ci/install/$APP_ID.metainfo.xml" >/dev/null 2>&1 \
      || warn "appstreamcli hat an ci/install/$APP_ID.metainfo.xml etwas auszusetzen."
  else
    say "Hinweis: appstreamcli fehlt; die Beschreibung (AppStream) wurde nicht geprüft."
  fi
}

# Refreshes the caches of the desktop where there are any. Without a cache
# the desktop reads the directories themselves, and making one here would
# leave a file behind that nobody removes.
refresh_caches() {
  local applications="$DATA_HOME/applications" icons="$DATA_HOME/icons/hicolor"
  if ! command -v update-desktop-database >/dev/null 2>&1; then
    say "Hinweis: update-desktop-database fehlt; nicht nötig, nur der Menüeintrag kann später erscheinen."
  elif [ -f "$applications/mimeinfo.cache" ] && [ ! -L "$applications/mimeinfo.cache" ]; then
    update-desktop-database -q "$applications" \
      || warn "update-desktop-database ist gescheitert; die Installation gilt trotzdem."
  fi
  if ! command -v gtk-update-icon-cache >/dev/null 2>&1; then
    say "Hinweis: gtk-update-icon-cache fehlt; nicht nötig, nur das Symbol kann später erscheinen."
  elif [ -f "$icons/icon-theme.cache" ] && [ ! -L "$icons/icon-theme.cache" ]; then
    gtk-update-icon-cache -q -f -t "$icons" \
      || warn "gtk-update-icon-cache ist gescheitert; die Installation gilt trotzdem."
  fi
}

warn_about_path() {
  local entries=() directory earlier='' found=0
  IFS=: read -r -a entries <<<"${PATH:-}"
  for directory in "${entries[@]}"; do
    if [ "${directory%/}" = "$BIN" ]; then
      found=1
      break
    fi
    if [ -z "$earlier" ] && [ -n "$directory" ] && [ -f "$directory/mimir" ] \
      && [ -x "$directory/mimir" ]; then
      earlier="$directory/mimir"
    fi
  done
  if [ "$found" = 0 ]; then
    warn "$BIN steht nicht in PATH; 'mimir' ohne Pfad startet deshalb nicht dieses Programm."
  fi
  if [ -n "$earlier" ]; then
    warn "'mimir' ohne Pfad startet $earlier, nicht das installierte Programm."
  fi
}

show_files() {
  local index
  say "Commit $NEW_COMMIT"
  for index in "${!TARGETS[@]}"; do
    say "  ${NEW_SHA[$index]}  ${TARGETS[$index]}"
  done
}

# --- The commands ----------------------------------------------------------

command_install() {
  local index path draft same=1
  local sources=()
  if [ -z "$FROM" ]; then FROM="$ROOT/target/release"; fi
  require_checked_commit
  require_sound_places

  make_way "$INSTALL_DIR"
  take_lock
  CHANGING=1
  chmod 0700 "$INSTALL_DIR"
  note_created
  settle || die "ein früherer, abgebrochener Wechsel ließ sich nicht zurücknehmen."
  load_current

  draft="$INSTALL_DIR/draft.$APP_ID.desktop"
  write_desktop_entry "$draft"
  check_descriptions "$draft"
  sources=(
    "$FROM/mimir"
    "$FROM/mimir-hook"
    "$draft"
    "$ROOT/ci/install/$APP_ID.svg"
    "$ROOT/ci/install/$APP_ID.metainfo.xml"
  )
  NEW_AT="$(date +%s)"
  NEW_MODE=("${MODES[@]}")
  # The programs by the sums of the build stamp, not by what lies there now:
  # stage compares the copy with them.
  NEW_SHA[0]="$BUILT_MIMIR"
  NEW_SHA[1]="$BUILT_HOOK"
  for index in 2 3 4; do
    NEW_SHA[index]="$(hash_of "${sources[$index]}")"
  done

  look_at_targets
  require_own_targets
  for index in "${!TARGETS[@]}"; do
    if [ "${WAS_SHA[$index]}" != "${NEW_SHA[$index]}" ] \
      || [ "${WAS_MODE[$index]}" != "${NEW_MODE[$index]}" ]; then
      same=0
    fi
  done
  if [ "$HAVE_OLD" = 1 ] && [ "$OLD_COMMIT" = "$NEW_COMMIT" ] && [ "$same" = 1 ]; then
    say "Dieser Stand ist schon installiert; nichts wurde geändert."
    show_files
    warn_about_path
    return 0
  fi

  for path in "${TARGETS[@]}"; do
    make_way "${path%/*}"
    note_created
  done
  for index in "${!TARGETS[@]}"; do
    stage "$index" "${sources[$index]}"
  done
  carry_out install

  say "Mimir ist installiert."
  show_files
  refresh_caches
  warn_about_path
  if [ "$HAVE_OLD" = 1 ]; then
    say "Ein laufendes Mimir läuft mit seiner Version weiter, bis du es neu startest."
  fi
}

command_rollback() {
  local index path previous="$INSTALL_DIR/previous"
  local sources=()
  require_sound_places
  if [ ! -d "$INSTALL_DIR" ]; then die "es ist nichts installiert."; fi
  take_lock
  CHANGING=1
  settle || die "ein früherer, abgebrochener Wechsel ließ sich nicht zurücknehmen."
  if [ ! -d "$previous" ] || [ -L "$previous" ]; then
    die "es gibt keine vorige Version."
  fi
  read_manifest "$previous/manifest.json" || die "$PROBLEM."
  NEW_SHA=("${READ_SHA[@]}")
  NEW_MODE=("${READ_MODE[@]}")
  NEW_COMMIT="$READ_COMMIT"
  NEW_AT="$(date +%s)"
  load_current
  if [ "$HAVE_OLD" = 0 ]; then die "es ist nichts installiert."; fi

  look_at_targets
  require_own_targets
  for index in "${!TARGETS[@]}"; do
    sources[index]="$previous/content/${NEW_SHA[$index]}"
    if [ -L "${sources[$index]}" ] || [ ! -f "${sources[$index]}" ]; then
      die "die vorige Version ist unvollständig. Nichts wurde geändert."
    fi
  done
  for path in "${TARGETS[@]}"; do
    make_way "${path%/*}"
    note_created
  done
  for index in "${!TARGETS[@]}"; do
    stage "$index" "${sources[$index]}"
  done
  carry_out rollback

  say "Gewechselt von $OLD_COMMIT zu $NEW_COMMIT. Noch einmal --rollback wechselt zurück."
  show_files
  refresh_caches
  say "Ein laufendes Mimir läuft mit seiner Version weiter, bis du es neu startest."
}

command_verify() {
  local index path now differences=0 previous="$INSTALL_DIR/previous"
  way_is_sound "$INSTALL_DIR" || die "$PROBLEM."
  if [ ! -d "$INSTALL_DIR" ]; then die "es ist nichts installiert."; fi
  take_lock
  if [ -d "$INSTALL_DIR/transaction" ]; then
    say "ANDERS  ein Wechsel wurde unterbrochen; der nächste Lauf von install oder --rollback nimmt ihn zurück"
    differences=1
  fi
  if [ ! -e "$MANIFEST" ]; then die "es ist nichts installiert."; fi
  read_manifest "$MANIFEST" || die "$PROBLEM."
  say "Installiert ist der Commit $READ_COMMIT."
  for index in "${!TARGETS[@]}"; do
    path="${TARGETS[$index]}"
    if ! way_is_sound "${path%/*}" || ! target_is_sound "$path"; then
      say "ANDERS  $PROBLEM"
      differences=1
      continue
    fi
    if [ ! -e "$path" ]; then
      say "ANDERS  $path fehlt"
      differences=1
      continue
    fi
    if ! now="$(hash_of "$path")"; then
      say "ANDERS  $path lässt sich nicht lesen"
      differences=1
      continue
    fi
    if [ "$now" != "${READ_SHA[$index]}" ]; then
      say "ANDERS  $path hat einen anderen Inhalt: $now statt ${READ_SHA[$index]}"
      differences=1
    else
      say "passt   $now  $path"
    fi
    now="$(mode_of "$path")"
    if [ "$now" != "${READ_MODE[$index]}" ]; then
      say "ANDERS  $path hat die Rechte $now statt ${READ_MODE[$index]}"
      differences=1
    fi
  done
  if [ -d "$previous" ] && [ ! -L "$previous" ]; then
    if ! read_manifest "$previous/manifest.json"; then
      say "ANDERS  $PROBLEM"
      differences=1
    else
      for index in "${!TARGETS[@]}"; do
        path="$previous/content/${READ_SHA[$index]}"
        now='-'
        if [ -f "$path" ] && [ ! -L "$path" ]; then
          now="$(hash_of "$path")" || now='-'
        fi
        if [ "$now" != "${READ_SHA[$index]}" ]; then
          say "ANDERS  in der vorigen Version fehlt ${TARGETS[$index]##*/} oder ist verändert"
          differences=1
        fi
      done
      say "Die vorige Version ist der Commit $READ_COMMIT."
    fi
  else
    say "Eine vorige Version gibt es nicht."
  fi
  if [ "$differences" = 1 ]; then
    say "Es gibt Unterschiede."
    exit 1
  fi
  say "Alles ist, wie es installiert wurde."
}

# The data of the production instance, in DATA.
DATA=()
find_data() {
  local config state cache path
  config="$(base_directory "${XDG_CONFIG_HOME:-}" "$HOME_DIR/.config")"
  state="$(base_directory "${XDG_STATE_HOME:-}" "$HOME_DIR/.local/state")"
  cache="$(base_directory "${XDG_CACHE_HOME:-}" "$HOME_DIR/.cache")"
  for path in \
    "$DATA_HOME/$PRODUCTION" "$DATA_HOME/$PRODUCTION-vault" "$DATA_HOME/$PRODUCTION-record" \
    "$config/$PRODUCTION" "$state/$PRODUCTION" "$cache/$PRODUCTION"; do
    require_inside_home "$path"
    way_is_sound "$path" || die "$PROBLEM. Nichts wurde entfernt."
    if [ -d "$path" ]; then DATA+=("$path"); fi
  done
}

# A Mimir that runs has its sockets open in the runtime directory. The
# kernel lists them, also those of a program that lets nobody look at it.
require_mimir_ended() {
  local runtime="${XDG_RUNTIME_DIR:-}"
  case "$runtime" in
    /*) ;;
    *)
      warn "XDG_RUNTIME_DIR ist nicht gesetzt; ob Mimir noch läuft, ist nicht festzustellen."
      return 0
      ;;
  esac
  if grep -qF -- " ${runtime%/}/$PRODUCTION/" /proc/net/unix; then
    die "Mimir läuft noch, oder eine seiner SSH-Verbindungen. Beende es zuerst. Nichts wurde entfernt."
  fi
}

ask_for_data() {
  local word=''
  if [ ! -t 0 ] || [ ! -t 1 ]; then
    die "--with-data fragt an einem Terminal nach und läuft ohne eines nicht. Nichts wurde entfernt."
  fi
  find_data
  require_mimir_ended
  if [ "${#DATA[@]}" -eq 0 ]; then
    say "Es gibt keine Daten von Mimir."
    return 0
  fi
  say "Diese Verzeichnisse werden ganz gelöscht, mit Profilen, Einstellungen, Aufzeichnung und Tresor:"
  printf '  %s\n' "${DATA[@]}"
  say "Die Geheimnisse im Tresor sind danach verloren; es gibt keinen Weg zurück."
  printf 'Zum Löschen LOESCHEN eingeben: '
  IFS= read -r word || word=''
  if [ "$word" != LOESCHEN ]; then die "nicht bestätigt. Nichts wurde entfernt."; fi
  require_mimir_ended
}

remove_files() {
  local index path now
  if [ ! -d "$INSTALL_DIR" ]; then
    say "Es ist nichts installiert."
    return 0
  fi
  take_lock
  CHANGING=1
  settle || die "ein früherer, abgebrochener Wechsel ließ sich nicht zurücknehmen."
  load_current
  if [ "$HAVE_OLD" = 0 ]; then
    say "Es ist nichts installiert."
    return 0
  fi
  for index in "${!TARGETS[@]}"; do
    path="${TARGETS[$index]}"
    if ! way_is_sound "${path%/*}" || ! target_is_sound "$path"; then
      warn "$PROBLEM; $path bleibt."
      continue
    fi
    if [ ! -e "$path" ]; then
      say "fehlt schon  $path"
      continue
    fi
    now="$(hash_of "$path")"
    if [ "$now" = "${OLD_SHA[$index]}" ] || [ "$FORCE" = 1 ]; then
      rm -f -- "$path"
      say "entfernt     $path"
    else
      warn "$path wurde seit der Installation verändert und bleibt. Mit --force wäre sie entfernt worden."
    fi
  done
  refresh_caches
  rm -rf -- "$INSTALL_DIR/previous"
  # Last: until here another run can go on where this one stopped.
  rm -f -- "$MANIFEST"
  leave_nothing
  CHANGING=0
}

command_uninstall() {
  local path
  way_is_sound "$INSTALL_DIR" || die "$PROBLEM."
  if [ "$WITH_DATA" = 1 ]; then ask_for_data; fi
  remove_files
  if [ "$WITH_DATA" = 1 ]; then
    for path in "${DATA[@]}"; do
      way_is_sound "$path" || die "$PROBLEM."
      rm -rf --one-file-system -- "${path:?}"
      say "gelöscht     $path"
    done
  else
    say "Mimirs Daten bleiben, wo sie sind (docs/INSTALL.md nennt die Verzeichnisse)."
  fi
  say "Hast du auf der Seite Hooks etwas eingerichtet, zeigen diese Einträge noch auf $BIN/mimir-hook; docs/INSTALL.md sagt, wie du sie entfernst."
}

require_inside_home "$DATA_HOME"
case "$COMMAND" in
  install) command_install ;;
  verify) command_verify ;;
  rollback) command_rollback ;;
  uninstall) command_uninstall ;;
esac
