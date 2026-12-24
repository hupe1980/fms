+++
title = "Simulator"
description = "Zehn Referenztage auf einem generierten NS-Strang mit AC-Lastfluss als Wahrheit, verspäteten Messwerten, verlorenen Befehlen und EEBUS-/CLS.EEDI-Empfängern."
weight = 20

[extra]
seo_title = "Simulator für Niederspannungsstränge mit AC-Lastfluss"
group = "rehearse"
+++

Der Simulator lässt das FMS gegen einen Strang laufen, dessen tatsächlichen Zustand er kennt.
So lässt sich jede Entscheidung an dem messen, was physikalisch geschehen ist. `fms days` listet
die Referenztage; `fms sim <day>` rechnet einen davon mit und ohne FMS, `fms sim all` alle.

## Der Strang {#the-feeder}

Der generierte Strang hat einen 400-kVA-Transformator und vier Abgänge aus NAYY 4×150, die in
4×95 übergehen, mit drei Haushalten je Knoten. Jeder Seed ergibt einen anderen Strang. Die
Haushalte haben:

- Grundlast mit Morgen- und Abendspitze;
- Wärmepumpen, deren angemeldete Leistung den Heizstab einschließt und die bei −12 °C etwa ein
  Drittel davon beziehen, zur Abendspitze drei Viertel;
- Wallboxen mit echtem Energiebedarf, sodass begrenztes Laden später nachgeholt wird;
- PV und Speicher.

Nicht gelieferte Wärme wird zur Hälfte später nachgeholt. Die Wahrheit ist ein AC-Lastfluss des
Strangs ([gridflow](https://crates.io/crates/gridflow)) mit R und X jedes Kabels, unabhängig vom
linearen Modell, auf dem das FMS schätzt und entscheidet. An einem Tag mit einphasigen Lasten ist
die Wahrheit vierleitrig: ein Neutralleiter in jedem Kabel, geerdet in der Station und an jedem
Haus, und Engpässe werden je Phase bewertet, während das FMS weiterhin symmetrische Messungen
liest. [Benchmarks](@/docs/benchmark.de.md) lässt denselben Kern auf gemessener Stranglast laufen.

## Was das FMS sieht {#what-the-fms-sees}

- den Anteil der Haushalte mit Messung, mit 1 % Rauschen und eine Minute verspätet;
- je nach Tag den Transformator der Ortsnetzstation oder jeden Abgang;
- Profile für alle, mit Unsicherheit für unstetige Lasten wie eine 11-kW-Wallbox.

## Die Gegenseite {#the-other-end}

Jeder Haushalt hat eine simulierte Steuerbox. Sie setzt Befehle um, verliert 2 % davon und der
Quittungen und fällt bei verlorenem Kanal auf ihren Failsafe-Wert zurück. Dahinter setzt ein
Haushaltswächter die Begrenzung lokal um und zählt jede Begrenzung unter der Mindestleistung, die
er selbst berechnet.

## Die Tage {#the-days}

| Tag | Was er zeigt |
|---|---|
| `cold-snap` | Entlastung am Transformator |
| `wallbox-evening` | ein Kabel und die Spannung am Ende eines Abgangs, je Abgang gemessen |
| `single-phase-evening` | dieselbe Siedlung, die Autos laden einphasig: eine Überlast, die die symmetrische Sicht nicht erkennt |
| `pv-noon` | kein Eingriff auf einem ruhigen Strang |
| `voltage-dip` | alle Wechselrichter fallen zugleich aus: ein wahrer Messwert, der allen Profilen widerspricht; das FMS folgt ihm und begrenzt niemanden |
| `channel-outage` | Planung mit dem Failsafe-Wert |
| `lying-sensor` | Zurückweisung unplausibler Stations- und Zählerwerte |
| `beyond-14a` | eine Unterdeckung, und Netzausbau wird vorgeschlagen |
| `dark-station` | eine Station ohne Messung und die Hälfte der Haushalte gemessen: nicht ermittelbar, niemand wird begrenzt |
| `blind-feeder` | präventive Steuerung und ihr Rebound |

`cargo test` rechnet jeden Tag mit vier Seeds. Geprüft wird:

- keine Begrenzung unter einer Mindestleistung;
- entlastbare Tage werden entlastet;
- ruhige Tage bleiben still;
- ein Strang unter dem FNN-Anteil begrenzt niemanden und meldet das einmal;
- präventiv höchstens zwei Stunden am Tag;
- ein Seed reproduziert sich bitgenau.

## Mit einem Mock-Haushalt entwickeln {#develop-with-a-mock-household}

Starten Sie im FMS-Checkout die Offline-Protokolldemo:

```sh
scripts/mock-hems demo
```

Die Demo findet ein LPC Controllable System, bindet es, setzt eine Begrenzung, stoppt dann die
Heartbeats und lässt die virtuelle Zeit bis in den Failsafe laufen. Der erste Lauf braucht Git,
Cargo und Internetzugang, um die gepinnten EEBUS-0.13.1-Beispiele mit dem FMS-Entwicklungspatch
zu bauen; spätere Läufe verwenden die Binaries unter `target/mock-hems/`.

### Einen echten FMS-Befehl an zwei Empfängern prüfen {#verify-a-real-fms-command-on-two-receivers}

```sh
scripts/mock-hems check
scripts/mock-hems check --peer go --json
```

Die Prüfung rechnet `cold-snap` mit Seed 1, nimmt den ersten Befehl, rechnet kW in Watt um und
behält die Dauer zwischen Ausgabe und Ablauf bei: **10.500 W für 3.600 Sekunden**. Sie sendet
den Befehl über eine simulierte Steuerbox per SHIP/TLS an lokal gestartete Rust- und Go-Peers,
mit Wegwerf-Identitäten, expliziter Peer-Vertrauensstellung und dynamischen Ports.

| Was die Prüfung beobachtet | Rust-Haushalt | Go-EVSE |
|---|---|---|
| Quittung eines befristeten Schreibvorgangs, des FMS-Befehls und der expliziten Freigabe | Schreibzähler des Senders | Schreibzähler des Senders |
| Ablauf nach einer Begrenzung von drei Sekunden | Empfänger verlässt den aktiven Zustand | Nur die Quittung wird geprüft |
| Fehlender Heartbeat und Wiederherstellung | Empfänger fällt auf 4.200 W zurück und nimmt nach Wiederverbindung 6.500 W an | Nicht geprüft |
| Schreibvorgang unter der konfigurierten Mindestleistung | Sender erhält eine Ablehnung | Beispiel genehmigt jeden Schreibvorgang |

Nach dem ersten Build dauert die vollständige Prüfung drei bis vier Minuten, weil der Rust-Lauf
auf ein echtes Heartbeat-Timeout wartet. Sie braucht Python 3.11+ und Cargo; die Go-Prüfung
braucht zusätzlich Go und baut das
[enbility-EVSE-Beispiel](https://github.com/enbility/eebus-go/tree/0aa83d264add807f8bd5f54aabd7ba82fd9e8c04/examples/evse).
Mit `--peer rust` läuft nur Rust. Eine fehlende Antwort, ein vorzeitiges Ende oder ein Timeout
lässt den Befehl fehlschlagen. Die JSON-Ausgabe trennt Protokollquittungen von lokalen
Beobachtungen am Mock. Ob sich die Leistung tatsächlich geändert hat, zeigt erst eine eigene
Messung.

### Einen interaktiven Peer koppeln {#pair-an-interactive-peer}

Für einen Netzwerktest starten Sie den Haushalt in einem Terminal:

```sh
scripts/mock-hems household
```

Die simulierte Steuerbox in einem zweiten:

```sh
scripts/mock-hems steuerbox --dial 127.0.0.1:4712 --limit 6000 --for 120
```

Die Peers lauschen auf allen Schnittstellen, kündigen sich per mDNS an und geben ihre
Zertifikatskennungen (SKIs) aus. Vergleichen Sie die SKIs, bevor Sie die Kopplung bestätigen. Der
Haushalt bildet einen Verbraucher mit 4.200 W Mindestleistung und 4.200 W Failsafe-Wert nach und
zeigt die Entscheidung und die wirksame Begrenzung. Um eine Ablehnung auszulösen, starten Sie die
Steuerbox mit `--limit 3000` neu; zur Freigabe mit `--release`. Jede Rolle hat eigene Identität
und eigenen Trust Store unter `target/mock-hems/`. Für einen weiteren Haushalt geben Sie
eigene Werte für `--state DIR`, `--name` und `--port` an.

Jeder der beiden Peers lässt sich durch eine kompatible externe LPC-Implementierung ersetzen.

## Von der Strangentscheidung zum Protokollauftrag {#from-a-feeder-decision-to-a-protocol-order}

`fms sim` vergleicht denselben Bedarf mit und ohne Steuerung. Lesen Sie Engpassminuten,
Spitzenauslastung, abgeregelte Energie und den am stärksten betroffenen Haushalt zusammen. An
`cold-snap` mit Seed 1 senkt die Steuerung die Engpassminuten von 135 auf null und die
Spitzenauslastung von 125,8 % auf 93,5 %. Sie regelt über den Strang 513,3 kWh ab, ohne eine
Begrenzung unter einer Mindestleistung.

Das Protokolllabor sendet solche Begrenzungen über Control Measures v1 an einen
Entwicklungs-MSB, prüft die fünf Minuten vom Netzzustandsergebnis bis zur Ausgabe und endet mit
einer Freigabe durch den Operator. Der Desk unterscheidet die HTTP-Quittung von der endgültigen
Antwort des MSB; ob der Strang tatsächlich entlastet wurde, zeigen erst spätere Messwerte mit
Zeitstempel.
[Peer und Controller starten](@/docs/protocol-lab.de.md#run-a-controller-and-a-development-msb) ·
[Messwertbasierte Begrenzung verwenden](@/docs/protocol-lab.de.md#rehearse-a-delayed-grid-result) ·
[Eine Begrenzung bis zur Wiederherstellung verfolgen](@/docs/protocol-lab.de.md#follow-an-automatic-limit-through-recovery)

Um zu vergleichen, wer herangezogen wird, rechnen Sie denselben Tag und Seed mit beiden
Auswahlen:

```sh
fms sim wallbox-evening --seed 1 --selection netzbereich --json > netzbereich.json
fms sim wallbox-evening --seed 1 --selection downstream --json > downstream.json
```

Beide starten von derselben ungesteuerten Basis: 50 Engpassminuten und 112,9 %
Spitzenauslastung auf L4-01.

| Ergebnis Seed 1 | Netzbereich | Downstream |
|---|---:|---:|
| Engpassminuten mit Steuerung | 0 | 0 |
| Spitzenauslastung mit Steuerung | 92,9 % | 92,9 % |
| Abgeregelte Energie, alle Haushalte | 430,4 kWh | 262,0 kWh |
| Am stärksten abgeregelter Haushalt | 23,6 kWh | 24,5 kWh |
| Verletzungen der Mindestleistung | 0 | 0 |
| Befehle Entlastung / Verlängerung / Rückführung | 147 / 230 / 267 | 102 / 83 / 151 |

Die Auswahl `downstream` regelt insgesamt 168,4 kWh weniger ab, ihr am stärksten betroffener
Haushalt gibt dafür 0,9 kWh mehr ab: ein Zielkonflikt, den Engpassminuten allein verbergen
würden.

## Eine CLS.EEDI-Zustellung prüfen {#check-a-cls-eedi-dispatch}

Starten Sie die CLS.EEDI-Geräteprüfung im Wurzelverzeichnis des Workspace. Sie verwendet ein
Backend im selben Prozess, ein simuliertes Gerät und eine virtuelle Uhr.

```sh
just cls-eedi-check
```

Der Test nimmt die erste Begrenzung von H405c aus `cold-snap` mit Seed 1. Eine synthetische
Registrierung ordnet H405c der SR-ID `C1137355923` und der Geräteroute `lab-ems-405c` zu. Der
HTTP-Router für Control Measures dekodiert den FMS-Auftrag im Prozess; die empfangende Fixture
tauscht danach kodierte CLS.EEDI-Nachrichten mit dem Simulator des lokalen Geräts aus.

| Zeit nach Ausgabe | Was die Prüfung bestätigt |
|---|---|
| 0 s | Der MSB nimmt einen Auftrag über 10,500 kW mit absolutem Ende eine Stunde später an. Seine vorläufige Antwort lässt das Ergebnis am Gerät offen. |
| 7 s | Das in Betrieb genommene Gerät erhält eine Obergrenze von 10.500 W mit 3.593 Sekunden Restlaufzeit. Eine andere Route lehnt die Zustellung ab. |
| 17 s | Nach einer verlorenen Quittung liefert dieselbe Steueranweisung die zwischengespeicherte Antwort des Geräts. Eine Zustandsabfrage meldet 3.583 Sekunden Restlaufzeit. |
| 3.600 s | Das Gerät meldet die Begrenzung zur ursprünglichen FMS-Frist als inaktiv. |

Zwei weitere Läufe prüfen, dass eine Ablehnung und eine nicht unterstützte Geräteoperation der
FMS-Nachricht und dem Ziel zugeordnet werden. Ein positives Ergebnis belegt die Annahme durch das
simulierte Gerät; die physische Umsetzung braucht unabhängig beobachtete Leistung.
[KEO CLS.EEDI 1.2.0: Leistungsbegrenzungen und Zustandsabfragen](https://github.com/KEO-cls-eedi/specification/blob/1.2.0/doc/clseedi.md)

Die MSB-Übung mit zwei Zielen koppelt die modellierte Haushaltsleistung an einzeln bestätigte
Obergrenzen. Bei denselben 35 kW zu Beginn lässt eine abgelehnte erste Begrenzung den nächsten
Summenwert bei 30,2 kW; werden beide angenommen, sind es 23,76 kW.
[Beide Läufe vergleichen](@/docs/protocol-lab.de.md#rehearse-partial-delivery-to-two-ems-targets)
