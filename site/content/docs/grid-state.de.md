+++
title = "Netzzustand"
description = "Wie FMS Auslastung und Spannung mit Unsicherheit schätzt, unplausible Messwerte zurückweist und bei nicht ermittelbarem Netzzustand niemanden begrenzt."
weight = 30

[extra]
group = "engine"
+++

Netzorientierte Steuerung darf eine Verbrauchseinrichtung nur begrenzen, wenn der Netzbetreiber
einen Engpass aus dem tatsächlichen Netzzustand festgestellt hat (BK6-22-300 Ziff. 4). FMS
schätzt deshalb jede Auslastung und jede Spannung zusammen mit ihrer Unsicherheit und handelt
nur, wenn diese Unsicherheit klein genug ist.

## Der Schätzer {#the-estimator}

Die Last jedes Anschlusses beginnt als Normalverteilung: Erwartungswert und Streuung seines
Profils. Ohne Profil ist die Vorverteilung uninformativ und nur durch die Absicherung begrenzt.
Jeder frische Messwert ist eine lineare Beobachtung dieser Lasten:

- ein TAF-10-Wert eines Smart-Meter-Gateways beobachtet einen Anschluss;
- der Transformator in der Ortsnetzstation beobachtet ihre Summe;
- ein an der Sammelschiene gemessener NS-Abgang beobachtet die Summe seines Strangs.

Jeder Messwert geht über das exakte Gauß-Update mit der vollen Kovarianz ein: ein Kalman-Schritt,
der bei diesem Problem der gewichteten Methode der kleinsten Quadrate entspricht.

Ein Messwert am Anfang eines Abgangs enthält die Verluste von allem, was dahinter liegt. Die
vorhergesagten Verluste werden abgezogen, bevor der Wert die Lasten aktualisiert, damit sie nicht
doppelt zählen.

Lastflüsse und Spannungen sind linear in den Lasten: Ein Kabel trägt alles, was hinter ihm liegt,
und die Spannung fällt entlang des Pfads um `R · P / V²`. Mittelwert und Standardabweichung
folgen daher exakt aus der A-posteriori-Verteilung. Ein Term zweiter Ordnung ergänzt die
I²R-Verluste jedes Abschnitts, die mit sinkender Spannung wachsen.

## Geprüft gegen pandapower und Power Grid Model {#checked-against-pandapower-and-power-grid-model}

Der Orakeltest baut denselben Strang in zwei unabhängigen Programmen auf, pandapower und Power
Grid Model von LF Energy, belastet ihn nahe am Bemessungswert und löst in beiden die
vollständigen AC-Gleichungen:

| | Übereinstimmung | Testschranke |
|---|---|---|
| Lastflüsse auf Leitungen und Transformator | 0,03 % des Bemessungswerts | 1 % |
| Knotenspannungen | 0,003 p.u. | 0,005 p.u. |
| Verluste | 0,1 kW von ~13 kW | — |

```console
$ pip install pandapower power-grid-model
$ FMS_REQUIRE_ORACLES=1 cargo test --release -p fms-core --features sim --test grid_oracle -- --nocapture
```

Im Simulator ist die Wahrheit ein AC-Lastfluss. An den Tagen mit Stationsmessung liegt der
mittlere Fehler der Transformatorschätzung bei 0,2–1,3 kW auf einem 400-kVA-Transformator, und
das ausgewiesene 95-%-Intervall enthält die Wahrheit in mindestens 98 % der Zyklen; ein Test
schlägt fehl, wenn es weniger als 95 % abdeckt. Gemessen an den FNN-Schranken liegt das
99. Perzentil des Stromfehlers bei 4–6 % des Bemessungswerts und des Spannungsfehlers bei
0,2–0,3 % von U<sub>n</sub> ([Benchmarks](@/docs/benchmark.de.md)).

## Ermittelt oder nicht {#determined-or-not}

Die Schätzung jedes Betriebsmittels trägt ihr σ. FMS nennt sie *ermittelt*, wenn 2,326 σ (das
99. Perzentil) innerhalb von 10 % des Bemessungswerts liegt, bei Spannung innerhalb von 2 %, wie
es FNN-Hinweis 2e verlangt. Ein nicht ermitteltes Betriebsmittel erhält keine neue
netzorientierte Reduzierung.

Zuvor muss der Strang als Ganzes ermittelbar sein. Der FNN-Hinweis Netzzustandsermittlung,
Tabelle 1, legt für einen Strahlennetz-Strang fest, wie viele Anschlüsse frische TAF-10-Werte
liefern müssen, abhängig davon, was die Ortsnetzstation misst:

| In der Ortsnetzstation | Anteil der Anschlüsse, die TAF-10-Werte liefern müssen |
|---|---|
| jeder NS-Abgang gemessen | 15 % |
| die Transformatorsumme | 30 % |
| nichts | 70 % |

Unterhalb dieses Anteils ist der Netzzustand *nicht ermittelbar*: FMS begrenzt niemanden, und ein
einziger Alarm `not-determinable` nennt die Messausstattung, den Anteil und was gefordert ist. Ein
zurückgewiesener Transformatorwert zählt nicht als Stationsmessung. Wird der Anteil wieder
erreicht, schließt ein Alarm `determinable` den Zustand. Der Desk zeigt Messausstattung und
Anteil des Strangs über seiner Aktivität. Bereits gesendete Begrenzungen laufen bis zu ihrem
Ende; keine wird verlängert, solange der Strang nicht ermittelbar ist. Am Referenztag
`dark-station` ist die Hälfte der Anschlüsse gemessen und die Station misst nichts: keine
Begrenzung, ein Alarm.

## Fehlerhafte Messwerte {#bad-data}

Ein Smart Meter ist die einzige direkte Beobachtung seines Anschlusses; es gibt nichts
Redundantes, gegen das er sich prüfen ließe. Er wird stattdessen auf Plausibilität geprüft:
endlich, höchstens 1,1 × seiner Absicherung, und sein SteuVE-Anteil schlüssig. Ein Messwert der
Ortsnetzstation *ist* redundant: Überschreitet seine normierte Innovation gegenüber allem anderen
5 σ, wird er vor der Verwendung zurückgewiesen. Wird er in zwei aufeinanderfolgenden Zyklen
zurückgewiesen, fordert ein Alarm `inconsistent` dazu auf, nachzusehen. An `lying-sensor` ist der
Transformatorwert um 80 % zu hoch gefälscht und ein Zähler meldet 120 kW: Beide werden
zurückgewiesen, und es wird nichts gesendet.
