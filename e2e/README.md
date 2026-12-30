# e2e: Eingabe für die Gesamt-App-Tests

`input-helper.py` schickt echte Maus- und Tastatureingaben an einen eigenen Testserver: an einen Xvfb über die Erweiterung XTEST, an ein labwc ohne Bildschirm über einen virtuellen Zeiger und eine virtuelle Tastatur. Es ersetzt `xdotool` und `wtype`, die auf dem Entwicklungsrechner fehlen, und braucht nur Python 3.11 ohne Zusatzpakete. Die Server startet `probe/headless.sh`.

## Sicherheitsregel

Die Sitzung des Nutzers (`:0`, `wayland-0` unter `/run/user`) darf nie künstliche Eingaben bekommen.

- `DISPLAY=:0` und jeder Wayland-Socket unter `/run/user` werden immer abgelehnt, auch mit Schalter.
- X-Displays unter `:90` und Wayland-Sockets außerhalb von `target/` und `/tmp` werden abgelehnt, solange `--i-know-this-is-a-test-server` fehlt.
- Bei Wayland entscheidet der Ort des Sockets, nicht sein Name: Auch ein eigenes labwc nennt seinen Socket `wayland-0`.
- Immer mit leerer Umgebung aufrufen, wie es `run` aus `probe/headless.sh` tut. Ablehnung endet mit Status 4 und einer Zeile Begründung.

## Aufruf

```sh
. probe/headless.sh        # danach W setzen, prepare_work_dir, start_x11 oder start_wayland
input() { run timeout 60 "$PY" -I "$REPO/e2e/input-helper.py" "$@" 2>>"$W/helper.log"; }
```

| Befehl | Zweck |
| --- | --- |
| `x-pointer SCHRITTE` | Zeiger unter X11 |
| `x-key SCHRITTE` | Tasten unter X11, nach der Tastaturbelegung des Servers |
| `x-window TEXT [--wait-ms MS]` | Lage und Größe des Fensters, dessen `WM_CLASS` oder Titel `TEXT` enthält, als JSON |
| `wl-pointer SCHRITTE` | Zeiger unter Wayland |
| `wl-key SCHRITTE` | Tasten unter Wayland, mit eigener Tastaturbelegung (US, dazu jedes Zeichen des Skripts) |

Zeigerschritte:

- `move X,Y [--steps N] [--step-ms MS]`: absolute Bildschirmposition. Mit `--steps` wird der Weg von der vorigen Position in N Bewegungen zerlegt; ein Ziehen besteht aus vielen kleinen Bewegungen.
- `press B`, `release B`, `click B`: 1 links, 2 Mitte, 3 rechts, 8 zurück, 9 vor. 4, 5, 6, 7 sind das Rad nach oben, unten, links, rechts: `press` und `click` drehen eine Raste, `release` tut nichts.
- `wait MS`

Tastenschritte:

- `chord ctrl+shift+v`: Taste mit Umschalttasten (`shift`, `ctrl`, `alt`, `super`).
- `key Return`: eine Taste. Ein Zeichen oder ein Name: `Return`, `Escape`, `Tab`, `BackSpace`, `Delete`, `Insert`, `Home`, `End`, `Page_Up`, `Page_Down`, `Left`, `Right`, `Up`, `Down`, `F1` bis `F12`, `space`.
- `type "text"`: jedes Zeichen als Tastendruck; ein Zeilenumbruch ist `Return`.
- `wait MS`

Schalter (vor, zwischen oder nach den Schritten): `--settle-ms MS` wartet nach dem Skript; `--press-ms MS` und `--gap-ms MS` regeln das Tempo; `--hold shift` hält Umschalttasten während eines Zeigerskripts; `--bind-ms MS` (Wayland, Standard 400) wartet vor dem ersten Ereignis, bis die Programme das neue Gerät kennen; `--extent BxH` (Wayland) gibt die Bildschirmgröße vor.

```sh
input x-window Mimir --wait-ms 20000
input x-pointer move 100,200 press 1 move 100,300 --steps 20 --step-ms 10 release 1
input x-key chord ctrl+shift+v
input wl-pointer move 100,200 press 1 move 100,300 --steps 20 release 1 --settle-ms 200
input wl-key type "echo hallo" key Return
```

Status: 0 erledigt, 2 Aufruf- oder Protokollfehler, 3 nicht vorhanden (kein solches Fenster, dem Server fehlt die Erweiterung, Zeichen nicht auf der Tastatur), 4 Ziel abgelehnt, 5 Zeit abgelaufen. Bei Erfolg schreibt nur `x-window` etwas aus.

## Grenzen

- Der Zeiger bleibt auf dem Bildschirm: X11 und labwc setzen eine Position außerhalb auf den Rand. Über den Fensterrand hinaus ziehen geht nur, wenn das Fenster kleiner als der Bildschirm ist.
- X11: `x-key` findet nur Zeichen, die in der Belegung des Servers ohne oder mit Shift liegen (bei Xvfb: US). Fehlt eines, bricht der Befehl vor dem ersten Tastendruck ab.
- X11: Ohne Fenstermanager gehen Tasten an das Fenster unter dem Zeiger. Zuerst den Zeiger ins Fenster bewegen.
- X11: Was ein Skript gedrückt lässt, bleibt im Server gedrückt. Unter Wayland endet das Gerät mit dem Aufruf; ein Skript, das eine Maustaste gedrückt lässt, ist dort ein Fehler.
- Wayland: Die Position des Zeigers ist nicht abfragbar; die erste Bewegung eines Aufrufs kann nicht zerlegt werden. Die Lage eines Fensters lässt sich nicht erfragen (`x-window` gibt es nur für X11).
- Wayland: Tastenkürzel, die labwc selbst belegt (etwa Alt+F4, Alt+Tab), kommen nicht im Programm an.

## Hooks über SSH von Ende zu Ende: `ssh-hooks.sh`

```sh
ci/build-test-program.sh   # das Programm mit Testmodus, nach target/test-mode
e2e/ssh-hooks.sh [x11|wayland|all] [Arbeitsverzeichnis]   # MIMIR=<Programm> überschreibt den Pfad
```

Startet je Lauf einen Wegwerf-`sshd` dieses Nutzers auf 127.0.0.1 und einem freien Port (Schlüssel mit `ssh-keygen` im Arbeitsverzeichnis, eigene Prozessgruppe, nach zehn Minuten in jedem Fall beendet) als "Agenten-VM", deren Home ein Verzeichnis des Tests ist. Das Programm verbindet sich mit `--test-ssh-config` (nur die Konfiguration des Tests: eigene Known-Hosts, eigener Schlüssel, kein Agent; `~/.ssh` wird weder gelesen noch geschrieben) und eigenem HOME und XDG. Ablauf: Profil mit Hooks aus, Angebot im Pane, Plan auf der Seite Hooks, "Ja, genau so schreiben" mit echten Tasten (Tab bis zur Bestätigung, Enter), ein neues Pane, darin ein nachgestelltes Claude Code (`sh ~/bin/claude`), das aus einem FIFO Auslöser liest und genau die Hook-Befehle aus `~/.claude/settings.json` des Hosts so ausführt wie Claude Code (`sh -c`, JSON auf der Eingabe); nach jedem Ereignis müssen Sidebar, Übersicht und Agent-Panel übereinstimmen (Testanfragen `panes_shown` und `agents_shown`). Zuletzt Entfernen über die Seite Hooks; die Datei auf dem Host und Mimirs Einstellungsdateien müssen Byte für Byte sein wie vorher.

Zwei Läufe je Anzeige: ohne tmux auf Deutsch, mit tmux auf Englisch. Bildschirmfotos mit 1200x800 und 640x800 Pixeln liegen im Verzeichnis des Laufs (`offer-*`, `plan-*`, `hooks-page-*`, `overview-agents-*`). Die Läufe liegen unter dem kurzen Verweis `target/esh` auf das Arbeitsverzeichnis (Standard `target/e2e-ssh-hooks`), weil Unix-Sockets nur kurze Pfade fassen; ein Repository an einem längeren Pfad als dem des Entwicklungsrechners (24 Zeichen) meldet das als Fehler, statt zu laufen.

## Gesamttests

### Ziehen in der Sidebar: `sidebar-folders.sh`

Prüft, ob sich Panes in der Sidebar mit der Maus in Ordner verteilen lassen (`docs/SPEC.md`, "Sidebar", "Ordner", "Ziehen"). Ein Lauf je Anzeigeserver (X11, Wayland), mit `persistence: tmux`, zwei lokale Panes, kein SSH.

```sh
ci/build-test-program.sh   # das Programm mit Testmodus, nach target/test-mode
e2e/sidebar-folders.sh [x11|wayland|all] [Arbeitsordner, Standard target/e2e-sidebar-folders]
```

Ablauf: zweites Pane mit Strg+Shift+D; Ordner "proj" über das Menü der Zeile von Pane 1 (Rechtsklick, "In einen neuen Ordner", Name, Enter); Pane 2 in 24 kleinen Schritten auf die Kopfzeile des Ordners ziehen (Bild `drag-into.png` mitten im Ziehen, bei gedrückter Taste); wieder heraus auf die Zeile dieses Rechners (`drag-out.png`); ein Ziehen, das auf den Panes endet, ändert nichts; nach einem Neustart sind beide Panes wieder im Ordner; zuletzt ein Neustart in einem niedrigen Fenster (1000x300) mit sechs Panes mehr: Das Rad blättert die Liste, und das letzte Pane, am oberen Rand der Liste gehalten, blättert sie von selbst bis zum Ordner und kommt hinein (`drag-edge-scroll.png`). Wohin gezogen wird, sagt die Testschnittstelle mit `{"type":"sidebar_rows"}`: jede gezeichnete Zeile mit Art (`folder`, `pane`, `host`, ...), Pane-Nummer, Ordner-ID und Lage im Fenster, dazu jedes Pane mit seinem Ordner. Das Fenster steht bei 0,0, Fensterpixel sind also Bildschirmpixel.

### Abnahmetests: `run.sh`, `ssh-accept.sh`, zusammen über `ci/e2e.sh`

```sh
cargo build --locked --offline -p mimir-ui --bin mimir
ci/e2e.sh [x11|wayland|all]        # beide Skripte; hinterlässt bei Erfolg target/e2e-ok
```

`e2e/acceptance.py` fährt die Abnahmetests aus `docs/SPEC.md` ("Terminal und Copy/Paste") gegen das laufende Programm: lokal (`run.sh`) die Tests 1, 2, 5 und 6, in einem Pane auf einem Wegwerf-SSH-Host (`ssh-accept.sh`) dazu den Upload aus Test 4. Jeweils unter X11 und Wayland, mit und ohne tmux.

- **Test 6** (`!243` anklicken): Die Shell des Panes legt selbst ein Git-Verzeichnis mit einem GitLab-Remote an (`gitlab.example.org`, wird nie kontaktiert), gibt `see !243 here` aus, und der Test klickt mit echtem Zeiger und gehaltenem Strg darauf. Was den Browser öffnen würde, ist ein Stellvertreter, den der Lauf dem Programm nennt (`--test-link-opener <Lauf>/bin/opener`; nicht über `PATH`, denn seine Helfer nimmt Mimir zuerst dort, wo nur der Verwalter schreibt): Er öffnet nichts und schreibt seine Worte nach `<Lauf>/opened`. Bestanden ist, wenn dort genau die Adresse des Merge Requests steht und sonst nichts. Der Klick wird wiederholt, bis etwas geöffnet wurde (Mimir fragt das Remote erst, wenn Strg gedrückt wird), nie nach einer festen Wartezeit.
- **"Nichts lief vor Enter"** (Tests 4 und 5) ist über die Reihenfolge belegt, nicht über eine Wartezeit: Hinter das Eingefügte tippt der Test ein Zeichen und wartet, bis die Shell es zeigt. Die Shell verarbeitet ihre Eingabe der Reihe nach; wäre ein eingefügter Zeilenumbruch ein Enter gewesen, wäre der Befehl bis dahin gelaufen.
- **SKIP** bleiben Test 3 (Codeblock) und "der Agent hängt das Bild an" aus Test 4, mit Grund in der Ausgabe. Mit `MIMIR_REQUIRE_ALL=1` lässt ein SKIP den Lauf scheitern (`--require-all`).
- **Nicht in `ci/check.sh`:** Der Lauf braucht Xvfb, labwc und deren Werkzeuge, ein schon gebautes Programm und auf dem Pi rund eine Viertelstunde Software-Rendering mit echten Zeigerbewegungen. Er gehört vor ein Release und nach Änderungen an Fenster, Zwischenablage oder Terminal-Element.
