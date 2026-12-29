+++
title = "Leitstand-Desk erproben"
description = "Eine Schichtübergabe am FMS-Leitstand-Desk proben und die Suchleistung für einen Anlagenbestand auf Ihrer eigenen Hardware messen."
weight = 24

[extra]
seo_title = "Leitstand-Desk erproben: Übergabe und Suchzeiten"
group = "rehearse"
+++

## Beobachtete Schichtübergabe durchführen {#run-an-observed-shift-handover}

Verwenden Sie zwei angemeldete Browsersitzungen. Geben Sie der ersten prüfenden Person eine Aufgabe und bitten Sie die zweite, den Nachweis ohne Anleitung erneut zu öffnen. Erfassen Sie die Zeit bis zur richtigen Quellzeile, Fehlgriffe und jeden Unterschied in den Schlussfolgerungen.

| Aufgabe | Prüfung |
|---|---|
| Strang finden | Nach Ortsnetzstation suchen, einen Strang öffnen und seine ID bestätigen. Die Zurück-Taste des Browsers stellt Verzeichnisseite und ausgewählte Zeile wieder her. [Stationsverzeichnis](@/docs/operator.de.md#choose-a-station-and-feeder) |
| Ablehnung untersuchen | Den Vorfall mit der Teilzustellung öffnen, dem abgelehnten Auftrag folgen und den Netzanschluss prüfen. Den Link zum Vorfall kopieren. Die zweite Person soll denselben Strang, dieselbe Ablehnung und den nächsten Messwert des Transformators finden. [Teilzustellung](@/docs/operator.de.md#inspect-a-recorded-partial-delivery) |
| Messlücke prüfen | Den letzten verwertbaren Messwert, den Rückzug und die nächste Beobachtung finden. Die Ansicht wechseln und zum selben aufgezeichneten Ereignis zurückkehren. [Messverläufe](@/docs/operator.de.md#inspect-a-measurement-trend) |
| Wiederholungsprüfung nachvollziehen | Den Arbeitsauftrag `WO-2026-017` finden, die frühere fehlgeschlagene Prüfung öffnen und ihren Link teilen. Sicherstellen, dass die zweite Person diesen Versuch und seinen ursprünglichen Zählerwert sieht. [Datierte Versuche](@/docs/steuerbarkeitscheck.de.md#when-the-plant-needs-a-retest) |

## Grenzen für den Einsatz bei großen Netzbetreibern {#large-operator-deployment-boundaries}

| Quelle | Unterstützter Umfang |
|---|---|
| Stationsverzeichnis | Bis zu 256 Ortsnetzstationen und 1.024 Stränge. Der Browser liest das vollständige Manifest; jedes Ziel authentifiziert eigenständig. |
| Strangpaket | Bis zu 256 radiale Leitungsabschnitte und 128 Netzanschlüsse. Ein reines Inbetriebnahmemodell darf null Netzanschlüsse haben. |
| Messverlauf | Die letzten 120 Ereignisse je Kanal. Lücken und zurückgezogene Messwerte behalten ihren Status. |
| Anlagenprüfung | Bis zu 10.000 synthetische Aufzeichnungen in einem Verzeichnis, bis zu 64 Versuche je Anlage. Bewahren Sie jede Quelldatei für die Versuche auf, die Prüfende erneut öffnen müssen. |

Ein Dienstprozess hat eine Zugangsberechtigung für den Desk. Anlagenproben verwenden ausschließlich synthetische Aufzeichnungen. Bewerten Sie einen Schichtablauf mit den tatsächlichen Bildschirmgrößen, Tastaturen, dem Netzwerk und dem Zugangsgateway Ihrer Leitstelle.

## Bestandsmessung reproduzieren {#reproduce-the-fleet-measurement}

Im Wurzelverzeichnis des Workspace:

```sh
just fleet-check         # 10.000 Anlagen, je eine Aufzeichnung
just fleet-retest-check  # 5.000 Anlagen, je zwei Aufzeichnungen
```

Beide bauen ein Release-`fmsd` und führen 400 authentifizierte Abfragen mit acht parallelen Clients aus; dabei prüfen sie die gewählte Identität und den Digest jeder Antwort. Die Ausgabe enthält Startzeit, Antwortgröße, Median und p95 der Abfragezeit sowie, wo verfügbar, den gemessenen Speicherbedarf des Servers. Diese Zeiten umfassen lokale HTTP-Anfragen und das Dekodieren von JSON; messen Sie die Bearbeitungszeit der Mitarbeitenden gesondert.
