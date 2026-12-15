+++
title = "Benchmarks"
description = "FMS-Schätzung gegen AC-Lastfluss, FNN-Grenzen und eine Feldstudie mit wenigen Messpunkten; Begrenzung auf gemessener FeederBW-Last; Spannungsregler als Vergleich; verdeckte Phasenüberlastung und der Phasentausch, der sie beseitigt; Day-ahead-Prognosen der Abgangslast gegen Chronos-2."
weight = 21

[extra]
group = "rehearse"
+++

Fünf `fms bench`-Befehle und zwei Tests messen den Entscheidungskern an etwas, das er nicht selbst
berechnet.

## Genauigkeit der Netzzustandsermittlung gegen die FNN-Grenzen {#grid-state-accuracy-against-the-fnn-bounds}

Der FNN-Hinweis Netzzustandsermittlung (V1.0, April 2025, §6) begrenzt das 99. Perzentil der
Minutenwerte: den Stromfehler auf 10 % des Bemessungswerts des Betriebsmittels, den
Spannungsfehler auf 2 % von U<sub>n</sub>. `fms bench accuracy` rechnet einen Referenztag in den
drei radialen Messkonfigurationen des FNN-Hinweises 2e und vergleicht jede Schätzung mit einem
AC-Lastfluss ([gridflow](https://crates.io/crates/gridflow)) desselben Strangs, mit R und X jedes
Kabels.

```console
$ fms bench accuracy --day cold-snap --seeds 3
Grid state accuracy · cold-snap · cos φ 1 · AC truth (gridflow)
  configuration          seed   current P99 (≤ 10 %)   voltage P99 (≤ 2 %)      voltage error MAE / RMSE / max
  feeders + 15 %            1         4.17 %                0.182 %         ✓     0.03 / 0.09 / 0.95 V
  …
  transformer + 30 %        1         5.48 %                0.302 %         ✓     0.07 / 0.16 / 1.20 V
  …
  none + 70 %               1         5.92 %                0.283 %         ✓     0.07 / 0.15 / 0.99 V
  …
  transformer + 12 % ¹      1         8.54 %                0.398 %         ·     0.08 / 0.20 / 1.56 V
  …
  ¹ fms, sparse: RMSE up to 0.23 V, max up to 2.10 V. Field (MSLP): RMSE 0.84–1.14 V, max 3.44–7.58 V; its single-stage LP: RMSE 1.00–1.38 V.
```

Der Schätzer nimmt den Leistungsfaktor 1 an. Mit `--power-factor 0.95` ist in der Referenz jede
Last induktiv; der Spannungsfehler verdoppelt sich dann etwa und bleibt weit innerhalb der Grenze.
Der Befehl endet mit 1, wenn eine der FNN-Konfigurationen die Grenze verfehlt, und ein Test hält
den Schätzer an dieselben Grenzen.

**Gegen ein Feldergebnis.** Die letzten Zeilen stellen fms dorthin, wo eine veröffentlichte
Feldstudie gemessen hat: ein realer dänischer Strang mit 50 Knoten (400 kVA), Spannungsmessung je
Phase an 6 von 50 Knoten, 15-Minuten-Werte, drei zurückgehaltene Knoten an vier Tagen bewertet
(arXiv 2609.29315, Tabelle 1, CC BY 4.0). fms bekommt die Ortsnetzstation und 12 % der Haushalte,
also dieselbe Dichte, und nennt den Spannungsfehler wie die Studie in Volt Leiter–Neutralleiter.
Der Vergleich gilt nur mit seinen Vorbehalten, die der Befehl mit ausgibt. Die synthetische
Referenz begünstigt fms: Ihre Lasten folgen den Profilen, die der Schätzer annimmt, der Strang ist
symmetrisch, die Zähler von fms melden Leistung statt Spannung, und jeder Knoten wird bewertet.
Maßstab auf dem Strang eines Netzbetreibers ist der Feldwert (RMSE 0,84–1,14 V). 12 % liegen unter
den 30 % des FNN: fms schätzt dort, würde aber nicht begrenzen.

## Begrenzungen auf gemessener Stranglast {#limits-on-measured-feeder-load}

[FeederBW](https://zenodo.org/records/19550073) veröffentlicht zwei Jahre Minutenmesswerte am
Abgang von 200 Niederspannungssträngen der Netze BW, mit den installierten Wärmepumpen,
Ladepunkten und PV-Anlagen jedes Strangs, aber ohne Topologie. `fms bench feeder` bemisst aus den
Stammdaten eines Strangs einen synthetischen Strang und skaliert die Grundlast der Haushalte alle
fünf Minuten so, dass der ungesteuerte Strang zieht, was an seinem Abgang gemessen wurde. Jeder
Ortstag wird mit und ohne FMS gerechnet.

```console
$ fms bench feeder --load crates/fms/tests/data/feederbw/F168.csv \
    --meta crates/fms/tests/data/feederbw/metadata.csv --transformer-kva 160 --out run/
FeederBW F168 · 7 days · real load, synthetic topology (33 households, 160 kVA)
  congested minutes       105 without FMS         0 with
  peak loading         105.7 %               92.1 %
  uncontrolled energy 1.28 × measured
  curtailed 166.6 kWh · 644 commands · floor violations 0
```

- **`run.jsonl`**: je fünf Minuten die gemessene Abgangsleistung, die Auslastung mit und ohne
  Steuerung, die niedrigste Spannung und jeden Befehl mit Begrenzung, Mindestleistung, Ursache und
  Betriebsmittel.
- **`summary.json`**: die Summen. Die Datei nennt immer `"topology": "synthetic"` und die Quelle.
- **Die Lastdatei** ist striktes CSV `timestamp_utc,p_kw`, eine Zeile je Minute, höchstens
  64 MiB, mit aufsteigenden Zeitstempeln und endlichen Werten. Die erste fehlerhafte Zeile wird
  benannt.
- **Tage**: Ein Ortstag wird gerechnet, wenn 90 % seiner Fünf-Minuten-Intervalle einen Messwert
  haben.
- **`uncontrolled_energy_ratio`**: größer als 1, wo die synthetischen Wallboxen und Wärmepumpen
  allein mehr ziehen, als am Abgang gemessen wurde. Bei F168 laden alle 14 synthetischen Wallboxen
  zur Abendspitze, während der reale Strang dann nie mehr als 49 kW zieht.
- **Bemessungswerte**: FeederBW veröffentlicht keine. `--transformer-kva` (Standard 250) legt
  fest, wie knapp der Strang bemessen ist.

Das Repository enthält eine Winterwoche (13.–19. Januar 2025) von drei Strängen (F168, F184,
F190) in `crates/fms/tests/data/feederbw/`. `scripts/feederbw-excerpt.py` schneidet andere Wochen
oder Stränge per HTTP-Range-Anfragen aus dem Zenodo-Datensatz, ohne das 1,7-GB-Archiv
herunterzuladen.

FeederBW: Treutlein et al., *Scientific Data* 13, 1283 (2026), gemessen von Netze BW,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## Ein Vergleichsmaßstab {#a-baseline-to-beat}

Der faire Vergleich ist ein Regler, der kein Netzmodell braucht. *Voltage-feedback backoff and
restoration* (VFBR, arXiv 2611.33300) liest alle 15 Minuten die niedrigste Spannung: Unter
0,95 pu setzt er ein weiteres Zehntel der Wallboxen aus, die spannungsempfindlichsten zuerst; ab
0,955 pu gibt er ein Zehntel der ausgesetzten wieder frei. Ein ausgesetzter Haushalt wird auf
seiner Mindestleistung gehalten, wie § 14a es zulässt. `fms bench baseline` rechnet jeden
Referenztag ohne Steuerung, mit VFBR und mit dem FMS, bei gleichem Bedarf und gleichem Seed:

```console
$ fms bench baseline
day                  policy  congested    band   <0.95   curtailed      kWh/min
cold-snap            none      135 min   0.0 %   0.0 %     0.0 kWh
                     vfbr      135 min   0.0 %   0.0 %     0.0 kWh            –
                     fms         0 min   0.0 %   0.0 %   513.3 kWh          3.8   ✓ fms
wallbox-evening      none       50 min   0.0 %   0.4 %     0.0 kWh
                     vfbr       20 min   0.0 %   0.4 %   109.9 kWh          3.7
                     fms         0 min   0.0 %   0.0 %   430.4 kWh          8.6   ✓ fms
…
beyond-14a           none      215 min   0.0 %   0.9 %     0.0 kWh
                     vfbr      225 min   0.0 %   0.7 %   340.0 kWh            –
                     fms       190 min   0.0 %   0.1 %   888.1 kWh         35.5   ✓ fms
…
FMS better on 4 of 8 days · baseline better on 0
```

Das Netz geht vor: Weniger Engpassminuten gewinnen, und die abgeregelte Energie entscheidet nur
bei Gleichstand, sodass kein Regler gewinnen kann, indem er nichts tut. `kWh/min` ist der Preis
jeder vermiedenen Engpassminute. VFBR sieht nur die Spannung: Eine Transformatorüberlastung bei
gesunden Spannungen (`cold-snap`) bleibt ihm verborgen, und an `beyond-14a` verschärft er den
Engpass. An `single-phase-evening` handelt keiner von beiden: Die Überlastung liegt auf einer
Phase, die keiner sieht ([unten](#a-phase-the-balanced-view-cannot-see)). Wo VFBR handelt, ist er
je Minute günstiger, weil er früh aufhört und Engpass zurücklässt. Der präventive Tag entfällt,
weil VFBR keinen präventiven Modus kennt. Der Befehl endet mit 1, wenn der Vergleichsregler einen
Tag gewinnt.

## Eine Phase, die die symmetrische Sicht nicht sieht {#a-phase-the-balanced-view-cannot-see}

Das FMS bildet einen Strang symmetrisch ab, und ebenso jede Zahl oben. Ein Auto, das einphasig
lädt, zieht 3,7 kW (16 A); die VDE-AR-N 4100 lässt je Kunde höchstens 4,6 kVA Unsymmetrie zu (⚠ aus dem Gedächtnis).
Schließen Installateure diese Autos ohne Phasenrotation an L1 an, tragen L1 und der Neutralleiter
den Abend, während die mittlere Phase unauffällig aussieht. `fms bench phases` baut den Strang mit
gridflow vierleitig auf (TN-C-S: ein Neutralleiter in jedem Vierleiterkabel, starr geerdet an der
Ortsnetzstation, 10 Ω an jedem Haus) und zählt die *verdeckten* Minuten: ein Leiter über seinem
Bemessungswert oder eine Spannung Leiter–Neutralleiter unter dem Band, während die mittlere Phase
im Rahmen bleibt. Danach schlägt er je Betriebsmittel den Phasentausch vor, den die phasenweisen
Ströme der Ortsnetzstation verlangen, und führt ihn im Modell aus. Er endet mit 1, wenn die
Ortsnetzstation eine Überlast auf nur einem Leiter sieht, die kein vorgeschlagener Phasentausch
beseitigt.

```console
$ fms bench phases --seeds 2
Phases · single-phase-evening · four-wire truth (gridflow, TN-C-S)
70 % of the cars charge on one phase at 3.7 kW, 60 % of those on L1; base load spread unevenly. Neutral earthed at each customer through 10 Ω.
Hidden: out of limits on a conductor or phase voltage while the mean phase is within. Seen by the station's per-phase current, a gateway's phase voltage, or neither.

seed run                congested   hidden  station  gateway  unseen  conductor  neutral  phase V  unbal.
1    none                  60 min   60 min   55 min    5 min   0 min    109.2 %   42.8 %    0.908   1.2 %
     fms                   60 min   60 min   55 min    5 min   0 min    109.2 %   42.8 %    0.908   1.2 %
     fms, per-phase RTU    20 min   20 min   10 min   10 min   0 min    101.7 %   42.1 %    0.919   1.1 %
     rotated, none          0 min    0 min    0 min    0 min   0 min     90.3 %   21.1 %    0.935   0.8 %
2    none                 130 min  130 min  110 min   20 min   0 min    114.7 %   61.1 %    0.887   2.1 %
     fms                  130 min  130 min  110 min   20 min   0 min    114.7 %   61.1 %    0.887   2.1 %
     fms, per-phase RTU   135 min  135 min   60 min   70 min   5 min    110.3 %   60.2 %    0.895   2.0 %
     rotated, none          0 min    0 min    0 min    0 min   0 min     85.6 %   30.4 %    0.936   0.9 %

The FMS left hidden minutes on 2 of 2 seed(s): § 14a's 4.2 kW minimum is above a single-phase car's 3.7 kW.

Rotation · proposed from the station's per-phase currents, carried out on the truth without control
1    L4-01  L1/L2/L3 109/78/75 %, 55 min phase-only  move 3 single-phase chargers off L1: 1 to L2, 2 to L3 → worst conductor 91 % in the truth ✓
2    L4-01  L1/L2/L3 115/51/78 %, 110 min phase-only  move 4 single-phase chargers off L1: 2 to L2, 2 to L3 → worst conductor 91 % in the truth ✓

⚠ engineering judgement: a single-phase charger draws 16 A (3.7 kW at 230 V); a moved charger is assumed to draw it whenever that hurts its new phase, and only in the overloaded minutes on its old one
⚠ from memory, not checked against the text: VDE-AR-N 4100 (2019) bounds single-phase connection at 4.6 kVA; the 2026 edition is unchecked
⚠ engineering judgement: the truth earths the neutral at each customer through 10 Ω.
```

Was sich über acht Seeds zeigt:

- **Das symmetrisch rechnende FMS handelt nicht.** Die mittlere Phase erreicht höchstens 78 bis
  91 %, also wird nicht begrenzt, während ein Leiter bei sieben von acht Seeds 109 bis 128 %
  erreicht: 1.060 verdeckte Minuten.
- **Die Ortsnetzstation sieht das meiste.** 66 % der verdeckten Minuten zeigen sich im
  phasenweisen Strom der Ortsnetzstation (Transformator oder ein Abgang), 31 % nur in der
  Phasenspannung eines gemessenen Haushalts, 3 % nirgends.
- **Die schlechteste Phase zu lesen reicht nicht.** Meldet die Ortsnetzstation jedes
  Betriebsmittel mit seinem höchstbelasteten Leiter (`fms, per-phase RTU`), handelt das FMS und die
  Spitze sinkt, aber die Minuten verschwinden nicht. § 14a garantiert jeder Einrichtung 4,2 kW,
  mehr als die 3,7 kW eines einphasig ladenden Autos, sodass die Begrenzung die verursachenden
  Autos nicht erreicht; nur dreiphasige Wärmepumpen geben nach, und ihre verschobene Wärme kommt
  zurück.
- **Phasenrotation hilft.** Dieselben Autos, bei der Installation reihum auf L1, L2, L3 gelegt,
  beseitigen die Überlastung bei sechs der sieben Seeds ganz ohne Steuerung (beim siebten bleibt
  eine Phasenspannung unter dem Band). Das ist eine Maßnahme zur Vermeidung von Reduzierungen
  (Anlage 1 Ziff. 7.1 c), kein Argument für einen phasenweisen Regler.
- **Die Ortsnetzstation nennt den Phasentausch.** Allein aus ihren phasenweisen Strömen schlägt fms
  die wenigsten Ladeeinrichtungen vor, die von der überlasteten Phase weg müssen, und wohin. Ziel
  sind 5 % unter dem Bemessungswert, wie bei einer Reduzierung nach § 14a (11 Betriebsmittel auf
  acht Seeds, je 2 bis 10 Ladeeinrichtungen). Im Modell ausgeführt, entlasten alle 11. Ohne diesen
  Abstand blieb eines überlastet, weil nicht alle verlegten Ladeeinrichtungen in den überlasteten
  Minuten luden. Genau diese Annahme gibt das Ergebnis mit aus.

`--symmetric` ist die Negativkontrolle: derselbe Tag mit jeder Last dreiphasig. Dort lässt das FMS
nichts verdeckt, und die Ortsnetzstation schlägt nichts vor; ohne Steuerung kann ein
Fünf-Minuten-Schritt noch durch die Eigenunsymmetrie des Kabels kippen (ein Vierleiterkabel ist
nicht verdrillt, etwa 1 % zwischen den Phasen). `--json` ergänzt die Verdrahtung jedes Haushalts
und jeden Vorschlag der Ortsnetzstation mit seiner Prüfung, sodass ein Ergebnis seine
Konstellation nennt. `--export DIR` schreibt die Ströme der Ortsnetzstation je Seed als CSV, das
`fms rotation` liest.

### Auf den Stationsdaten eines Netzbetreibers {#on-an-operators-station-data}

`fms rotation DATEI` liest, was eine Ortsnetzstation je Phase meldet, als CSV
`timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a`, und bewertet jedes Betriebsmittel. Es
bleibt im Bemessungswert, oder § 14a sieht es (die mittlere Phase erreicht den Auslöser des
Regelwerks, 90 %, und fms handelt), oder die Überlast liegt nur auf einem Leiter: ein Leiter über
seinem Bemessungswert, während die mittlere Phase unter dem Auslöser bleibt. Dann schlägt fms die
wenigsten einphasigen Ladeeinrichtungen vor, die von der Phase mit dem größten Überschuss weg
müssen, verteilt auf die beiden anderen so, dass der schlechteste Leiter am niedrigsten bleibt.
Überlastete Messwerte müssen danach höchstens 95 % des Bemessungswerts erreichen, der Abstand des
Regelwerks, und eine aufnehmende Phase muss in jedem Messwert darunter bleiben. Reichen zwölf
Ladeeinrichtungen nicht, schlägt fms Netzausbau vor.

```console
$ fms rotation station-seed6.csv
station      asset         rated  phase-only      peak L1 / L2 / L3    mean  measure
ONS          T1            577 A     150 min        121 / 72 / 68 %    85 %  rotate: move 10 single-phase chargers off L1: 1 to L2, 9 to L3 → 93.2 %
ONS          L1-01         274 A       0 min         48 / 37 / 36 %    40 %  none needed
…
ONS          L4-01         274 A     150 min        127 / 75 / 53 %    81 %  rotate: move 6 single-phase chargers off L1: 6 to L3 → 91.8 %
```

`--format markdown` schreibt den Eintrag nach Ziff. 7.1 c (Netzoptimierung: Phasentausch) auf
Deutsch für die Dokumentation der Maßnahmen, `--format json` die Bewertungen mit den Annahmen. Der
Befehl endet mit 1, wenn ein Betriebsmittel eine Netzmaßnahme braucht. Er schlägt vor; er sendet
nichts.

## Day-ahead-Last eines Strangs gegen ein offenes Basismodell {#day-ahead-feeder-load-against-an-open-foundation-model}

Eine Engpassanfrage (Spec 040) und die präventive Steuerung stützen sich beide auf eine
Day-ahead-Prognose der Abgangslast. `fms bench forecast` rechnet sie mit
[probcast](https://crates.io/crates/probcast) nach: erstellt um 10:00 am Vortag aus dem, was bis
dahin gemessen ist, bewertet über die Dezile mit dem Weighted Interval Score und, weil es einer
Engpassanfrage um die Spitze geht, mit dem Fehler des Medians an der gemessenen Tagesspitze. Beide
Maße werden gepaart gegen das offene Modell gerechnet, mit einem 95-%-Intervall aus
Tages-Resamples; daneben steht die Abdeckung des 80-%-Intervalls jedes Modells.

Stand der Technik auf diesen Strängen ist Chronos-2 mit Wetterdaten: Auf allen 200 Strängen von
FeederBW schlägt es jedes trainierte Vergleichsmodell (Kaas et al.,
[arXiv 2607.01966](https://arxiv.org/abs/2607.01966)). fms darf es nicht in den Steuerungspfad
nehmen (Anfragen und Begrenzungen werden deterministisch berechnet, ohne KI). Die eigene Prognose von
fms, `fms`, bleibt deshalb ein Modell, das ein Planer lesen kann, in drei Schichten:

1. **Kalenderprofil** (`fms-profile`): je Viertelstunde der Median derselben Ortszeit an den
   Tagen gleicher Art der letzten vier Wochen (Werktag; Samstag; Sonntag oder Feiertag).
2. **Wetter und Fortbestand** (`--weather`): Kleinste Quadrate über die eigenen Fehler des Profils
   der bis zu acht letzten Wochen ergeben einen Versatz, wie der Fehler am Morgen des Erstellungstags
   fortbesteht, und je Sechs-Stunden-Block kW je K und je 100 W/m² Abweichung vom Wetter seiner
   Tage. Die Quantile kommen aus dem, was der korrigierte Median noch verfehlte.
3. **Konforme Rekalibrierung** (`Conformal` von probcast, mit adaptiver Nachführung) auf seinen
   Prognosen der letzten 14 vollständig gemessenen Tage, jede zu ihrem eigenen
   Erstellungszeitpunkt nachgerechnet, sodass das 80-%-Intervall etwa 80 % abdeckt und einer
   wandernden Jahreszeit folgt.

Mit `--weather` liest jedes Modell das Wetter über die Kovariaten von probcast, sieht also nur, was
zu seinem Erstellungszeitpunkt verfügbar war, und Hongs Vanilla-Regression (`vanilla` von
probcast, bei weniger als einem Jahr `pooled-vanilla`) kommt als klassisches Wettermodell zum
Vergleich hinzu.

Chronos-2 rechnet mit demselben Stichzeitpunkt über `scripts/chronos-baseline.py`, mit
`--weather` mit derselben Temperatur und Einstrahlung als vergangene und künftige Kovariaten.

```console
$ fms bench forecast --load F168-15min.csv --load F184-15min.csv --load F190-15min.csv \
    --weather F168-weather.csv --weather F184-weather.csv --weather F190-weather.csv \
    --open-model F168-chronos2-weather.csv --open-model F184-chronos2-weather.csv --open-model F190-chronos2-weather.csv
Feeder load forecast · day-ahead, issued 10:00 · 2024-12-23 to 2025-01-19 · 3 feeders · probcast
Loss relative to open-model (lower is better; 95 % interval from 200 paired day resamples). WIS over deciles; peak: the median's error at the observed daily maximum. Alarm F1: hours above 40 % of the feeder's maximum, alarmed by the median / the 90 % quantile (higher is better).

  model                   days  WIS                    peak error                alarm F1  80 % cover
  open-model                84  1.000 (1.000–1.000)    1.000 (1.000–1.000)    0.87 / 0.84       78 %
  fms                       84  1.114 (1.068–1.168)    0.945 (0.877–1.022)    0.85 / 0.83       78 %
  climatology               84  1.294 (1.201–1.385)    1.121 (1.040–1.194)    0.77 / 0.80       72 %
  fms-profile               84  1.332 (1.240–1.422)    1.053 (0.975–1.138)    0.77 / 0.80       70 %
  calendar-climatology      84  1.342 (1.247–1.448)    1.083 (0.997–1.153)    0.77 / 0.80       64 %
  pooled-vanilla            84  1.411 (1.264–1.556)    0.910 (0.817–1.021)    0.82 / 0.81       67 %
  naive-week                77  1.671 (1.520–1.865)    1.207 (1.045–1.389)              –       77 %
  naive-two-day             77  1.747 (1.622–1.902)    1.231 (1.041–1.367)              –       74 %
  Feeder-days not forecast: naive-two-day 7, naive-week 7. --json gives each reason.
  Alarm F1 leaves out 33 hour windows with a missing quarter hour.
  Peak scores leave out 7 feeder-days with a missing quarter hour.

fms does not beat the open model: it loses (WIS relative to it 1.114 (1.068–1.168)).
At the daily peak: fms does not beat the open model: no significant difference (peak error relative to it 0.945 (0.877–1.022)).
Weather: FeederBW's DWD ICON at 1–3 h lead, better than a day-ahead forecast would be; an upper bound for every model that reads it. vanilla: Hong's weather regression (pooled-vanilla, without month terms, on less than a year). Holidays: Baden-Württemberg's.
fms is not first on this board.
```

Auf neun Winterwochen FeederBW (28 bewertete Tage, Weihnachten eingeschlossen), mit demselben
Wetter für beide:

| | WIS gegen Chronos-2 | Spitzenfehler gegen Chronos-2 | 80-%-Abdeckung |
|---|---|---|---|
| Ohne Wetter | fms 1,009 (0,959–1,061): kein signifikanter Unterschied | 0,933 (0,871–1,011) | fms 77 %, Chronos-2 74 % |
| Mit Wetter | fms 1,114 (1,068–1,168): Chronos-2 gewinnt | 0,945 (0,877–1,022) | fms 78 %, Chronos-2 78 % |

Das Wetter entscheidet, wie AI20 sagt: Es bringt Chronos-2 etwa ein Viertel vor jedes Modell, das
nur Kalender und Vergangenheit liest, und die eigene Korrektur von fms schließt davon etwa zwei
Drittel (1,332 → 1,114). An der Tagesspitze, um die es einer Engpassanfrage geht, ist fms mit und
ohne Wetter nicht schlechter. Das verbleibende Zehntel beim WIS ist der gemessene Preis dafür, im
Steuerungspfad erklärbar zu bleiben.

Die Fenster (Profil über vier Wochen, Anpassung über bis zu acht Wochen) wurden auf diesen drei
Strängen gewählt. Auf zehn Strängen, die sie nie gesehen haben, dem Test-Split von FeederBW
F161–F171 ohne F168, mit demselben Wetter für beide (`scripts/feederbw-excerpt.py --feeders=…`):

| Zehn zurückgehaltene Stränge, mit Wetter | WIS gegen Chronos-2 | Spitzenfehler gegen Chronos-2 |
|---|---|---|
| fms | 1,010 (0,959–1,061): kein signifikanter Unterschied | 0,846 (0,778–0,923): fms gewinnt |

Messlücken sind Alltag: F170 fehlt an der Hälfte seiner Tage eine Viertelstunde. Die
Rekalibrierung zählt einen Tag mit mindestens 95 % gemessener Viertelstunden. Bleiben so weniger
als 14 Tage in den letzten 21, prognostiziert fms ohne Rekalibrierung, und der Bench zählt diese
Strang-Tage.

Das Wetter von FeederBW ist eine Prognose mit 1–3 h Vorlauf (Kaas et al., Abschn. 4.1),
beide Wetterzeilen sind also Obergrenzen; eine echte Day-ahead-Prognose ist verrauschter, und
verrauschte Kovariaten schaden Chronos-2 mehr als einfacheren Modellen
([arXiv 2610.07232](https://arxiv.org/abs/2610.07232)). Der Befehl endet mit 1, wenn das
WIS-Intervall von fms nicht ganz unter dem des offenen Modells liegt.

Zwei weitere Spalten und Zeilen runden die Rangliste ab:

- **Alarm-F1** folgt Kaas et al.: Ein Alarm ist eine Stunde, deren gleitender Mittelwert 40 % des
  Strangmaximums übersteigt, ausgelöst vom Median oder vom 90-%-Quantil. Mit Wetter erreicht
  Chronos-2 0,87 / 0,84 und fms 0,85 / 0,83. Ohne Wetter liegen alle Modelle bei 0,77–0,79.
  Stundenfenster mit fehlender Viertelstunde bleiben außen vor und werden gezählt.
- **Hongs Vanilla-Regression** (die Referenz von GEFCom 2012) ist das Wetter-Vergleichsmodell. Bei
  weniger als einem Jahr Historie nutzt die Rangliste ihre gepoolte Form ohne Monatsterme, weil
  ein kaum gesehener Monat das kubische Polynom extrapolieren lässt. Beim WIS ist sie Letzte
  (1,411), hat aber den besten Spitzenfehler (0,910, nicht signifikant).

Das Repository enthält den 15-Minuten-Auszug, das Wetter von FeederBW und beide Sätze
aufgezeichneter Prognosen von Chronos-2 in `crates/fms/tests/data/feederbw/` (`F<n>-15min.csv`,
`F<n>-weather.csv`, `F<n>-chronos2.csv`, `F<n>-chronos2-weather.csv`), sodass beide Ranglisten ohne
torch nachrechenbar sind. `--json` enthält beide Ranglisten, die Abdeckung jedes Modells und jeden
Strang-Tag, den ein Modell nicht prognostizieren konnte, mit dem Grund.

## Die Entscheidung liest nur bezogene Größen {#the-decision-reads-per-unit-values-only}

`Topology` bezieht einen Strang einmal auf die Basis seines Transformators (S = Bemessungsleistung,
V = Nennspannung, Z = V²/S). Nur bezogene Größen erreichen die Entscheidung. Ein Test rechnet fünf
Referenztage auf demselben Strang, angegeben bei 0,4, 0,69 und 20 kV mit jedem Ohm im Verhältnis V²
skaliert. Befehle, Begrenzungen, Alarme und ihre Zeitpunkte sind gleich, und aufgezeichnete
Schätzungen stimmen auf neun Stellen überein. Die Parameter des Regelwerks sind Anteile des
Bemessungswerts oder von U<sub>n</sub>, also passt ein Regelwerk für jeden Strang. Normierung hat in
arXiv 2612.16236 einen Spannungsregler zwischen Netzen übertragbar gemacht. Nur die Haushaltsseite
bleibt in Kilowatt, weil die 4,2 kW von § 14a eine gesetzliche Größe sind, kein Anteil.

```console
$ cargo test --release -p fms-core --features sim --lib per_unit
```

## Der Spielraum gegen einen AC-Lastfluss {#the-envelope-against-an-ac-power-flow}

Das FMS entscheidet auf LinDistFlow. Wie viel Leistung ein Knoten zusätzlich aufnehmen kann, bevor
eine Spannung oder ein Bemessungswert greift, sein *Spielraum*, wird an den Referenzsträngen gegen
den AC-Spielraum von gridflow geprüft. Bei 0,92 pu greift die thermische Grenze, und beide stimmen
auf 0,02 % überein. Bei 0,95 pu, wo die Spannung greift, ist LinDistFlow um bis zu 2,4 % zu
optimistisch, innerhalb der 3 %, die der Test zulässt, und innerhalb des eigenen Abstands des FMS
unterhalb der Auslöseschwelle.

```console
$ cargo test --release -p fms-core --features sim --test envelope -- --nocapture
```
