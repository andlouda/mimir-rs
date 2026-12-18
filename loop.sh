#!/usr/bin/env bash
# Runs Claude Code in fresh sessions against docs/LOOP-PROMPT.md until it
# asks a question, reports completion, fails, or the iteration limit is hit.
#
# Usage:  ./loop.sh [max_iterations]      (default 20)
# Stop:   Ctrl+C, or create a file named STOP in this directory.

set -u
cd "$(dirname "$0")"

MAX="${1:-20}"
LOG_DIR="loop-logs"
mkdir -p "$LOG_DIR"

if [ ! -d .git ]; then
  echo "Kein Git-Repository. Erst 'git init' und einen ersten Commit anlegen." >&2
  exit 1
fi

for i in $(seq 1 "$MAX"); do
  if [ -e STOP ]; then
    echo "STOP-Datei gefunden, Schleife beendet."
    exit 0
  fi

  log="$LOG_DIR/$(date +%Y%m%d-%H%M%S)-run$i.log"
  echo "=== Durchlauf $i von $MAX  ->  $log"

  claude -p "$(cat docs/LOOP-PROMPT.md)" \
    --permission-mode auto \
    --permission-prompts none \
    2>&1 | tee "$log"
  code="${PIPESTATUS[0]}"

  if [ "$code" -ne 0 ]; then
    echo "Claude Code endete mit Code $code. Schleife beendet." >&2
    exit "$code"
  fi

  status="$(grep -E '^LOOP: (WEITER|FRAGE|FERTIG)' "$log" | tail -n 1)"
  case "$status" in
    "LOOP: WEITER"*) ;;
    "LOOP: FRAGE"*)
      echo "Claude braucht eine Antwort. Siehe docs/BLOCKED.md und docs/PROGRESS.md."
      exit 0 ;;
    "LOOP: FERTIG"*)
      echo "Alle Meilensteine erledigt."
      exit 0 ;;
    *)
      echo "Keine Statuszeile gefunden. Schleife zur Sicherheit beendet." >&2
      exit 1 ;;
  esac

  if [ -n "$(git status --porcelain)" ]; then
    echo "Hinweis: Es liegen uncommittete Aenderungen vor; der naechste Durchlauf raeumt sie auf."
  fi
done

echo "Grenze von $MAX Durchlaeufen erreicht."
