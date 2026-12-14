+++
title = "Benchmarks"
description = "FMS-Schätzung gegen AC-Lastfluss und FNN-Grenzen, Begrenzung auf gemessener FeederBW-Last, Spannungsregler als Vergleich, verdeckte Phasenüberlastung."
weight = 21

[extra]
group = "rehearse"
+++

Vier `fms bench`-Befehle und ein Test messen den Entscheidungskern an etwas, das er nicht selbst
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
  configuration          seed   current P99 (≤ 10 %)   voltage P99 (≤ 2 %)
  feeders + 15 %            1         4.17 %                0.182 %         ✓
  …
  transformer + 30 %        1         5.48 %                0.302 %         ✓
  …
  none + 70 %               1         5.92 %                0.283 %         ✓
  …
```

Der Schätzer nimmt den Leistungsfaktor 1 an. Mit `--power-factor 0.95` ist in der Referenz jede
Last induktiv; der Spannungsfehler verdoppelt sich dann etwa und bleibt weit innerhalb der Grenze.
Der Befehl endet mit 1, wenn eine Zeile die Grenze verfehlt, und ein Test hält den Schätzer an
dieselben Grenzen.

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
lädt, zieht 3,7 kW (16 A); die VDE-AR-N 4100 lässt je Kunde höchstens 4,6 kVA Unsymmetrie zu.
Schließen Installateure diese Autos ohne Phasenrotation an L1 an, tragen L1 und der Neutralleiter
den Abend, während die mittlere Phase unauffällig aussieht. `fms bench phases` baut den Strang mit
gridflow vierleitig auf (TN-C-S: ein Neutralleiter in jedem Vierleiterkabel, starr geerdet an der
Ortsnetzstation, 10 Ω an jedem Haus) und zählt die *verdeckten* Minuten: ein Leiter über seinem
Bemessungswert oder eine Spannung Leiter–Neutralleiter unter dem Band, während die mittlere Phase
im Rahmen bleibt. Der Befehl endet mit 1, wenn das FMS eine verdeckte Minute zurücklässt.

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

The FMS left hidden minutes on 2 of 2 seed(s): the balanced view does not see them.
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

`--symmetric` ist die Negativkontrolle: derselbe Tag mit jeder Last dreiphasig. Dort lässt das FMS
nichts verdeckt; ohne Steuerung kann ein Fünf-Minuten-Schritt noch durch die Eigenunsymmetrie des
Kabels kippen (ein Vierleiterkabel ist nicht verdrillt, etwa 1 % zwischen den Phasen). `--json`
ergänzt die Verdrahtung jedes Haushalts, sodass ein Ergebnis seine Konstellation nennt.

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
