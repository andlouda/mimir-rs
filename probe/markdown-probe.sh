#!/usr/bin/env bash
# Probe 3 (docs/PROBE-RESULTS.md): selecting formatted Markdown in a real window.
#
# Starts a private Xvfb and a private headless labwc, opens the prototype
# (probe/src/bin/markdown.rs) in each with an answer in the style of Claude
# Code and lets it select the code block by dragging (acceptance test 3 from
# docs/SPEC.md). An independent client then reads the clipboard and the
# primary selection, and the bytes are compared with the code between the
# fences of the source. A screenshot of every run is kept in the work directory.
#
# Build first (in probe/):  CARGO_TARGET_DIR=../target cargo build --bin markdown
# Usage:                    probe/markdown-probe.sh [x11|wayland|all] [work-dir]
set -u

. "$(dirname "${BASH_SOURCE[0]}")/headless.sh"
MARKDOWN="${MARKDOWN_PROBE:-$REPO/target/debug/markdown}"
WHICH="${1:-all}"
WORK="${2:-$REPO/target/probe3}"

[ -x "$MARKDOWN" ] || { echo "missing $MARKDOWN; build it first" >&2; exit 2; }
case "$WHICH" in x11 | wayland | all) ;; *) sed -n '2,12p' "${BASH_SOURCE[0]}"; exit 2 ;; esac

fixtures() {
  : >"$W/markdown.log"
  cat >"$W/answer.md" <<'EOF'
# Zeichenverlust im Parser behoben

Der Fehler lag in `advance`: Die Funktion meldete **alle** Bytes als
*verbraucht*, auch die, die sie nicht ausgegeben hatte. Einzelheiten stehen in
der [Dokumentation](https://example.org/vte). Dieser Absatz ist absichtlich so
lang, dass er im Fenster mehrfach umbricht, ohne dass die Kopie davon etwas merkt.

```rust
/// Feeds program output into the grid.
pub fn feed(&mut self, bytes: &[u8]) {
    if self.partial.is_empty() {
        let complete = len_without_partial_character(bytes);

        self.parser.advance(&mut self.term, &bytes[..complete]);
	self.partial.extend_from_slice(&bytes[complete..]); // tab-indented on purpose
    } else {
        let message = "a line that is longer than the panel is wide, so that it wraps inside the code block: äöü ✓ →";
    }
}
```

Nächste Schritte:

1. Tests laufen lassen
2. Committen

| Datei | Zeilen |
|-------|--------|
| `terminal.rs` | 190 |
EOF
  # The code between the fences, cut out without any Markdown parser.
  "$PY" -I -c 'import sys
source = open(sys.argv[1], encoding="utf-8").read()
start = source.index("```rust\n") + len("```rust\n")
end = source.index("\n```\n", start)
open(sys.argv[2], "w", encoding="utf-8", newline="").write(source[start:end])' "$W/answer.md" "$W/code.txt"
}

screenshot() { # <png path>
  if [ "$KIND" = x11 ]; then
    run scrot -o "$1" 2>>"$W/helper.log"
  else
    run grim "$1" 2>>"$W/helper.log"
  fi
}

series() {
  local pid i type="$TEXT_TYPE" status started
  [ "$KIND" = x11 ] && type=UTF8_STRING
  fixtures
  local -a options=(--file "$W/answer.md" --script code --ready-file "$W/ready"
    --stop-file "$W/stop" --hold-ms 60000)
  # GPUI's Wayland backend needs the serial of a key press to set a selection.
  [ "$KIND" = wayland ] && options+=(--wait-key)
  started="$(grep -c 'script starts' "$W/markdown.log")"
  run timeout 90 "$MARKDOWN" "${options[@]}" 2>>"$W/markdown.log" &
  pid=$!
  if [ "$KIND" = wayland ]; then
    # Press a key until the window has taken one; it may not be up yet.
    for i in $(seq 60); do
      [ "$(grep -c 'script starts' "$W/markdown.log")" -gt "$started" ] && break
      helper wl-key --count 1 --settle-ms 200
      sleep 0.3
    done
  fi
  if ! wait_file "$W/ready" 40; then
    record FAIL "test 3: code block" "the prototype did not finish the script; see $W/markdown.log"
    screenshot "$W/stuck.png"
    touch "$W/stop"
    wait "$pid"
    return
  fi
  status="$(cat "$W/ready")"
  helper "$PASTE" --type "$type" --out "$W/clipboard.out"
  compare "test 3: code block, clipboard" "$W/code.txt" "$W/clipboard.out" "$status"
  helper "$PASTE" --selection primary --type "$type" --out "$W/primary.out"
  compare "test 3: code block, primary" "$W/code.txt" "$W/primary.out" ""
  screenshot "$W/answer.png"
  touch "$W/stop"
  wait "$pid"
}

if [ "$WHICH" = x11 ] || [ "$WHICH" = all ]; then
  W="$WORK/x11"
  prepare_work_dir
  start_x11 && series
  stop_server
fi
if [ "$WHICH" = wayland ] || [ "$WHICH" = all ]; then
  W="$WORK/wayland"
  prepare_work_dir
  start_wayland && series
  stop_server
fi

echo
echo "backends: $(grep -h -o 'backend=.*' "$WORK"/*/markdown.log 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ';')"
echo "${#RESULTS[@]} lines, $FAILS failed; logs and screenshots in $WORK"
[ "$FAILS" = 0 ]
