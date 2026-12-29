+++
title = "Benchmarks"
description = "FMS gemessen an AC-Lastfluss, FNN-Genauigkeitsgrenzen, echten Daten (FeederBW, WPuQ), einem Spannungsregler und Chronos-3, mit Befehlen zum Nachrechnen."
weight = 21

[extra]
seo_title = "Benchmarks: Netzzustand, Lastprognose und Phasenüberlastung"
group = "rehearse"
+++

Acht `fms bench`-Befehle und zwei Tests messen den Entscheidungskern an etwas, das er nicht selbst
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
  feeders + 15 %            1         4.17 %                0.171 %         ✓     0.03 / 0.09 / 0.99 V
  …
  transformer + 30 %        1         5.41 %                0.285 %         ✓     0.06 / 0.14 / 1.20 V
  …
  none + 70 %               1         5.86 %                0.283 %         ✓     0.06 / 0.15 / 0.99 V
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
                     fms         0 min   0.0 %   0.0 %   510.1 kWh          3.8   ✓ fms
wallbox-evening      none       50 min   0.0 %   0.4 %     0.0 kWh
                     vfbr       20 min   0.0 %   0.4 %   109.9 kWh          3.7
                     fms         0 min   0.0 %   0.1 %   413.3 kWh          8.3   ✓ fms
…
beyond-14a           none      215 min   0.0 %   0.9 %     0.0 kWh
                     vfbr      225 min   0.0 %   0.7 %   340.0 kWh            –
                     fms       190 min   0.0 %   0.1 %   888.1 kWh         35.5   ✓ fms
…
FMS better on 4 of 9 days · baseline better on 0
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
im Rahmen bleibt. Danach plant er aus den phasenweisen Strömen der
Ortsnetzstation und der Phase jeder Ladeeinrichtung einen
[Phasentausch](@/docs/phase-rotation.de.md) und führt ihn im Modell aus. Er endet mit 1, wenn danach
eine Überlast auf nur einem Leiter bleibt.

```console
$ fms bench phases --seeds 2
Phases · single-phase-evening · four-wire truth (gridflow, TN-C-S)
70 % of the cars charge on one phase at 3.7 kW, 60 % of those on L1; base load spread unevenly. Neutral earthed at each customer through 10 Ω.
Hidden: out of limits on a conductor or phase voltage while the mean phase is within. Seen by the station's per-phase current, a gateway's phase voltage, or neither.

seed run                congested   hidden  station  gateway  unseen  conductor  neutral  phase V  unbal.
1    none                  55 min   55 min   55 min    0 min   0 min    109.2 %   42.8 %    0.908   1.2 %
     fms                   55 min   55 min   55 min    0 min   0 min    109.2 %   42.8 %    0.908   1.2 %
     fms, per-phase RTU    10 min   10 min   10 min    0 min   0 min    101.7 %   42.1 %    0.919   1.1 %
     rotated, none          0 min    0 min    0 min    0 min   0 min     90.3 %   21.1 %    0.935   0.8 %
2    none                 110 min  110 min  110 min    0 min   0 min    114.7 %   61.1 %    0.887   2.1 %
     fms                  110 min  110 min  110 min    0 min   0 min    114.7 %   61.1 %    0.887   2.1 %
     fms, per-phase RTU    70 min   70 min   60 min    0 min  10 min    110.3 %   60.2 %    0.895   2.0 %
     rotated, none          0 min    0 min    0 min    0 min   0 min     85.6 %   30.4 %    0.936   0.9 %

The FMS left hidden minutes on 2 of 2 seed(s): § 14a's 4.2 kW minimum is above a single-phase car's 3.7 kW.

Rotation · planned from the station's per-phase currents and each charger's phase, carried out on the truth without control
1    L4-01  L1/L2/L3 109/78/75 %, 55 min phase-only  move H401b L1→L2, H401c L1→L3, H402a L1→L3
            → 91/84/87 %, 0 min phase-only ✓
2    L4-01  L1/L2/L3 115/51/78 %, 110 min phase-only  move H401b L1→L2, H403a L1→L2, H403b L1→L2, H404b L1→L2
            → 89/70/78 %, 0 min phase-only ✓

⚠ engineering judgement: a single-phase charger draws 16 A (3.7 kW at 230 V); a moved charger is assumed to draw it whenever that hurts its new phase, and only in the overloaded minutes on its old one
⚠ from grid operators' summaries, not the text itself: VDE-AR-N 4100 bounds single-phase connection at 4.6 kVA and since 2026 asks for alternating phases from a site's second charger on
⚠ engineering judgement: the truth earths the neutral at each customer through 10 Ω.
```

Was sich über acht Seeds zeigt:

- **Das symmetrisch rechnende FMS handelt nicht.** Die mittlere Phase erreicht höchstens 78 bis
  91 %, also wird nicht begrenzt, während ein Leiter bei sieben von acht Seeds 109 bis 128 %
  erreicht: 825 verdeckte Minuten.
- **Die Ortsnetzstation sieht das meiste.** 84 % der verdeckten Minuten zeigen sich im
  phasenweisen Strom der Ortsnetzstation (Transformator oder ein Abgang), 16 % nur in der
  Phasenspannung eines gemessenen Haushalts.
- **Die schlechteste Phase zu lesen reicht nicht.** Meldet die Ortsnetzstation jedes
  Betriebsmittel mit seinem höchstbelasteten Leiter (`fms, per-phase RTU`), handelt das FMS und die
  Spitze sinkt, aber die meisten Minuten bleiben. § 14a garantiert jeder Einrichtung 4,2 kW, mehr
  als die 3,7 kW eines einphasig ladenden Autos, sodass die Begrenzung die verursachenden Autos
  nicht erreicht; nur dreiphasige Wärmepumpen geben nach, und ihre verschobene Wärme kommt zurück.
- **Reihum anschließen hilft.** Dieselben Autos, bei der Installation reihum auf L1, L2, L3 gelegt,
  hinterlassen bei keinem Seed eine verdeckte Minute, ganz ohne Steuerung. Das ist eine Maßnahme zur
  Vermeidung von Reduzierungen (Anlage 1 Ziff. 7.1 c), kein Argument für einen phasenweisen Regler.
- **Wenige nachträglich verlegen hilft auch.** Der Plan verlegt 3 bis 10 Ladeeinrichtungen je
  Station und entlastet im Modell alle 11 überlasteten Betriebsmittel. Sein Ziel sind 95 % des
  Bemessungswerts; ein Betriebsmittel endet bei 99,5 %, weil nicht alle verlegten
  Ladeeinrichtungen in den überlasteten Minuten luden. Genau diese Annahme gibt das Ergebnis mit aus.

`--symmetric` ist die Negativkontrolle: derselbe Tag mit jeder Last dreiphasig. Dort lässt das FMS
nichts verdeckt, und kein Phasentausch wird geplant; ohne Steuerung kann ein
Fünf-Minuten-Schritt noch durch die Eigenunsymmetrie des Kabels kippen (ein Vierleiterkabel ist
nicht verdrillt, etwa 1 % zwischen den Phasen). `--json` ergänzt die Verdrahtung jedes Haushalts
und den Plan mit seiner Prüfung, sodass ein Ergebnis seine Konstellation nennt. `--export DIR`
schreibt die Ströme der Ortsnetzstation vor und nach dem Tausch und das Register der
Ladeeinrichtungen: die Dateien, die `fms rotation` liest.

## Gemessene Haushalte {#measured-households}

Die Referenztage ziehen ihre Lasten aus den Profilen, die der Schätzer annimmt. `fms bench households`
nimmt Lasten, die kein Profil kennt: 33 Einfamilienhäuser mit Wärmepumpe, je Phase gemessen in einem
Dorf in Niedersachsen, und die Spannung an ihrem Transformator
([WPuQ](https://zenodo.org/records/5642902)). Sie hängen am synthetischen Vierleiterstrang, weil der
Datensatz seine Kabel nicht beschreibt.

```console
$ fms bench households households.csv --source "WPuQ, Zenodo 5642902, CC BY 4.0"
Measured households · 33 houses behind 96 connections · 1344 steps of 15 min
Loads and busbar voltage: WPuQ, Zenodo 5642902, CC BY 4.0. The feeder's topology is synthetic (seed 1); the truth is four-wire (gridflow).
The profiles have never seen these houses. Errors in volts, phase to neutral: mean absolute / RMS / P99 / largest.

  metering             against the mean phase     against each phase         at the customer's meter    … with the busbar read     P99 current
  transformer, 30 %    0.20 / 0.29 / 0.97 / 2.23  0.33 / 0.48 / 1.65 / 4.28  1.78 / 2.12 / 4.60 / 6.57  0.67 / 0.82 / 2.11 / 4.44        7.8 %
  feeder heads, 15 %   0.11 / 0.22 / 1.08 / 2.39  0.30 / 0.44 / 1.59 / 4.51  1.80 / 2.13 / 4.59 / 6.54  0.65 / 0.79 / 2.03 / 4.66        8.6 %

At the customer's meter the busbar moves as the station measured it. Told nothing, the estimator holds it at 230 V; told the three phase voltages (class 0.5), it follows.
  phase voltages 0.972 to 1.011 p.u. below a nominal busbar · unbalance up to 0.4 % (EN 50160: 2 %)

…
```

Vier Fehler, weil eine einzige Zahl die anderen verbergen würde:

- **Gegen die gemittelte Phase** 0,29 V RMS: das, was das symmetrische Modell zu schätzen behauptet.
- **Gegen jede Phase** 0,48 V: Ein Haus hängt an einer Phase, nicht am Mittelwert.
- **Am Zähler des Kunden** 2,12 V: Das Mittelspannungsnetz bewegt die Sammelschiene, und ein
  Schätzer, der davon nichts erfährt, hält sie auf 230 V.
- **Mit gelesener Sammelschiene** 0,82 V: die drei Leiterspannungen der Station mit dem Fehler eines
  Zählers der Klasse 0,5. Diese Zahl gehört neben eine Feldstudie (RMSE 0,84–1,14 V).

Spannungsbedingte Begrenzungen gehen deshalb von der Sammelschiene aus, wo die Station sie misst.
Verlässt ein Knoten 230 V ± 10 %, meldet das FMS `voltage-band`. [Das Spannungsband](@/docs/grid-state.de.md#voltage-band)

Der Stromfehler bleibt am 99. Perzentil innerhalb der 10 % des FNN. Der Auszug umfasst den
10.–23. Februar 2020 und liegt in `crates/fms/tests/data/wpuq/`.

WPuQ: Schlemminger et al., *Scientific Data* 9, 56 (2022),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## Fehler, die die Sicherung nicht sieht {#faults}

Eine Überlastschätzung darf nicht mit Schutztechnik verwechselt werden. `fms bench faults` legt den
schwächsten einpoligen Fehler an das Ende jedes Abgangs (IEC 60909), gespeist vom Netz oder allein
von Wechselrichtern, und fragt zweierlei: Schmilzt die Sicherung, und hielte das FMS den Fehler für
Last?

```console
$ fms bench faults
Faults · one phase to neutral at each branch's end · seed 1
Smallest current by IEC 60909-0 (gridflow; c = 0.90, 80 °C). Seen: the mean phase, which is all a balanced instrument reports.
⚠ from memory, not checked against the text: a gG fuse needs about 1.6 times its rating to melt at all; whether it clears in time is another question.

  source             end      fuse       rated    fault     seen
  grid, bolted       B1N08    L1-01      274 A    874 A    106 %  the fuse melts
  …
  grid, 0.5 Ω        B1N08    L1-01      274 A    285 A     35 %  the fuse holds; fms sees no congestion
  grid, 0.5 Ω        B2N08    L2-01      274 A    295 A     36 %  the fuse holds; fms sees no congestion
  …
  inverters, 0.5 Ω   B4N09    L4-01      274 A    243 A     30 %  the fuse holds; fms sees no congestion

8 of 16 faults leave the fuse whole. fms is no protection: it neither detects a fault nor clears one.
```

Die Hälfte der sechzehn Fehler, die über 0,5 Ω, lässt die 274-A-Sicherung heil, und in einer
symmetrischen Messung sehen sie aus wie ein gewöhnlicher Abend. Das FMS schweigt, wie es soll: Es
erkennt keinen Fehler und schaltet keinen ab. Der Befehl endet mit 1, wenn ein solcher Fehler je eine
Begrenzung auslösen würde. Der Tag `voltage-dip` prüft den Nachbarfall, dass alle Wechselrichter
zugleich ausfallen: Der wahre Messwert der Station widerspricht allen Profilen. Weiß das FMS, wie weit
die Sonnenprognose für alle Dächer zugleich danebenliegen kann, folgt es dem Messwert; ohne diese
Angabe weist es ihn als fehlerhaft zurück. In beiden Fällen begrenzt es niemanden.

## Eine Betriebshülle für den Aggregator {#operating-envelopes}

Eine Flexibilitätsanfrage sagt, was das Netz braucht. Sie sagt nicht, was die Autos danach dürfen, und
die nachgeholte Energie kann genau den Strang überlasten, den die Anfrage schützte. Eine Betriebshülle
sagt es. Als **Box** ist sie eine Zahl je Anschluss, gültig, was immer die Nachbarn tun. Als
**Polytop** ist sie die Menge der Grenzen des Strangs selbst, ein Koeffizient je Anschluss und Grenze;
ein Aggregator darf dann den Platz nutzen, den andere Phasen frei lassen.

```console
$ fms bench envelope
Operating envelopes · an estate charging on single phases · box against polytope
At 19:00, an aggregator's requests at random: the share of the power each envelope lets through, and points an exact four-wire power flow finds over a limit.

  seed   cars  limits       box   polytope  requests   unsafe
  1        38      14    85.5 %     99.3 %       198        0
  2        35      12    71.1 %     96.5 %       195        0
  3        32       4    97.8 %    100.0 %       197        0

The evening · the station asks for at most 50 % of the transformer, 18:00 to 20:00
Delivered against requested energy, intervals below 0.9 of the request, and what came back above the baseline by midnight (arXiv 2612.21909, Eqs. 65–69).

  seed  envelope    congested    peak requested delivered  short tracking   rebound   unserved
  …
  2     no request    135 min   141 %         –         –      –        –         –    103 kWh
        none          135 min   160 %   118 kWh      96 %      0   2.5 kW    74 kWh    141 kWh
        box             0 min    78 %   118 kWh      96 %      0   2.3 kW    38 kWh    262 kWh
        polytope        0 min    97 %   118 kWh      96 %      0   2.5 kW    70 kWh    185 kWh
  …
```

Auf 20 Strängen lässt das Polytop 91 bis 100 % einer zufälligen Anfrage durch, die Box 60 bis 98 %.
Beide halten jeden Abend engpassfrei; ohne Hülle entstehen bis zu 270 Engpassminuten. **Delivered**,
**short** und **rebound** folgen arXiv 2612.21909: die gegen die Baseline gelieferte Energie, die
Intervalle mit weniger als 0,9 der Anfrage (keines bis zwei je Abend) und was danach über der Baseline
zurückkommt.

Die Grenzen stammen aus den Sensitivitäten von gridflow und werden eingezogen, bis eine exakte
Vierleiter-Lastflussrechnung am schlechtesten Punkt jeder Grenze 1 % Abstand hält. Das ist eine
Prüfung, kein Beweis: Danach werden frische Anfragen probiert und gezählt, 0 von rund 3.900 waren
unsicher. Bei einer unsicheren endet der Befehl mit 1. `--export DIR` schreibt die Hülle von 19:00 Uhr
als JSON. `fmsd` versendet keine Hüllen, und keine Begrenzung nach § 14a wird aus einer
abgeleitet. Die Grenzen gelten für ladende Autos, nicht für Einspeisung.

## Day-ahead-Last eines Strangs gegen ein offenes Basismodell {#day-ahead-feeder-load-against-an-open-foundation-model}

Eine Engpassanfrage und die präventive Steuerung stützen sich beide auf eine Day-ahead-Prognose der
Abgangslast. `fms bench forecast` rechnet sie mit [probcast](https://crates.io/crates/probcast) nach:
erstellt um 10:00 am Vortag aus dem, was bis dahin gemessen ist, bewertet über die Dezile mit dem
Weighted Interval Score (WIS) und mit dem Fehler des Medians an der Tagesspitze. Beide Maße werden
gepaart gegen das offene Modell gerechnet, mit einem 95-%-Intervall aus Tages-Resamples.

Zu schlagen ist Chronos-3 (Amazon, Apache-2.0). In den Steuerungspfad darf es nicht, denn Anfragen und
Begrenzungen werden deterministisch berechnet, ohne KI. Die eigene Prognose von fms bleibt ein Modell,
das ein Planer lesen kann:

1. **Kalenderprofil** (`fms-profile`): je Viertelstunde der Median derselben Ortszeit an den Tagen
   gleicher Art der letzten vier Wochen (Werktag; Samstag; Sonntag oder Feiertag).
2. **Korrektur**: Kleinste Quadrate über die eigenen Fehler des Profils aus bis zu acht Wochen. Sie
   liest den Fehler von heute Morgen, den des letzten vollständigen Tages und den der letzten Woche
   und mit `--weather` je Sechs-Stunden-Block kW je K und je 100 W/m².
3. **Konforme Rekalibrierung** (`Conformal` von probcast): auf den eigenen Prognosen der letzten 14
   gemessenen Tage, sodass das 80-%-Intervall etwa 80 % abdeckt.

**Das Ergebnis: Chronos-3 prognostiziert besser, und das Intervall von fms ist ehrlich.** Auf
37 Strängen, an denen keine Konstante gewählt wurde, vom 24. Februar bis 23. März 2025, mit demselben
Wetter für beide:

| 37 zurückgehaltene Stränge, mit Wetter | WIS im Verhältnis | Spitzenfehler im Verhältnis |
|---|---|---|
| fms gegen Chronos-3 base | 1,129 (1,101–1,155): Chronos-3 gewinnt | 1,008 (0,967–1,046): kein signifikanter Unterschied |
| fms gegen Chronos-3 tiny | 1,053 (1,017–1,092): Chronos-3 gewinnt | 0,965 (0,924–1,000) |
| fms gegen denselben Tag der Vorwoche | 0,597 | |

Diese Intervalle behandeln Tage als unabhängig. Die Tafel unten berücksichtigt abhängige Tage, was sie
verbreitert; der Vorsprung von tiny (1,017) hält dann vielleicht nicht. Die 37 Netze liegen nicht im
Repository.

Das 80-%-Intervall von fms deckt mit Wetter 80,0 % der Viertelstunden ab, ohne Wetter 79,7 %. Die 13 %
beim WIS sind der gemessene Preis einer Prognose, die man lesen und nachrechnen kann.

```console
$ fms bench forecast --load F168-15min.csv --load F184-15min.csv --load F190-15min.csv \
    --weather weather-day-ahead.csv \
    --open-model F168-chronos3-weather.csv --open-model F184-chronos3-weather.csv --open-model F190-chronos3-weather.csv
Feeder load forecast · day-ahead, issued 10:00 · 2025-02-24 to 2025-03-23 · 3 feeders · probcast
Loss relative to open-model (lower is better; 95 % interval that allows for dependent days). WIS over deciles; peak: the median's error at the observed daily maximum. Alarm F1: hours above 40 % of the feeder's maximum, alarmed by the median / the 90 % quantile (higher is better).

  model                   days  WIS                    peak error                alarm F1  80 % cover
  open-model                84  1.000 (1.000–1.000)    1.000 (1.000–1.000)    0.73 / 0.59       86 %
  fms                       84  1.243 (1.108–1.394)    1.092 (0.962–1.240)    0.67 / 0.57       81 %
  naive-two-day             82  1.681 (1.532–1.845)    1.182 (0.837–1.671)              –       80 %
  climatology               84  1.873 (1.277–2.748)    0.923 (0.695–1.225)    0.61 / 0.46       65 %
  fms-profile               84  1.956 (1.305–2.930)    0.877 (0.628–1.224)    0.59 / 0.45       65 %
  pooled-vanilla            84  2.000 (1.425–2.809)    1.348 (1.075–1.690)    0.64 / 0.55       68 %
  calendar-climatology      84  2.042 (1.330–3.137)    0.775 (0.566–1.060)    0.58 / 0.46       58 %
  naive-week                79  2.624 (2.168–3.176)    1.512 (1.025–2.232)              –       72 %
  Feeder-days not forecast: naive-two-day 2, naive-week 5. --json gives each reason.
  Alarm F1 leaves out 10 hour windows with a missing quarter hour.
  Peak scores leave out 2 feeder-days with a missing quarter hour.

fms does not beat the open model: it loses (WIS relative to it 1.243 (1.108–1.394)).
At the daily peak: fms does not beat the open model: no significant difference (peak error relative to it 1.092 (0.962–1.240)).
Weather: as forecast, each value hidden until it was available; every model reads the same. vanilla: Hong's weather regression (pooled-vanilla, without month terms, on less than a year). Holidays: Baden-Württemberg's.
fms is not first on this board.
```

Diese drei Stränge liegen im Repository; die Rangliste ist also ohne torch nachrechenbar. Für fms sind
sie schwerer als die 37: Es verliert mit Wetter um 24 % und ohne um 40 %.
In der Spitze ist der Unterschied beide Male nicht signifikant (1,092 und 1,155). Das reine Profil hat hier den kleineren Spitzenfehler, deckt aber nur 65 % ab.

**Was den Vergleich fair macht**

- **Wetter, wie es bekannt war.** `scripts/day-ahead-weather.py` holt die ICON-EU-Prognose des DWD
  aus dem Lauf von etwa einem Tag zuvor (Archiv früherer Läufe von Open-Meteo, CC BY 4.0). Jede
  Zeile trägt `available_at`, und kein Modell sieht einen Wert früher. Eine Datei ohne diese Spalte
  wird abgelehnt. FeederBW nennt die Orte seiner Stränge nicht; ein Mittel über fünf Orte in
  Baden-Württemberg dient daher allen. Wetter am Strang würde jedem Modell helfen.
- **Ein Zeitraum nach den Trainingsdaten.** Chronos-3 wurde mit Daten bis zum 15. Januar 2025
  trainiert; bewertet wird ab dem 24. Februar.
- **Festgeschriebene Modelle.** `scripts/chronos-baseline.py` zeichnet die Prognosen von Chronos-3 in
  einer festen Revision auf, mit demselben Stichzeitpunkt und denselben Kovariaten.
- **Lücken sind Alltag.** Die Rekalibrierung zählt einen Tag mit mindestens 95 % seiner
  Viertelstunden. Gibt es zu wenige, prognostiziert fms ohne sie, und der Bench zählt diese
  Strang-Tage.

**Alarm-F1** folgt Kaas et al. ([arXiv 2607.01966](https://arxiv.org/abs/2607.01966)): eine Stunde,
deren gleitender Mittelwert 40 % des Strangmaximums übersteigt, ausgelöst vom Median oder vom
90-%-Quantil. **Hongs Vanilla-Regression** (GEFCom 2012) ist das klassische Wetter-Vergleichsmodell;
bei weniger als einem Jahr Historie nutzt der Bench ihre gepoolte Form.

Der Befehl endet mit 1, wenn das WIS-Intervall von fms nicht ganz unter dem des offenen Modells liegt.
`--json` enthält beide Ranglisten, die Abdeckung jedes Modells und jeden Strang-Tag, den ein Modell
nicht prognostizieren konnte, mit dem Grund.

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
