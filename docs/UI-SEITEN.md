# Aufteilung der Seiten

Entwurf zu Block U1 (27. Dezember 2026). Anlass, in den Worten des Eigentümers: "wenn ich mir die Settings os anschaue, dann blick ich shcon nicht mehr durch [...] es fuellt auch noch den kompletten bildschirm. Man sollte da schon mehrere 'Stufen' der responsivness haben oder dynamisch anpassen halt". Verbindlich ist `docs/SPEC.md`, "Seiten statt Dialoge"; hier stehen Maße, Skizzen und Gebrauch. Der Code ist `crates/mimir-ui/src/page_layout.rs`, das Aussehen der Teile (Kopfzeile, Knopf, Taste) bleibt in `page.rs`.

## Leitgedanke

Eine Seite ist gebaut wie ein Pane und wird gelesen wie eine Handbuchseite: Der Inhalt beginnt immer an derselben linken Kante, Abstände sagen, was zusammengehört, und rechts steht, wo man ist. Keine Karten, keine Flächen, keine neuen Farben: Mit Software-Rendering kostet jede gemalte Fläche Zeit bei jedem Tastendruck.

Seit dem 30. Dezember 2026 (Wort des Eigentümers: "die Sektionen und das Layout muss auch klar erkennbar sein") trägt eine Seite ihren Aufbau mit drei Linien und ihren Zustand mit Zeichen; siehe "Die Teile einer Seite". Rechts steht seitdem nicht nur, wo man ist, sondern auch, wie jeder Abschnitt steht.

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
| `SECTIONS_WIDTH` | 221 | Liste der Abschnitte, mindestens (26 Zellen) |
| `SECTIONS_MAX_WIDTH` | 340 | Liste der Abschnitte, höchstens (40 Zellen) |
| `RAIL_WIDTH` | 357 | Randspalte mit den Erklärungen (42 Zellen, fest) |
| `MAIN_LEAST` | 680 | so breit ist der Inhalt neben einer Spalte mindestens |

Das eine Maß der Abstände steht mit Namen im Thema (`crates/mimir-ui/src/theme/space.rs`); die vier Abstände oben sind Stufen davon.

| Stufe | Pixel | Trennt |
| --- | --- | --- |
| `SPACE_TIGHT` | 4 | was zusammengehört: die Zeilen eines Eintrags, ein Zeichen und sein Wort |
| `SPACE_NEAR` | 8 | zwei Absätze; zwei Bedienungen; eine Bedienung und ihren Text |
| `SPACE_ROOMY` | 12 | den Rahmen eines Knopfes und seine Worte |
| `SPACE_APART` | 16 | zwei Einträge einer Liste; den Inhalt und den Rand der Seite |
| `SPACE_WIDE` | 32 | zwei Abschnitte |

| Bedienung | Pixel | Bedeutung |
| --- | --- | --- |
| `HIT_MIN` | 24 | so hoch ist alles, was man anklickt, mindestens (eine Zeile) |
| `BUTTON_PAD` | 12 | links und rechts zwischen Rahmen und Worten eines Knopfes |
| `CONTROL_GAP` | 8 | zwischen zwei Bedienungen, nebeneinander oder untereinander |
| `CONTROL_CLEAR` | 8 | zwischen einer Reihe von Bedienungen und Text oder Linie darüber und darunter |

| Stufe | ab Breite der Seite | Was nebeneinander steht |
| --- | --- | --- |
| schmal | 0 | nichts: Wert unter dem Namen, Leiste mit dem Abschnitt |
| mittel | 560 | Name und Wert; Leiste mit dem Abschnitt |
| breit | 940 | dazu die Liste der Abschnitte |
| sehr breit | 1314 | dazu die Randspalte |

Name der Seite in der Kopfzeile: DejaVu Sans Mono 14, fett. Name eines Abschnitts: DejaVu Sans 17 (die eine Überschriftengröße des Programms), fett, in der Farbe von Text, unter der hellen Linie. Name einer Gruppe: DejaVu Sans Mono 14 in der Farbe von Text, auf einer Haarlinie. Spaltenkopf: DejaVu Sans Mono 12, blass, auf einer Haarlinie. Fließtext: DejaVu Sans 14 auf 21. Namen, Pfade, Werte: DejaVu Sans Mono 14 auf 18.

## Die Teile einer Seite

Unter der Kopfzeile baut jede Seite aus denselben Teilen (`crates/mimir-ui/src/page_parts.rs`); `page::section` ruft den Kopf von dort, sodass keine Seite einen anderen haben kann.

| Teil | Funktion | Was es ist |
| --- | --- | --- |
| Kopf der Seite | `page::band`, `page::band_title` | Name der Seite (fett) und ihre Aktionen; eine Zeile, wo sie passt |
| Kopf eines Abschnitts | `section_head(Name, Stand)` | helle Linie im Raum darüber, Name, rechts der Stand |
| Zweck | `purpose(Text)` | ein Satz unter dem Kopf: wofür der Abschnitt da ist |
| Was gerade gilt | `lead(Text)` | ein Satz, hell wie gelesener Text |
| Gruppe | `group(Name)` | Name einer Gruppe von Zeilen, auf einer Haarlinie |
| Spaltenköpfe | `names()` | Zeile der Spaltennamen einer Tabelle, auf einer Haarlinie |
| Zeile | `row(Name, Wert)`, `ledger(Zeile)` | Name und Wert, mit Haarlinie darunter |
| Zeichen | `mark(Stand)`, `standing(Stand, Worte)`, `marked(Stand, Wert)` | das Zeichen in seiner Zelle; Zeichen mit Worten; Wert hinter der Zelle |
| Hilfe | `help(Text)` | ein erklärender Satz in Lesebreite |
| Tag | `day(Name)` | Tag über den Einträgen eines Protokolls, auf feiner Linie |
| Legende | `legend(Zeichen)` | was die gezeigten Zeichen bedeuten, unter der Liste der Abschnitte |
| Bedienungen | `controls()` | Knöpfe einer Wahl nebeneinander: 8 Pixel zwischen ihnen, 8 darüber und darunter |

Drei Linien, drei Bedeutungen:

| Linie | Bedeutet |
| --- | --- |
| helle Linie (`HEAD_RULE`) über die Breite des Inhalts | ein Abschnitt beginnt |
| Haarlinie unter einer Zeile von Namen | eine Tabelle beginnt: Das sind ihre Zeilen |
| Haarlinie unter einer Zeile | eine Zeile aus Name und Wert endet |

Die helle Linie wird 4 Pixel über dem Kopf gemalt und nimmt keinen Platz; der Kopf bleibt eine Zeile hoch mit 32 Pixeln darüber. Der erste Abschnitt einer Seite hat 16 Pixel über sich (`FIRST_SECTION_GAP`), damit seine Linie frei von der Linie unter der Kopfzeile steht.

Fünf Zeichen (`page_parts::Status`). Die beiden Balken werden gezeichnet (6 mal 12 Pixel bei Schriftgröße 14; der gefüllte aus drei Strichen von 2 Pixeln, damit kein gemaltes Rechteck breiter ist als zwei Pixel; der hohle als Rahmen derselben Größe), die anderen kommen aus der Terminal-Schrift:

| Zeichen | Stand | Farbe |
| --- | --- | --- |
| ▮ | an oder vorhanden | Text |
| ▯ | aus | gedämpft |
| – | nicht da oder nicht bekannt | Text |
| ▲ | ansehen: so gewählt oder so vorgefunden, und weiter oder anders als der sichere Zustand | Text, Worte fett |
| ✕ | fehlgeschlagen oder abgelehnt | Rot (die Lampe) |

Balken, weil Scheiben die Zeichen der Agenten sind (○ arbeitet, ● wartet) und ein gezeichnetes Quadrat eine Bedienung ist (Filter im Protokoll). Balken, Strich, Dreieck und Kreuz unterscheiden sich im Umriss; die Liste liest sich ohne Farbe. Bernstein bleibt "ein Agent wartet"; "ansehen" ist Form und Gewicht, keine dritte Lampe.

Regeln für Zeichen:

1. Ein Zeichen kommt zu den Worten hinzu und ersetzt keines. Die Worte behalten die Helligkeit, die die Seite ihnen gab.
2. Kein Zeichen wird geraten. Die Seite gibt einem Abschnitt nur dann einen Stand, wenn sie die Tatsache hält (`PageLayout::section_marked`).
3. Die Liste der Abschnitte ist die Tafel der Seite: vor jedem Namen das Zeichen, darunter die Legende. Sie nennt immer die vier Zeichen eines Zustands, weil eines auch nur in einer Zeile stehen kann, und das Kreuz, wo etwas fehlgeschlagen ist. In der Leiste steht das Zeichen des gelesenen Abschnitts und in einer eigenen Zeile dieselbe Legende (`legend_line`).
4. Im Kopf eines Abschnitts steht "nicht da" oder "ansehen" nie als bloßes Zeichen: Dahinter steht, was abweicht oder wohin zu sehen ist, sonst das Wort der Legende (`head_standing`). "An" und "aus" dürfen allein stehen; ein Zeichen ohne Worte endet an der rechten Kante.

Stand der Seite "Einstellungen": Zeichen tragen "Vorlage" (an, wenn eine gewählt ist; aus, wenn keine; "weicht ab", wo etwas von der gewählten abweicht; welche gewählt ist, sagt die Zeile darunter), "Worin Panes laufen" (in einer Box; ansehen ohne Box, wenn keine gemacht wird oder ein offenes Pane keine hat), "Installiertes Programm" (ist das installierte und jede Datei passt; ansehen bei Abweichung; nicht da ohne Installation) und "Womit dieser Lauf gestartet wurde" (ansehen, wo eine Zeile warnt). Die übrigen Abschnitte sind Listen und Beschreibungen ohne Zustand.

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

Sehr breit (ab 1314). Die Spalten stehen am rechten Rand; was das Fenster über Inhalt und Spalten hinaus hat, bleibt als Raum dazwischen:

```text
+------------------------------------------------------------------------------+
| Einstellungen           Schriftgröße [12] [14] [16] [18] [20]  [Zurück …]     |
+----------------------------------+--------+--------------+-------------------+
| Diese Installation ------------- |        |   Kürzel     | Schriftgröße      |
| Fenster gezeichnet  in Software  |        | | Diese      | Eine Größe für …  |
| Einstellungsdatei   /home/…      |        | | Installat. |                   |
|                                  |        |   Was Mimir  | Was Mimir nicht   |
| Was Mimir ablegt --------------- |        |   ablegt     | tut               |
+----------------------------------+--------+--------------+-------------------+
  Inhalt, höchstens sein Maß         Raum     Abschnitte     Randspalte
```

## Die Spalten einer Seite

Eine Regel für jede Seite, an einer Stelle (`crates/mimir-ui/src/page_layout/columns.rs`):

1. **Die Spalten rechts stehen am rechten Rand der Seite.** Die letzte endet dort, wie das Agent-Panel am Rand des Fensters endet. Bis zum 31. Dezember 2026 folgten sie dem Inhalt unmittelbar; in einem breiten Fenster standen sie damit mitten auf der Seite, und rechts von ihnen blieb der Rest leer (Wort des Eigentümers zur Seite "KI": "die sidebar rechts faengt fast in der mitte an und endet ziemlich gleich danach").
2. **Der Inhalt beginnt am linken Rand** und nimmt, was die Spalten ihm lassen, bis zu seinem Maß (712 Pixel bei Text und Schaltern, 1122 bei Tabellen).
3. **Eine Spalte hat eine kleinste und eine größte Breite.** Die Liste der Abschnitte: 221 bis 340. Die Randspalte: 357, fest. Eine Spalte wächst erst, wenn der Inhalt sein Maß hat.
4. **Was dann noch übrig ist, bleibt Raum zwischen Inhalt und Spalten.** Dort wird nichts gemalt.
5. **Neben einer Spalte ist der Inhalt nie schmaler als 680 Pixel** (`MAIN_LEAST`). Darunter gibt es die Spalte nicht: Die Notizen folgen dem Inhalt, der Abschnitt steht in der Leiste darüber. Die Breiten der Stufen sind so gewählt und beim Bauen geprüft (`const`-Prüfungen in `columns.rs`).

| Breite der Seite | KI (Liste) | Einstellungen (Liste, Randspalte) | Tabellenseite (Randspalte) |
| --- | --- | --- | --- |
| 900 | Inhalt 712; Leiste | Inhalt 712; Leiste; Notizen unten | Inhalt 900; Notizen unten |
| 1094 (Fenster 1280 mit Sidebar) | 712, Raum 42, Liste 340 | 712, Raum 42, Liste 340; Notizen unten | Inhalt 1094; Notizen unten |
| 1414 (Fenster 1600) | 712, Raum 362, Liste 340 | 712, Raum 5, Liste 340, Randspalte 357 | 1057, Randspalte 357 |
| 1734 (Fenster 1920) | 712, Raum 682, Liste 340 | 712, Raum 325, Liste 340, Randspalte 357 | 1122, Raum 255, Randspalte 357 |
| 2374 (Fenster 2560) | 712, Raum 1322, Liste 340 | 712, Raum 965, Liste 340, Randspalte 357 | 1122, Raum 895, Randspalte 357 |

Geprüft für jede Seite mit einer Spalte in `crates/mimir-ui/tests/page_columns.rs`, aus der Lage der gemalten Teile: die Spalte beginnt rechts vom Inhalt, endet am rechten Rand, hält ihre Breite, nichts liegt übereinander, und der Inhalt ist nie schmaler als sein Mindestmaß.

## Wie eine Seite ihre Abschnitte nennt

1. Die Seite hält ein `PageLayout` (mit dem `ScrollHandle` ihres Hauptteils) und implementiert `LaidOut`.
2. Beim Zeichnen: `layout.step(window)` gibt die Stufe, `layout.begin()` vergisst die Abschnitte des letzten Bildes.
3. Vor dem ersten Block eines Abschnitts: `layout.section(Name, Nummer des Blocks)`. Die Blöcke sind die einzigen Kinder von `main_part`, weil der `ScrollHandle` sie zählt.
4. `body` stellt den Hauptteil an den linken und das, was die Stufe daneben erlaubt, an den rechten Rand: `section_list`, dann die Randspalte ("Die Spalten einer Seite"). Wo die Liste fehlt, steht `section_bar` unter der Kopfzeile.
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
| Tresor, Hooks, SSH, Sitzungen | ja | die Leiste mit dem Abschnitt, bei jeder Breite: Ihre Hauptteile sind Tabellen von 132 Zellen, neben denen erst weit über 1314 Pixel Platz für eine Liste wäre |

Was Mimir an Dateien ablegt, ist ein Abschnitt der Seite "Einstellungen". Die Inbox und das Agent-Panel sind Leisten und keine Seiten.
