+++
title = "Bibliothek"
description = "Die Entscheidungslogik fms-core in Rust einbetten: Topologie, Messwerte und Uhr liefern, Befehle senden, das hashverkettete Nachweisprotokoll führen."
weight = 41

[extra]
seo_title = "fms-core, die § 14a-Entscheidungslogik in Rust"
group = "reference"
+++

`fms-core` ist die Entscheidungslogik für sich: ohne Socket, Datenbank oder Uhr. Sie liefern Topologie, Beobachtungen und Zeit; zurück kommen Befehle, Freigaben und Nachweise.

```rust,ignore
use fms_core::prelude::*;

let grid = GridSpec { v_nom_kv: 0.4, transformer, lines };          // e.g. from a CIM export
let mut engine = Engine::new(Topology::new(grid)?, connections, RuleSet::bk6_22_300())?;
let mut log = Log::new();

loop {
    let now = clock.now();
    log.extend(now, engine.step(Input::Measurements(meters.drain()), now));
    log.extend(now, engine.step(Input::Profiles(forecast.at(now)), now));
    for out in engine.step(Input::Tick, now) {
        if let Output::Command(c) = &out { transport.send(c)?; }
        if let Output::Release(r) = &out { transport.release(r)?; }
        log.append(now, out);
    }
    for ack in transport.acknowledgements() {
        log.extend(now, engine.step(Input::Ack { connection: ack.connection, msg: ack.msg }, now));
    }
}
```

- `Engine::new` weist ein Regelwerk zurück, das eine gesetzliche Grenze verletzt, ebenso Stammdaten, die nicht zur Topologie passen.
- Jeder `Command` trägt `limit ≥ floor`, ein Ende `valid_until` und einen `reason`. Jede `command::InputRef` in `reason.inputs` hält Quelle, Messzeitpunkt und ein `ReadingTarget::Connection` oder `ReadingTarget::Asset` fest. Eine Wiederholung behält die ursprünglichen Referenzen.
- `engine.view()` liefert die Transformatorschätzung und die Engpässe des letzten Zyklus für eine Anzeige.
- `fms_core::evidence::{documentation, publication}` erzeugen aus dem Protokoll Berichte.
- `fms_core::transparency::{head, Inclusion, Consistency}` liefern den Baumkopf des Protokolls nach RFC 9162 und beweisen einen Datensatz oder das Wachstum des Protokolls, ohne es herauszugeben. Die Datensätze bleiben unverändert. [Einen Datensatz beweisen](@/docs/evidence.md#prove-one-record)

`Log::from_jsonl` liest eine vollständige Nachweisdatei und prüft ihre Kette; `Output::from_json` liest ein einzelnes Ereignis. Beide verwenden den eigenen Decoder von FMS für gebrochene Messwerte und ganzzahlige Kennungen, auch in einem Build, in dem eine andere Abhängigkeit JSON mit beliebiger Genauigkeit aktiviert.

`cargo add fms-core` fügt die Entscheidungslogik hinzu; das Feature `sim` ergänzt den Strangsimulator. Die Kommandozeile ist die eigene Crate `fms`. Die API-Referenz öffnen Sie mit `cargo doc --locked -p fms-core --no-deps --open` im Wurzelverzeichnis des Workspace.

## In Betrieb genommene Stränge {#commissioned-feeders}

Deserialisieren Sie den Bestand eines Strangs in `Vec<fms_core::commission::Premises>` und übergeben Sie ihn an `Commissioning::resolve`. `preview(&rules, date)` liefert eine datierte, serialisierbare Erläuterung. Das geprüfte Layout übergeben Sie an `Engine::commissioned(topology, layout, rules)`. Messwerte und Profile verweisen auf Kennungen aus `engine.connections()`, Befehle und Antworten auf Kennungen aus `engine.targets()`. Jeder Befehl an ein in Betrieb genommenes Ziel enthält den übergeordneten Anschluss, die berechtigten Einheiten und die Berechnung der Mindestleistung; das Feld `connection` eines Zustellungsdatensatzes benennt das adressierbare Ziel. [Ausführbares Beispiel](@/docs/feeder-replay.de.md#commission-direct-and-ems-targets)

## Einen Entscheidungszyklus beobachten {#observe-a-decision-cycle}

`Engine::tick_with_snapshot(now, observe)` liefert dieselben Ausgaben wie ein Tick und übergibt dem Beobachter eine geliehene Momentaufnahme des Schätzers, oder `None`, wenn das Regelwerk nicht gilt. Jede physische Last hat eine `Quality`: `Measured`, `Reconciled` oder `Pseudo`. Der Schätzer meldet ausgeschlossene Betriebsmittelbeobachtungen als `RejectedAsset` mit Betriebsmittel, Quelle, Messzeitpunkt und Grund. Ein zurückgewiesenes Ereignis der Entscheidungslogik trägt die ursprüngliche `InputRef` und den Zurückweisungsgrund. [Beobachtungsabdeckung](@/docs/feeder-replay.de.md#review-observation-coverage)

Die Sammelschienenspannung einer Station kommt als `Reading::Busbar { phase, volts }` herein. `Snapshot::supply_voltage` schätzt damit die Spannung, die ein Kunde an einem Knoten und einer Phase sieht; `Snapshot::voltage` bleibt der Abfall ab einer Sammelschiene mit Nennspannung. Welcher Wert entscheidet, legt `RuleSet::voltage_reference` fest. `Profile::shared` nennt den Teil des Prognosefehlers, den alle Anschlüsse gemeinsam haben. [Netzzustand](@/docs/grid-state.de.md#voltage-band)

Eine `Release` für ein in Betrieb genommenes Ziel trägt die `assignment` des ursprünglichen Befehls; ihr übergeordneter Anschluss ist `assignment.premises`. Der Control-Measures-Adapter prüft die aufgezeichnete SR-ID und Steuerungsart gegen die übergebene Registrierung, bevor er eine Begrenzung oder Freigabe kodiert.

`EvidenceHead` hasht die Ausgaben der Entscheidungslogik fortlaufend, mit derselben Reihenfolge und Kodierung wie `Log`. `fmsd compare` vergleicht damit zwei Nachweisköpfe und behält nur die erste Abweichung im Detail. `publication` über ein statisches Register ist eine Vorschau für die Simulation; für die Berichterstattung im Feld gelten das datierte Register und die Freigabe durch einen Prüfer. [Monatsprüfung](@/docs/evidence.de.md#review-a-reporting-month)

`fms_core::congestion::assess(&topology, asset, &forecast)` liefert je Bilanzierungsintervall (ISP) den prognostizierten Fluss über ein Betriebsmittel, seine Streuung, den Bemessungswert und die Überschreitung des P95-Bands. Die Befehle des [Flexibilitätsmarkts](@/docs/flexibility-market.de.md) in fmsd bauen darauf auf.

## Bezogene Größen und Phasenbewertung

`Topology::new` nimmt den Strang in Volt, Ohm und Kilowatt und hält ihn bezogen auf die Basis des Transformators (`s_base`, `z_pu`). Die Entscheidung liest nichts anderes, also passt ein Regelwerk für jede Spannungsebene. `fms_core::phases::assess(&series, trigger, margin)` liest die phasenweisen Ströme einer Ortsnetzstation für ein Betriebsmittel und gibt ein `Verdict` (`within-rating`, `controlled`, `rotate`, `reinforce`) mit den wenigsten einphasigen Ladeeinrichtungen zurück, die zu verlegen sind, und wohin. `phases::from_csv` liest das Format von `fms rotation`; `phases::ASSUMPTIONS` nennt die ingenieurmäßige Einschätzung hinter einem Vorschlag.

`fms_core::rotation::plan(&series, &chargers, trigger, margin)` nennt aus einem Register gemessener Phasen (`rotation::chargers_from_csv`) die Ladeeinrichtungen, die zu verlegen oder zuerst zu messen sind. `rotation::effect(&series, moved_at, trigger, margin)` vergleicht die Station vor und nach dem Tausch. [Phasentausch](@/docs/phase-rotation.de.md)

`fms_core::delivery::judge(&baseline, &metered, &requested, window, step_h)` liefert die gelieferte Energie, die zu knappen Intervalle und den Rebound nach dem Fenster; für eine Zeitreihe mit Lücke liefert es `None`. [Betriebshüllen](@/docs/benchmark.de.md#operating-envelopes)
