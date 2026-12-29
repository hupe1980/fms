+++
title = "Dokumentation"
description = "FMS betreiben, anbinden und prüfen: Desk, Netzmodell-Import, Live-Telemetrie, Nachweise, Flexibilitätsmarkt, Benchmarks und die Rust-Crates."
sort_by = "weight"
+++

[Erste Schritte](@/docs/getting-started.de.md) mit dem lokalen Desk und einem synthetischen Strangtag.

## Einen Strang betreiben {#operate-a-feeder}

- [Desk](@/docs/operator.de.md) — einen Strang finden, einen Vorfall nachverfolgen oder den Verlauf eines Zählers ansehen.
- [Netzmodell-Import](@/docs/feeder-import.de.md) — einen radialen CIM-Auszug und seine Bemessungswerte vorbereiten.
- [Inbetriebnahme und Wiedergabe](@/docs/feeder-replay.de.md) — Zuordnungen prüfen und zwei Exporte vergleichen.
- [Live-Telemetrie](@/docs/telemetry.de.md) — einem IEC-104-Messwert bis zur Entscheidung im Schattenbetrieb folgen.
- [Ausfallsicherheit](@/docs/failover.de.md) — auf drei Knoten weiter entscheiden, wenn eine Maschine ausfällt.
- [Anlagenprüfung](@/docs/steuerbarkeitscheck.de.md) — Sollwert, Reaktion und Wiederholungsprüfungen einer Anlage ansehen.
- [Nachweise und Berichte](@/docs/evidence.de.md) — ein Protokoll prüfen und einen Berichtsmonat durchsehen.
- [Flexibilitätsmarkt](@/docs/flexibility-market.de.md) — Aggregatoren fragen, bevor die Steuerung nach § 14a eingreifen muss.
- [Phasentausch](@/docs/phase-rotation.de.md) — Ladeeinrichtungen finden, die einen Leiter überlasten, und umklemmen.

## Erproben und messen {#run-a-rehearsal}

- [Simulator](@/docs/simulator.de.md) — die zehn Referenztage und einen simulierten Haushalt rechnen.
- [Protokolllabor](@/docs/protocol-lab.de.md) — Control Measures und OpenADR mit lokalen Gegenstellen üben.
- [Chronix](@/docs/chronix.de.md) — die exportierten Zeitreihen abfragen.
- [Schichtübergabe](@/docs/desk-pilot.de.md) — die Übergabe von Nachweisen proben und Suchzeiten im Bestand messen.
- [Benchmarks](@/docs/benchmark.de.md) — die Schätzung gegen einen AC-Lastfluss und die FNN-Grenzen, Begrenzungen auf gemessener Last, die Prognose gegen Chronos-3.

## Die Engine verstehen {#understand-the-engine}

- [Steuerzyklus](@/docs/how-it-works.de.md) · [Netzzustandsermittlung](@/docs/grid-state.de.md) · [Steuerentscheidungen](@/docs/decision.de.md)
- [Regelwerke](@/docs/rules.de.md) · [Mindestleistungsrechner](@/floor.de.md) · [Sicherheitsmaßnahmen](@/docs/security.de.md)
- [Befehlsreferenz](@/docs/cli.de.md) · [Rust-Bibliothek](@/docs/library.de.md) · [Einen Dienst bauen](@/docs/build-a-service.de.md) · [Problemmeldungen](@/docs/problems.de.md)
