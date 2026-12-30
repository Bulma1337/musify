# Subagents: Modell- und Reasoning-Zuteilung

Diese Datei legt fest, **welches Modell mit welcher Reasoning-Stufe** welche Arbeit in Musify übernimmt und
**welche Arbeitspakete selbstständig bzw. parallel** laufen können.

Grundsatz: **nicht verschwenden, aber auch nicht unterdimensionieren.** Das Modell richtet sich nach der Schwierigkeit
und dem Risiko einer Aufgabe, nicht nach Gewohnheit.

## Stufen

| Stufe | Modell · Reasoning      | Typische Aufgaben                                                                                                                                                  |
| ----- | ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| S1    | Haiku · niedrig         | Mechanisches: Umbenennen, Boilerplate, Format-Fixes, Icons/Assets, i18n-Keys anlegen, Übersetzung DE↔EN                                                            |
| S2    | Sonnet · niedrig–mittel | Recherche und Faktencheck (APIs, Crate-Versionen), Codebase-Suche, Doku/README, einfache Unit-Tests nach klarer Spezifikation                                      |
| S3    | Sonnet · mittel         | Standard-UI-Seiten und -Komponenten, Adapter-Endpunkte nach Faktenblatt, Einstellungsabschnitte                                                                    |
| S4    | Sonnet · hoch           | Komplexe UI (Drag & Drop mit Virtualisierung, Lyrics-Sync, EQ-Kurveneditor), Download-Manager, SQLite-Schema und Statistik-SQL, Jellyfin-Adapter, Rückblick        |
| S5    | Opus · hoch             | Audio-Engine-Kern (Threads, Gapless, Crossfade, Seek), DSP- und EQ-Mathematik, Architekturentscheidungen, Nebenläufigkeits- und Audio-Glitch-Bugs, Security-Review |
| S6    | Opus · xhigh            | Nur Eskalation: kritischer Bug nach gescheitertem S5-Versuch, Abschluss-Architekturreview vor einem Release                                                        |

## Aufteilung nach Modell (gilt vorrangig)

| Modell     | Aufgabe                                                                                                     | Kontext je Agent |
| ---------- | ----------------------------------------------------------------------------------------------------------- | ---------------- |
| Opus 5.6   | Leitet, legt Schnittstellen fest, baut das Schwierige (Player-Zustand, Zusammenbau) und prüft allen Code    | –                |
| Sonnet 5.6 | Ein Modul oder eine Seite je Agent, mit Tests. Lieber mehr Agents mit je einer Aufgabe als einer mit vielen | unter 256K       |
| Haiku 5.5  | Einlesen, Recherche, Listen und Vergleiche, Übersetzungen. Ergebnisse prüft Opus                            | unter 100K       |
| Fable 5.2  | Nur wenn eine Aufgabe es wirklich braucht                                                                   | unter 256K       |

Gespart wird nicht an der Denkleistung, sondern durch besseres Aufteilen. Die Agents bekommen nur Datei-Werkzeuge
(keine Shell); gebaut, getestet und verglichen wird in der Hauptsitzung. Architektur und Regeln für den Code: `ARCHITECTURE.md`.

## Regeln

1. **Eskalation statt Wiederholung:** Scheitert ein Ergebnis in der Review, geht es eine Stufe höher. Dieselbe Stufe wird nicht einfach erneut versucht.
2. **Untergrenze für Kritisches:** Audio-Thread, Echtzeit-Code, Nebenläufigkeit, DB-Migrationen und Sicherheit nie unter S3. Audio-DSP und Engine-Kern sind immer S5.
3. **Audioqualität geht vor:** Alles, was den Klang beeinflusst, wird mit Messtests abgesichert (Frequenzgang, Gapless-Kontinuität, Limiter-Ceiling) und nicht nur „nach Gefühl“ übernommen.
4. **Review:** Jede Subagent-Arbeit wird von der Hauptsitzung mit Build, Lint und Tests geprüft, bevor sie übernommen wird.
5. **Klarer Auftrag:** Jeder Auftrag nennt Dateien, Schnittstellen und Definition of Done. Je klarer die Spezifikation, desto niedriger kann die Stufe sein.
6. **Parallel nur mit festen Schnittstellen:** Parallel arbeiten erst, wenn die gemeinsame Schnittstelle committet ist. Zwei Agents schreiben nie gleichzeitig in dieselben Dateien.

## Was parallel laufen kann

- Je Agent eine Seite in `app/src/pages` oder ein Modul in `crates/musify-core/src`, sobald die Schnittstelle dazwischen
  committet ist.
- **Engine** (`musify-audio`), **Netzwerk-Lautsprecher** (`musify-cast`) und **Oberfläche** sind voneinander unabhängig.
- **Übersetzungen** jederzeit, je Sprache eine Datei.
- Nicht parallel: `musify-core/src/player`, `app/src/state` und `musify-ui/src/theme.rs`, weil alles davon abhängt.
