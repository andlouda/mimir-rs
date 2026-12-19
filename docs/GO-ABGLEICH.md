# Abgleich: Funktionen der Go-Version und Stand im Neubau

Arbeitsliste für den Abgleich der Go-Version (v0.8.47) mit dem Neubau. Sie wird bei jedem Durchgang erneuert. Verbindlich bleiben `SPEC.md` (was gebaut wird) und `MILESTONES.md` (in welcher Reihenfolge); diese Liste zeigt nur, wo der Neubau gegenüber der Go-Version steht.

**Stand:** 19. Dezember 2026, nach Commit `c487b07` und der Suche im Verlauf. Erstellt durch Lesen beider Quellbäume, nichts davon wurde ausgeführt. Pfade der Go-Version stehen in `GO-REFERENCE.md`.

## Fertig im Neubau

- Terminal mit Verlauf; Kopieren beim Markieren, Strg+Shift+C, Primary Selection; weiche Umbrüche als eine Zeile; "Als eine Zeile kopieren"; Auswahl in den Verlauf hinein.
- Neu gegenüber Go: "Ausgabe des letzten Befehls kopieren", Kopieren aus dem Rahmen eines Agenten ohne den Rahmen.
- Einfügen immer geklammert, Steuerzeichen entfernt, Rückfrage vor mehrzeiligem Einfügen; in tmux-Sitzungen fügt tmux ein.
- Splits als Baum, Teilen, Schließen, Trenner und Panes ziehen, Fokus mit Strg+Shift+Pfeil.
- Minimieren und Zurückholen an den alten Platz; ein Pane auf das ganze Fenster (in Go nicht vorhanden); Knöpfe in der Kopfzeile.
- Sidebar mit Logo, Liste der Panes, ziehbarer Breite, Ausblenden (Breite war in Go fest).
- Einstellungsseite mit Liste der Tastenkürzel, als ganze Seite.
- Lokale Panes in tmux-Sitzungen, die das Beenden von Mimir überstehen; Anordnung, minimierte Panes und Sidebar überstehen den Neustart.
- Suche im Verlauf (Strg+Shift+F).
- Wahl des Zeichenwegs (Software oder GPU); Messung der Eingabeverzögerung.

## Im Plan, noch nicht gebaut

Meilenstein 1, Rest:

- Strg+Shift+Ziffer zur n-ten Zeile der Sidebar, Ziffern in der Sidebar.
- Shift+Ziehen, wenn das Programm die Maus hat (die Meldungen an das Programm gibt es, die Verdrahtung in der Oberfläche ist nicht bestätigt).
- Breite Zeichen im Gitter zeichnen (offen notiert).
- Host-Schnittstelle im Kern; Speicherung als einzelne Einträge (Nachtrag).
- Offenlegung der gespeicherten Dateien auf der Einstellungsseite.

Meilenstein 2, SSH (in der Go-Version die meistgenutzte Funktion; nichts davon begonnen):

- Profile mit ganzer Seite zum Anlegen, Import von `ssh_profiles.json` und `known_hosts`.
- Verbindung über System-OpenSSH mit Seitenkanal, eingebaute Bibliothek für gespeicherte Passwörter; Jump Hosts; Port-Weiterleitung (neu).
- Host-Schlüssel bestätigen, Wiederverbinden nach Abbruch.
- tmux auf dem Host, Sitzungen ohne Pane anzeigen, öffnen und beenden; Pane trennen; Rückfrage beim Schließen.
- tmux-Installationsangebot, Shell-Einstellungen ohne Dateien, Bild- und Datei-Upload, OSC 52 je Profil.
- Secrets: Schlüsselbund, verschlüsselte Datei, FIDO2, Export und Import.
- Lokale Panes nach Neustart des Rechners; Arbeitsverzeichnis je Pane verfolgen.

Meilenstein 3 und 4, Agenten (nichts davon begonnen; `mimir-agents` und `mimir-hook` sind leer):

- Erkennung, Zustand, laufendes Tool mit Dauer; Agenten-Liste in der Sidebar nach Host und Git-Verzeichnis, sortiert nach Dringlichkeit; Inbox; Desktop-Meldung; Lastanzeige.
- Agent-Panel: Antwort, Zustand, Zeitleiste (das Panel ist von einem Unteragenten geschrieben, aber noch nicht eingebunden).
- Links über Zeilenumbrüche, MR- und Issue-Verweise.
- Hooks und Einmal-Freigabe, Zeitleiste mit Telemetrie und Prozessbeobachtung, Sitzungs-Browser, Kosten.

Meilenstein 5 und 6:

- Kern als eigener Prozess, Steuerschnittstelle mit Stufen, eingebaute KI, maskierte Brücke, isolierte Panes, Notizen, Audit-Log.
- Ordner, Hintergrundbilder, verschlüsselter Mitschnitt, Selbst-Update, Sprachwahl.

## In der Go-Version vorhanden, im Plan nicht erwähnt

Das sind Funktionen, die ein Nutzer der Go-Version vermissen könnte. Sie werden nicht gebaut, solange sie nicht in `SPEC.md` stehen; die Entscheidung liegt beim Nutzer.

- Schriftgröße ändern: Strg mit Plus, Minus, Null und Strg mit Mausrad (Vorgabe 13, Bereich 8 bis 28).
- Neues Terminal mit Strg+Shift+T und Wahl der Art (bash, zsh, ssh).
- Strg+Tab und Strg+Shift+Tab wechseln durch die Panes; Strg+Einfg kopiert.
- "Alles auswählen" im Rechtsklick-Menü; tmux-Puffer kopieren.
- Terminal umbenennen (Klick auf den Namen in der Kopfzeile), Name bleibt erhalten.
- Sitzungen von Agenten benennen, mit Notiz versehen, archivieren; alte Sitzungsdateien löschen.
- Agent-Panel: Reiter Dateien (mit Git-Status), Befehle (mit Exit-Code), Prozesse, Verlauf früherer Antworten; Panel an ein Pane heften.
- Spiegel des Agenten-Bildschirms (nur lesen).
- Claude nach dem Verbreitern neu zeichnen lassen (Neustart mit `--resume`).
- Schalter für die Agenten-Erkennung; je SSH-Profil die Angabe "Agenten-Host".
- Anordnung auf dem Host ablegen (als tmux-Option), damit Panes wiederkommen, wenn die lokale Datei fehlt.
- Notizen von einem entfernten Host einlesen.
- Prompt der Shell: Mimirs kurzer Prompt oder der eigene.
- Diagnosekarte mit Laufzeitwerten; Sprachwahl in der App.
- Token für den Telemetrie-Empfänger erneuern, kopierbare Umgebungsblöcke.

## In der Go-Version vorhanden, bewusst nicht gebaut

Befehlsvorlagen, Workflows, Playbooks, Funktionskatalog; Befehlshistorie; .env-Betrachter; SFTP-Dateibrowser; RC-Upload-Modi; Agenten-Arbeitsbereich mit Projekten und Tasks; Codex, Gemini, Aider, Hermes; Windows, macOS, WSL; tmux-Modus "classic". Aufnahme und GIF sind "Später".

## Neu im Neubau, in der Go-Version nicht vorhanden

Einmal-Freigabe mit sperrendem Hook; Inbox über alle Hosts; Lampe in der Sidebar; System-OpenSSH mit Seitenkanal; Port-Weiterleitung; Installationsangebot für tmux; Shell-Einstellungen ohne Datei auf dem Host; Datei-Upload per Ziehen; OSC 52 je Profil; Vault-Export; Sitzungen ohne Pane in der Sidebar; Sitzungs-Browser mit Volltextsuche; Kostenübersicht; Kern als eigener Prozess; Steuerschnittstelle mit Stufen; isolierte Panes; verschlüsselter Mitschnitt; Host-Schnittstelle und Speicherung als einzelne Einträge.
