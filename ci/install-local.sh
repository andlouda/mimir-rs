#!/bin/bash -p
# Installs Mimir for the user who runs this, and for nobody else: no root,
# no service, no autostart, no file outside the user's home (docs/INSTALL.md,
# and docs/SPEC.md, "Installation je Nutzer").
#
# This script decides what may be installed: only a commit whose check
# passed whole (target/check-ok), only the programs built from it
# (target/release/mimir-build.txt). It touches no file below the home
# itself. That is done by `mimir install-files` (crates/mimir-core/src/
# installer): a shell cannot look at a path and use it without a gap in
# between. The caches of the desktop are the one exception; programs of the
# desktop refresh them, and only where there are any.
#
# Which `mimir` does it: when installing, the one that is installed. For
# everything else the one that was built here if its build stamp fits, else
# the installed one if the manifest has its checksum.
#
# The environment of the caller does not count beyond the places it names
# (ci/clean-env.sh): PATH is the system's, and the program gets an
# environment that is made up here.
#
# The texts are German: they speak to the owner.
case "$-" in
  *p*) ;;
  *) exec /bin/bash -p -- "${BASH_SOURCE[0]}" "$@" ;;
esac
set -euo pipefail
umask 077
# One byte is one character: patterns and sorting are the same everywhere.
export LC_ALL=C
# shellcheck source=ci/clean-env.sh
. "${BASH_SOURCE[0]%/*}/clean-env.sh"

readonly APP_ID=io.github.andlouda.Mimir

COMMAND=''
FORCE=0
WITH_DATA=0
FROM=''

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
  --from VERZEICHNIS   Kopien der hier gebauten Programme von dort nehmen statt
                       aus target/release; sie müssen die Prüfsummen aus
                       target/release/mimir-build.txt haben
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

# Only to find the program and to say something about PATH. The program
# looks at every place itself and refuses what is not plain, not inside the
# home or not the user's alone.
HOME_DIR="${HOME:-}"
HOME_DIR="${HOME_DIR%/}"
case "$HOME_DIR" in
  /*) ;;
  *) die "HOME ist kein absoluter Pfad: '${HOME:-}'" ;;
esac
case "${XDG_DATA_HOME:-}" in
  /*) DATA_HOME="${XDG_DATA_HOME%/}" ;;
  *) DATA_HOME="$HOME_DIR/.local/share" ;;
esac
readonly HOME_DIR DATA_HOME
readonly BIN="$HOME_DIR/.local/bin"
readonly INSTALL_DIR="$DATA_HOME/mimir-rs-install"

# What is made here and not in the home: the copies of the programs that are
# checked, run and installed, and the entry of the menu.
DRAFT=''
tidy_draft() {
  if [ -n "$DRAFT" ]; then rm -rf -- "${DRAFT:?}"; fi
}
trap tidy_draft EXIT

hash_of() { # <file>
  local line
  line="$(sha256sum <"$1")" || return 1
  printf '%s' "${line%% *}"
}

# --- The program that touches the files ------------------------------------

# Runs `mimir install-files` with an environment that names the places of
# the user and nothing else. Its texts are German, like the ones here.
install_files() { # <program> <words...>
  local program="$1" name
  local made_up=(PATH="$SYSTEM_PATH" LANG=de_DE.UTF-8 HOME="$HOME_DIR")
  shift
  for name in XDG_DATA_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR; do
    if [ -n "${!name:-}" ]; then made_up+=("$name=${!name}"); fi
  done
  /usr/bin/env -i "${made_up[@]}" "$program" install-files "$@"
}

# Whether this program knows the words this script uses. One from before
# them says how it is used, and ends.
knows_the_words() { # <program>
  [ "$(install_files "$1" form 2>/dev/null </dev/null)" = 2 ]
}

# Runs it and does not end in the middle of a change: a signal that ends the
# program is waited for, and then the change is taken back at once.
change_files() { # <program> <words...>
  local status=0 program="$1"
  trap : HUP INT TERM
  install_files "$@" || status=$?
  if [ "$status" -ge 128 ]; then
    warn "der Lauf wurde unterbrochen (Signal $((status - 128)))."
    install_files "$program" tidy || true
  fi
  trap - HUP INT TERM
  return "$status"
}

# Finds a program for everything but installing, in PROGRAM.
PROGRAM=''
find_program() {
  local built="$ROOT/target/release" sum
  if [ -f "$built/mimir-build.txt" ] && [ -f "$built/mimir" ] && [ ! -L "$built/mimir" ]; then
    sum="$(hash_of "$built/mimir")"
    if grep -qxF -- "mimir $sum" "$built/mimir-build.txt" && knows_the_words "$built/mimir"; then
      PROGRAM="$built/mimir"
      return 0
    fi
  fi
  if [ -f "$INSTALL_DIR/manifest.json" ] && [ -f "$BIN/mimir" ] && [ ! -L "$BIN/mimir" ]; then
    sum="$(hash_of "$BIN/mimir")"
    if grep -qF -- "{\"path\": \"$BIN/mimir\", \"sha256\": \"$sum\"," "$INSTALL_DIR/manifest.json" \
      && knows_the_words "$BIN/mimir"; then
      PROGRAM="$BIN/mimir"
      return 0
    fi
  fi
  die "dafür braucht es ein gebautes Mimir: Hier liegt keines, dessen Vermerk passt, und das installierte fehlt, ist älter oder wurde verändert. Erst: ci/build-release.sh"
}

# --- What a commit has to have shown ---------------------------------------

NEW_COMMIT='' BUILT_COMMIT='' BUILT_MIMIR='' BUILT_HOOK='' BUILT_TEXTS=''

# Which commit the programs are of, and their checksums: always from the
# stamp ci/build-release.sh wrote in this checkout, also with --from. A
# text file beside programs that lie elsewhere vouches for nothing: whoever
# put the programs there could have written it too (finding S8). So --from
# installs copies of what was built here, and nothing else.
read_build_stamp() {
  local key value of_hash='^[0-9a-f]{64}$'
  local stamp="$ROOT/target/release/mimir-build.txt"
  if [ -L "$stamp" ] || [ ! -f "$stamp" ]; then
    die "$stamp fehlt; so ist nicht bekannt, aus welchem Commit die Programme sind. Erst: ci/build-release.sh"
  fi
  while read -r key value; do
    case "$key" in
      commit) BUILT_COMMIT="$value" ;;
      mimir) BUILT_MIMIR="$value" ;;
      mimir-hook) BUILT_HOOK="$value" ;;
      third-party-licenses) BUILT_TEXTS="$value" ;;
    esac
  done <"$stamp"
  if ! [[ "$BUILT_MIMIR" =~ $of_hash && "$BUILT_HOOK" =~ $of_hash ]]; then
    die "$stamp ist unvollständig. Erst: ci/build-release.sh"
  fi
  if ! [[ "$BUILT_TEXTS" =~ $of_hash ]]; then
    die "$stamp nennt keine Lizenztexte der Bausteine; ohne sie wird nicht installiert. Erst: ci/build-release.sh"
  fi
}

# Copies a program, or the licence texts built with the programs, into the
# directory only this user may enter ($DRAFT) and compares the copy. From here on nothing looks at the place it came from:
# what was compared, what is asked whether it knows the words, what puts the
# files in place and what is installed are one file (finding H5 of the review
# of 25 December 2026; before, the path was read again each time, and whoever
# may write to the directory of --from could exchange it in between).
stage_built() { # <name> <sha256>
  local from="$FROM/$1" staged="$DRAFT/$1"
  if [ -L "$from" ] || [ ! -f "$from" ]; then
    die "$from fehlt oder ist keine gewöhnliche Datei. Erst: ci/build-release.sh"
  fi
  cp -- "$from" "$staged" || die "$from lässt sich nicht kopieren."
  chmod 0700 -- "$staged"
  if [ "$(hash_of "$staged")" != "$2" ]; then
    die "$from ist nicht die Datei, die ci/build-release.sh gebaut hat (Prüfsumme anders). Erst: ci/build-release.sh"
  fi
}

require_checked_commit() {
  local tree on_disk stamp extent passed=''
  # Plain assignments: a git that fails ends the script instead of looking
  # like a clean tree. What lies on the disk is read file by file; the index
  # is not asked, it can be told to pass over a file.
  NEW_COMMIT="$(git_here rev-parse --verify 'HEAD^{commit}')"
  tree="$(git_here rev-parse --verify 'HEAD^{tree}')"
  on_disk="$("$ROOT/ci/tree-hash.sh")" \
    || die "das Arbeitsverzeichnis lässt sich nicht mit dem Commit vergleichen."
  if [ "$on_disk" != "$tree" ]; then
    git_here status --porcelain --untracked-files=normal >&2
    die "das Arbeitsverzeichnis hat Änderungen, die in keinem Commit stehen. (Steht oben keine Datei, ist sie im Index markiert: git ls-files -v.)"
  fi
  if [ -f "$ROOT/target/check-ok" ]; then
    # The last word counts: a check that was whole and is followed by one
    # that was not says that a program is missing now.
    while read -r stamp _ extent; do
      if [ "$stamp" = "$tree" ]; then passed="${extent:-unknown}"; fi
    done <"$ROOT/target/check-ok"
  fi
  case "$passed" in
    whole) ;;
    partial)
      die "beim Prüflauf für den Commit $NEW_COMMIT liefen nicht alle Tests, weil ein Programm fehlte. ci/check.sh nennt es; installiere es und starte erst noch einmal: ci/check.sh"
      ;;
    *) die "für den Commit $NEW_COMMIT gibt es keinen grünen Prüflauf. Erst: ci/check.sh" ;;
  esac
  read_build_stamp
  if [ "$BUILT_COMMIT" != "$NEW_COMMIT" ]; then
    die "die hier gebauten Programme (target/release/mimir-build.txt) sind aus dem Commit '$BUILT_COMMIT', nicht aus $NEW_COMMIT. Erst: ci/build-release.sh"
  fi
  DRAFT="$(mktemp -d -- "$ROOT/target/install.XXXXXXXX")"
  stage_built mimir "$BUILT_MIMIR"
  stage_built mimir-hook "$BUILT_HOOK"
  stage_built mimir-third-party-licenses.txt "$BUILT_TEXTS"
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
  IFS=: read -r -a entries <<<"$CALLER_PATH"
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

# --- The commands ----------------------------------------------------------

command_install() {
  local force=() entry
  if [ -z "$FROM" ]; then FROM="$ROOT/target/release"; fi
  case "$FROM" in
    /*) ;;
    *) FROM="$PWD/$FROM" ;;
  esac
  require_checked_commit
  if ! knows_the_words "$DRAFT/mimir"; then
    die "$FROM/mimir startet nicht oder ist zu alt für dieses Skript. Erst: ci/build-release.sh"
  fi
  # The entry goes into the menu with a path that needs quoting.
  case "$BIN" in
    *[[:cntrl:]]* | *'"'* | *\\*) die "der Pfad '$BIN' ist nicht einfach genug (keine Steuerzeichen, kein \" und kein \\)." ;;
  esac
  entry="$DRAFT/$APP_ID.desktop"
  write_desktop_entry "$entry"
  check_descriptions "$entry"
  if [ "$FORCE" = 1 ]; then force=(--force); fi
  # The programs with the sums of the build stamp, not of what lies there
  # now: what is written has to have them.
  change_files "$DRAFT/mimir" install "${force[@]}" --commit "$NEW_COMMIT" \
    --mimir "$DRAFT/mimir" "$BUILT_MIMIR" --hook "$DRAFT/mimir-hook" "$BUILT_HOOK" \
    --entry "$entry" --icon "$ROOT/ci/install/$APP_ID.svg" \
    --about "$ROOT/ci/install/$APP_ID.metainfo.xml" \
    --license "$ROOT/LICENSE" --notice "$ROOT/NOTICE" \
    --third-party "$DRAFT/mimir-third-party-licenses.txt" "$BUILT_TEXTS" || exit $?
  refresh_caches
  warn_about_path
}

command_rollback() {
  local force=()
  if [ "$FORCE" = 1 ]; then force=(--force); fi
  find_program
  change_files "$PROGRAM" rollback "${force[@]}" || exit $?
  refresh_caches
}

# Says so when an installed program holds the path of this home in its
# bytes: then it was built without the mapping of ci/build-release.sh
# (finding S2), and whoever gets a copy of it reads where it was built and
# by whom. The installation is not wrong by that, so this is a note and
# changes nothing about how the comparison ends.
note_builder_places() {
  local file found
  for file in "$BIN/mimir" "$BIN/mimir-hook"; do
    if [ -L "$file" ] || [ ! -f "$file" ]; then continue; fi
    found=0
    grep -qaF -e "$HOME_DIR/" -- "$file" || found=$?
    if [ "$found" = 0 ]; then
      warn "$file enthält den Pfad deines Home-Verzeichnisses ($HOME_DIR). Für dich ist das ohne Folgen; gib diese Datei aber nicht weiter. Ein neuer Lauf von ci/build-release.sh baut sie ohne den Pfad."
    fi
  done
}

command_verify() {
  local status=0
  find_program
  install_files "$PROGRAM" verify || status=$?
  note_builder_places
  if [ "$status" -ne 0 ]; then exit "$status"; fi
}

command_uninstall() {
  local words=()
  if [ "$FORCE" = 1 ]; then words+=(--force); fi
  if [ "$WITH_DATA" = 1 ]; then words+=(--with-data); fi
  find_program
  change_files "$PROGRAM" uninstall "${words[@]}" || exit $?
  refresh_caches
  say "Hast du auf der Seite Hooks etwas eingerichtet, zeigen diese Einträge noch auf $BIN/mimir-hook; docs/INSTALL.md sagt, wie du sie entfernst."
}

case "$COMMAND" in
  install) command_install ;;
  verify) command_verify ;;
  rollback) command_rollback ;;
  uninstall) command_uninstall ;;
esac
