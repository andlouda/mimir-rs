# Aufteilung der Seiten

Entwurf zu Block U1 (27. Dezember 2026). Anlass, in den Worten des Eigentümers: "wenn ich mir die Settings os anschaue, dann blick ich shcon nicht mehr durch [...] es fuellt auch noch den kompletten bildschirm. Man sollte da schon mehrere 'Stufen' der responsivness haben oder dynamisch anpassen halt". Verbindlich ist `docs/SPEC.md`, "Seiten statt Dialoge"; hier stehen Maße, Skizzen und Gebrauch. Der Code ist `crates/mimir-ui/src/page_layout.rs`, das Aussehen der Teile (Kopfzeile, Knopf, Taste) bleibt in `page.rs`.

## Leitgedanke

Eine Seite ist gebaut wie ein Pane und wird gelesen wie eine Handbuchseite: Der Inhalt beginnt immer an derselben linken Kante, Abstände sagen, was zusammengehört, und rechts steht, wo man ist. Keine Karten, keine Flächen, keine neuen Farben: Mit Software-Rendering kostet jede gemalte Fläche Zeit bei jedem Tastendruck.

Die Liste der Abschnitte steht **rechts** vom Inhalt, nicht links. Links steht schon die Sidebar; zwei Listen nebeneinander läsen sich als eine. Außerdem springt der Inhalt so bei keiner Stufe zur Seite.

## Maße

Alle Maße gelten bei Schriftgröße 14 und wachsen mit der Schrift.

| Abstand | Pixel | Wo |
| --- | --- | --- |
| `LINE_GAP` | 4 | zwischen den Zeilen eines Eintrags |
| `PARAGRAPH_GAP` | 8 | zwischen Absätzen zur selben Sache |
| `ENTRY_GAP` | 16 | zwischen zwei Einträgen einer Liste |
| `SECTION_GAP` | 32 | über dem Namen eines Abschnitts |

| Breite | Pixel | Bedeutung |
| --- | --- | --- |
| `READING_WIDTH` | 544 | längste Zeile Fließtext, etwa 75 Zeichen |
| `CONTENT_WIDTH` | 680 | Inhalt einer Seite aus Text und Schaltern, 80 Zellen |
| `MAIN_MAX_WIDTH` | 1122 | Inhalt einer Seite, die eine Tabelle ist, 132 Zellen |
| `SECTIONS_WIDTH` | 221 | Liste der Abschnitte |
| `RAIL_WIDTH` | 357 | Randspalte mit den Erklärungen |

| Stufe | ab Breite der Seite | Was nebeneinander steht |
| --- | --- | --- |
| schmal | 0 | nichts: Wert unter dem Namen, Leiste mit dem Abschnitt |
| mittel | 560 | Name und Wert; Leiste mit dem Abschnitt |
| breit | 940 | dazu die Liste der Abschnitte |
| sehr breit | 1314 | dazu die Randspalte |

Name eines Abschnitts: DejaVu Sans 17 (die eine Überschriftengröße des Programms) in der Farbe von Text, mit Linie bis zum Rand. Fließtext: DejaVu Sans 14 auf 21. Namen, Pfade, Werte: DejaVu Sans Mono 14 auf 18.

## Skizzen

Schmal (unter 560):

```text
+--------------------------------+
| KI        [Zurück zu den Panes] |
| Was ein Client…  2 von 12 [Voriger] [Nächster]
+--------------------------------+
| Was ein Client darf ---------- |
| An: Lesen. Aus: Schreiben, …   |
|                                |
| list_panes                     |
| Stufe 1: Lesen                 |
| Nennt die offenen Panes …      |
|                                |
| read_pane                      |
| Stufe 1: Lesen                 |
| Liest, was ein Pane zeigt …    |
+--------------------------------+
```

Mittel (ab 560):

```text
+------------------------------------------------------+
| KI                              [Zurück zu den Panes] |
| Was ein Client darf      2 von 12  [Voriger] [Nächster]  |
+------------------------------------------------------+
| Was ein Client darf --------------------------------- |
| list_panes       Nennt die offenen Panes mit Name,    |
| Stufe 1: Lesen   Host und Verzeichnis.                |
|                                                       |
| read_pane        Liest, was ein Pane zeigt.           |
| Stufe 1: Lesen                                        |
+------------------------------------------------------+
```

Breit (ab 940):

```text
+---------------------------------------------------------------------+
| KI                                             [Zurück zu den Panes] |
+------------------------------------------------+--------------------+
| Was ein Client darf -------------------------- |   Zugang           |
| list_panes       Nennt die offenen Panes …     | | Was ein Client   |
| Stufe 1: Lesen                                 | | darf             |
|                                                |   Was immer gilt   |
| read_pane        Liest, was ein Pane zeigt.    |   Erlaubnisse      |
| Stufe 1: Lesen                                 |   [Strg] [Bild ab] |
+------------------------------------------------+--------------------+
  Inhalt, höchstens 712                            Abschnitte
```

Sehr breit (ab 1314); was das Fenster darüber hinaus hat, bleibt rechts leer:

```text
+------------------------------------------------------------------------------+
| Einstellungen           Schriftgröße [12] [14] [16] [18] [20]  [Zurück …]     |
+----------------------------------+--------------+-------------------+--------+
| Diese Installation ------------- |   Kürzel     | Schriftgröße      |        |
| Fenster gezeichnet  in Software  | | Diese      | Eine Größe für …  |        |
| Einstellungsdatei   /home/…      | | Installat. |                   |        |
|                                  |   Was Mimir  | Was Mimir nicht   |        |
| Was Mimir ablegt --------------- |   ablegt     | tut               |        |
+----------------------------------+--------------+-------------------+--------+
  Inhalt                             Abschnitte     Randspalte
```

## Wie eine Seite ihre Abschnitte nennt

1. Die Seite hält ein `PageLayout` (mit dem `ScrollHandle` ihres Hauptteils) und implementiert `LaidOut`.
2. Beim Zeichnen: `layout.step(window)` gibt die Stufe, `layout.begin()` vergisst die Abschnitte des letzten Bildes.
3. Vor dem ersten Block eines Abschnitts: `layout.section(Name, Nummer des Blocks)`. Die Blöcke sind die einzigen Kinder von `main_part`, weil der `ScrollHandle` sie zählt.
4. `body` stellt den Hauptteil und das, was die Stufe daneben erlaubt, nebeneinander: `section_list`, dann die Randspalte. Wo die Liste fehlt, steht `section_bar` unter der Kopfzeile.
5. `with_keys` und `keys(Kontext)` geben der Seite Strg+Bild ab, Strg+Bild auf und F1.
6. `layout.measure(step, cx)` ist das letzte Kind der Seite. Es malt nichts und misst die Breite der Seite. Gemerkt wird, was *neben* der Seite steht; das bleibt gleich, wenn das Fenster seine Größe ändert, und die Stufe stimmt dann schon im ersten Bild. Nur wenn Sidebar oder Panel auf- oder zugehen und die Stufe wechselt, wird einmal nachgezeichnet.

Listen sind `entries()` aus `entry(Name, Beschreibung)`. Lange Erklärungen gehen durch `explained`.

**Was hinter "Mehr" darf, entscheidet, wer den Text schreibt,** nicht eine Regel über Sätze: In den Sprachdateien stehen die Teile, die weggelegt werden können, zwischen zwei Zeichen `‖` (am Ende des Textes genügt eins). Alles andere steht immer da. Nie dazwischen gehört ein Satz, der sagt, was eine Wahl nicht gibt oder auslöst, was lesbar liegt, wer etwas ändern könnte oder was mit dem Löschen einer Datei endet. Beide Sprachen legen dieselben Teile weg (`tests/page_layout.rs`). Ebenso nie dahinter: eine Grenze, ein Risiko, eine Folge, was ein KI-Client kann oder nicht kann, was verloren geht. Bei einer Beschreibung dessen, was Mimir ablegt, nennt der Teil, der immer dasteht, jede Datei und jede Art von Angabe; weglegen darf man nur Einzelheiten dazu. Was weggelegt ist, steht wörtlich in der Liste `READ_AND_ACCEPTED` desselben Tests: Ein neuer oder geänderter Teil scheitert dort, bis ihn jemand gelesen und mit Absicht eingetragen hat.

**Die Tastatur geht mit.** Wer zu einem Abschnitt springt, nimmt sie mit zur Seite als Ganzes: Enter drückt nichts, was außer Sicht geraten ist, und Tab führt zur ersten Bedienung des Abschnitts (`landing_stop`).

## Stand

| Seite | Rahmen und Stufen | Liste der Abschnitte |
| --- | --- | --- |
| KI, Einstellungen | ja | ja |
| Übersicht, Protokoll, Aufzeichnung, bekannte Hosts | ja | keine: jede ist eine Tabelle |
| Tresor, Hooks, SSH | ja | die Leiste mit dem Abschnitt, bei jeder Breite: Ihre Hauptteile sind Tabellen von 132 Zellen, neben denen erst weit über 1314 Pixel Platz für eine Liste wäre |

Einen eigenen Sitzungs-Browser gibt es noch nicht; er nimmt diesen Baustein, wenn er gebaut wird. Was Mimir an Dateien ablegt, ist ein Abschnitt der Seite "Einstellungen". Die Inbox und das Agent-Panel sind Leisten und keine Seiten.
