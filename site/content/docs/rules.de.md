+++
title = "Das Regelwerk"
description = "BNetzA BK6-22-300 und die VDE-FNN-Hinweise, wie FMS sie ausführt, Ziffer für Ziffer: wer steuerbar ist, die Mindestleistung, wann und wie reduziert wird."
weight = 32

[extra]
seo_title = "BNetzA BK6-22-300 und VDE-FNN-Hinweise, Ziffer für Ziffer"
group = "engine"
+++

Jede Zahl auf dieser Seite ist ein Feld eines `RuleSet` und durch einen Test abgedeckt. Ein
Regelwerk sind datierte Daten: Jeder Befehl hält fest, unter welcher Fassung er entstanden ist, und
eine Aufzeichnung wird unter dieser Fassung nachgerechnet. Weil ein Regelwerk Konfiguration ist und
Konfiguration geändert werden kann, weist `RuleSet::validate` jeden Wert außerhalb der rechtlichen
Grenzen zurück.

| Fassung | Gültig ab | Spannungssteuerung greift unter | Spannung ab | Wärmepumpen zählen zusammen |
|---|---|---|---|---|
| `bk6-22-300/netzorientiert/2026-12` (aktuell) | 1. März 2025 | 0,91 p.u. (−9 %) | der gemessenen Sammelschiene | je Betreiber |
| `bk6-22-300/netzorientiert/fnn-2025-03` | 1. März 2025 | 0,91 p.u. (−9 %) | einer Sammelschiene mit Nennspannung | je Anschluss |
| `bk6-22-300/netzorientiert` | 1. Januar 2024 | 0,928 p.u. (−7,2 %) | einer Sammelschiene mit Nennspannung | je Anschluss |

Jede Fassung berichtigt die darunter, und neue Entscheidungen fallen unter der aktuellen. Die erste
hielt die −8 % aus FNN-Hinweis 2c für die gesamte zulässige Spannungseinsenkung; sie sind 80 % der
10 %, die DIN EN 50160 zulässt. Die zweite zählte die Wärmepumpen verschiedener Betreiber zusammen und
überging, was die Station an ihrer Sammelschiene misst.

## Wer steuerbar ist {#who-is-controllable}

| Regel | Ziffer |
|---|---|
| Nicht öffentlich zugängliche Ladepunkte, Wärmepumpen einschließlich Heizstab, Anlagen zur Raumkühlung, Stromspeicher beim Laden | Ziff. 2.4.1 |
| Netzanschlussleistung **über** 4,2 kW, in der Niederspannung | Ziff. 2.4.1 |
| Mehrere Wärmepumpen (oder Kühlanlagen) **eines Betreibers** hinter einem Anschluss sind **eine** SteuVE, wenn ihre Summe 4,2 kW übersteigt | Ziff. 2.4.2 |
| Erfasste Einrichtungen mit Inbetriebnahme ab dem 1. Januar 2024 nehmen teil, vorbehaltlich der dokumentierten Ausnahmen für Sonderrechte und Flächennutzung | Ziff. 3.1.b |
| Erfasste Bestandsanlagen von vor 2024 mit bisher reduziertem Netzentgelt nach § 14a wechseln bis zum 1. Januar 2029. Andere erfasste Bestandsanlagen können freiwillig wechseln. Nachtspeicherheizungen behalten ihre eigene Regelung. | Ziff. 10.1–10.4 |
| Eine technische Ausnahme setzt nachgewiesene Nichtsteuerbarkeit, unverhältnismäßigen Nachrüstaufwand und Inbetriebnahme bis zum 31. Dezember 2026 voraus | Ziff. 10.6 |

**Zwei Betreiber hinter einem Anschluss.** Ziff. 2.4.2 nennt nur den Anschluss; die
Bundesnetzagentur [betrachtet jeden Betreiber für sich](https://www.bundesnetzagentur.de/DE/Vportal/Energie/SteuerbareVBE/artikel.html),
auch bei der Mindestleistung. FMS folgt dem, und es senkt nie eine Mindestleistung:

| Wärmepumpen zweier Betreiber | Zusammen gezählt | Je Betreiber |
|---|---|---|
| 8 + 8 kW, Direktansteuerung | 6,4 kW | 8,4 kW |
| 8 + 8 kW, ein EMS | 6,4 kW | 7,56 kW |
| 3 + 3 kW | eine SteuVE, 4,2 kW | nicht steuerbar |

Der Betreiber ist ein Feld jedes Geräts im Strangmodell; prüfen Sie ihn bei der Inbetriebnahme.

## Was zusteht: die Mindestleistung {#what-is-owed-the-mindestleistung}

| Modus | Mindestleistung | Ziffer |
|---|---|---|
| Direktansteuerung | 4,2 kW je SteuVE; 0,4 × Leistung bei Wärmepumpen oder Kühlanlagen über 11 kW | Ziff. 4.5.1 |
| Ein EMS | Basis + (n − 1) · GZF · 4,2 kW, GZF 0,8 … 0,45. Die Basis ist 4,2 kW oder 0,4 × die größte thermische SteuVE (Wärmepumpen oder Kühlung), wenn sie 11 kW übersteigt. | Ziff. 4.5.2 |
| Relais (W4) | hält jede SteuVE auf dem Minimum | FNN-Hinweis 2a |

Der Netzbetreiber wählt je erfasster Einheit Direktansteuerung oder EMS. Jedes in Betrieb
genommene Ziel erhält eine eigene geschützte Mindestleistung in ganzen Watt.
[Beispiel mit gemischten Anschlüssen](@/docs/feeder-replay.de.md#commission-direct-and-ems-targets)

FMS berechnet die Mindestleistungen mit `grid::para14a` aus
[metering](https://crates.io/crates/metering), demselben Code, den Energiemanagementsysteme
verwenden. Die Mindestleistung, die FMS dokumentiert, ist damit die, die ein Gerät einhält. Ein
Test vergleicht beide über jede Gerätekombination bis zu den Schwellen. Ein Regelwerk, dessen
Werte metering nicht berechnen kann (ein Minimum ungleich 4,2 kW, eine thermische Schwelle
ungleich 11 kW, ein GZF außerhalb von (0, 1]), wird beim Laden zurückgewiesen.

Ein `Limit` lässt sich nur über die Berechnung der Mindestleistung bilden. Eine Anforderung unter
der Mindestleistung wird auf sie angehoben, und der Befehl hält fest, dass das geschah.

## Wann reduziert werden darf {#when-a-reduction-may-happen}

- **Netzorientiert** (Ziff. 4). Eine Reduzierung setzt einen Engpass voraus, den die
  Netzzustandsermittlung feststellt. Sie dauert so lange, wie sie notwendig ist; eine feste
  Höchstdauer gibt es nicht. FMS beginnt eine nur, wenn die Schätzung im Sinne von FNN-Hinweis 2e
  *ermittelt* ist: Ihr Fehler im 99. Perzentil liegt innerhalb von 10 % des Bemessungswerts für
  Strom bzw. 2 % für Spannung ([Netzzustand](@/docs/grid-state.de.md#determined-or-not)).
  Messwerte, die älter als fünf Minuten sind, werden nicht verwendet.
- **Fünf Minuten bis zum MSB** (Ziff. 4.2, FNN-Hinweis 2g). Eine Begrenzung gilt als
  unverzüglich, wenn sie binnen fünf Minuten nach der Netzzustandsermittlung an den MSB geht. FMS
  prüft den ursprünglichen Entscheidungszeitpunkt unmittelbar vor dem Senden gegen die Uhr; eine
  ältere Begrenzung braucht eine neue Entscheidung. `fms timing` liest die Verzögerungen aus dem
  Nachweisprotokoll. [Ausführbare Zeitübung](@/docs/protocol-lab.de.md#rehearse-a-delayed-grid-result)
- **Auslöseschwelle** (FNN-Hinweis 2c). Der Netzbetreiber darf ab 80 % der zulässigen
  (temperaturabhängigen) Auslastung eingreifen oder ab 80 % der zulässigen Spannungseinsenkung, das
  sind −8 % der Nennspannung. FMS greift standardmäßig bei 90 % ein, bei der Spannung also bei −9 %,
  und weist ein Regelwerk zurück, das vor −8 % eingreift. Bei der Auslastung zielt es 5 % unter die
  Schwelle.
- **Präventiv** (Ziff. 10.5). Planungsdaten sind nur zulässig, wo netzorientierte Steuerung noch
  nicht möglich ist:
  - höchstens zwei Stunden am Tag;
  - höchstens 24 Monate je Netzbereich;
  - niemals nach dem 31.12.2028.

  In FMS wird die Tiefe über die letzte halbe Stunde des Tagesbudgets eines Haushalts
  zurückgefahren, und eine vom Budget erzwungene Freigabe wird nie aufgeschoben.

## Wie verteilt wird {#how-it-is-shared}

- **Diskriminierungsfrei** (Ziff. 4.3). Ziff. 4.3 unterstellt, dass jede SteuVE des Netzbereichs
  das Netz gleichermaßen entlastet, und schreibt keine Formel vor. FMS gibt jeder herangezogenen
  SteuVE dieselbe Tiefe α: Jede darf `floor + (1 − α) · (installed − floor)` beziehen. Standardmäßig
  ist das der ganze Netzbereich. `--selection downstream` beschränkt es auf die SteuVE hinter dem
  Betriebsmittel mit Engpass, und `fms sim` zeigt, was jede Lesart kostet
  ([Simulator](@/docs/simulator.de.md#from-a-feeder-decision-to-a-protocol-order)).
- **Schrittweise zurück** (Ziff. 4.3, FNN-Hinweis 2c). Die Tiefe wird in 15-Minuten-Schritten um
  die Hälfte des Verbleibenden zurückgenommen, und nur mit ausreichender Reserve. Jeder Befehl
  trägt ein Ende (standardmäßig 60 Minuten) und wird verlängert, solange er nötig ist.

## Was festgehalten und veröffentlicht wird {#what-is-recorded-and-published}

- **Dokumentation** (Ziff. 7). Jeder Befehl trägt seinen Grund: das Betriebsmittel, die Schätzung
  und ihre Unsicherheit, die benötigte Entlastung, die verwendeten Messwerte und das Regelwerk.
  Die Aufzeichnungen werden mindestens zwei Jahre aufbewahrt (Ziff. 7.3). Im Simulator sind die
  Quittungen simuliert; im Feld belegt eine Partnerantwort mit vereinbarter Bedeutung die
  Ausführung. [Nachweis](@/docs/evidence.de.md#document-each-measure)
- **VNBdigital** (Ziff. 8.4, BDEW-Format v1.0). Die Veröffentlichung erfolgt monatlich bis zum
  15., mit einer Zeile je Netzbereich:
  - NeBe-ID und PLZ;
  - Art der Steuerung;
  - der höchste registrierte SteuVE-Bestand im datierten Register des Netzbereichs, wie es die
    BDEW-Anwendungshilfe vom Mai 2025 verlangt;
  - Stunden mit einem Eingriff;
  - Eingriffsintensität: der zurückgehaltene Anteil der registrierten kW des Netzbereichs,
    gewichtet mit der Dauer, über den Monat;
  - die Maßnahme und ihr voraussichtlicher Abschluss.
