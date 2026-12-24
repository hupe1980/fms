+++
title = "Phasentausch planen und prüfen"
description = "Wenn einphasiges Laden einen Leiter überlastet, hilft § 14a nicht. Ladeeinrichtungen zählen, die richtigen finden, Arbeitsblatt drucken, Wirkung prüfen."
weight = 18

[extra]
seo_title = "Schieflast durch einphasiges Laden: Phasentausch planen und prüfen"
group = "operate"
+++

Ein Auto, das einphasig lädt, bezieht 3,7 kW, weniger als die 4,2 kW, die § 14a jeder Einrichtung
garantiert. Hängen viele davon an L1, kann dieser Leiter seinen Bemessungsstrom überschreiten,
während das Mittel der drei Phasen unauffällig bleibt. Keine Begrenzung erreicht sie. Einige
Ladeeinrichtungen auf eine andere Phase zu legen, hilft. Das ist eine Netzoptimierung und gehört zu
den Maßnahmen, die der Netzbetreiber nach BK6-22-300 (Anlage 1 Ziff. 7.1 c) dokumentiert.

`fms rotation` arbeitet mit den Strömen, die die Ortsnetzstation je Phase misst. Der Befehl schlägt
vor; er sendet nichts an ein Gerät und ändert keine Stammdaten.

## Zählen: Braucht die Station einen Phasentausch? {#count}

Exportieren Sie die Messwerte der Station als CSV, eine Zeile je Betriebsmittel und Messwert:

```csv
timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a
2026-01-15T17:00:00Z,ONS-7,F2,275,300,120,150
```

```console
$ fms rotation station.csv
station      asset         rated  phase-only      peak L1 / L2 / L3    mean  measure
ONS          T1            577 A       0 min         98 / 76 / 70 %    80 %  none needed
…
ONS          L4-01         274 A      55 min        109 / 78 / 75 %    87 %  rotate: move 3 single-phase chargers off L1: 1 to L2, 2 to L3 → 91.7 %
```

| Ausgabe | Bedeutung |
|---|---|
| none needed | Kein Leiter über seinem Bemessungsstrom |
| § 14a | Die mittlere Phase erreicht den Auslöser, 90 % des Bemessungsstroms: FMS sieht es und begrenzt |
| rotate | Ein Leiter über seinem Bemessungsstrom, das Mittel unter dem Auslöser: so viele Ladeeinrichtungen verlegen |
| reinforce | Auch zwölf Ladeeinrichtungen genügen nicht: Netzausbau |

Ziel sind 95 % des Bemessungsstroms, wie bei einer Reduzierung nach § 14a. Gerechnet wird mit 16 A je
Ladeeinrichtung und dem ungünstigsten Fall für die aufnehmende Phase.

## Messen: Welche Ladeeinrichtung hängt an welcher Phase? {#measure}

Das Register ist eine CSV-Datei, die Sie führen, eine Zeile je Ladeeinrichtung. `assets` nennt jedes
Betriebsmittel der Station, das sie versorgt, durch Leerzeichen getrennt. Die letzten vier Felder
bleiben leer, bis jemand gemessen hat:

```csv
charger,station,assets,conductors,amps,phase,measured_by,measured_on,measured_with
C-101,ONS-7,T1 F2,3,16,L1,Netzservice Nord,2026-01-20,Phasenfinder
C-102,ONS-7,T1 F2,3,16,,,,
```

`phase` ist der Leiter **der Station**, an dem die Klemme L1 der Ladeeinrichtung liegt, denn ihn
belastet ein einphasig ladendes Auto. Die Beschriftung im Haus kann davon abweichen. Nur ein
Phasenidentifikationsgerät mit Referenz an der Station stellt ihn fest; ein Spannungsprüfer oder ein
Drehfeldmessgerät kann es nicht. FMS rät nie eine Phase.

Eine Datei mit Semikolon, Dezimalkomma und Datum wie `20.01.2026` geht auch. Tragen Sie bei
`measured_by` die Firma ein, keine Person.

Sind zu wenige bekannt, nennt FMS die Ladeeinrichtungen, die zu messen sind, die größte zuerst. Das
Team hört auf, sobald genug gefunden sind:

```console
$ fms rotation station.csv --chargers chargers.csv
ONS L4-01
  3 chargers on L1 are needed, 0 known: measure in this order until 3 are
  H401b, H401c, H402a, H402c, H403b, …
```

## Umklemmen: der Plan und das Arbeitsblatt {#move}

Mit genug Messungen nennt derselbe Befehl die Ladeeinrichtungen:

```console
ONS L4-01
  move H401b            L1 → L2   terminals L1 ← L2, L2 ← L3, L3 ← L1
  move H401c            L1 → L3   terminals L1 ← L3, L2 ← L1, L3 ← L2
  move H402a            L1 → L3   terminals L1 ← L3, L2 ← L1, L3 ← L2
  worst conductor afterwards 91.7 %
```

`L1 ← L2` heißt: Klemme L1 erhält den Leiter, der bisher an Klemme L2 lag. Bei einer dreiphasigen
Ladeeinrichtung wandern alle drei Leiter, das Drehfeld behält also seine Richtung. Ein Tausch zählt
für den Abgang und den Transformator darüber, und kein aufnehmender Leiter überschreitet dort 95 %.

`--format sheet` schreibt das Arbeitsblatt für das Team als HTML-Seite zum Drucken, mit Platz für die
Messungen vorher und nachher:

```sh
fms rotation station.csv --chargers chargers.csv --format sheet > arbeitsblatt.html
```

Die Ladeeinrichtung gehört zur Kundenanlage. Der Tausch braucht die Zustimmung des Anschlussnehmers
und einen eingetragenen Installationsbetrieb (§ 13 NAV). Das Blatt ersetzt die Arbeitsanweisung des
Netzbetreibers nicht.

## Prüfen: Hat es geholfen? {#check}

Tragen Sie die neuen Phasen ins Register ein. Exportieren Sie nach einigen vergleichbaren Abenden die
Messwerte der Station erneut, einschließlich der Zeit vor dem Tausch:

```console
$ fms rotation station.csv --moved-at 2026-02-01T12:00:00+01:00
station      asset       phase-only      peak L1 / L2 / L3       since      peak L1 / L2 / L3  result
ONS          L4-01           55 min        109 / 78 / 75 %       0 min         91 / 90 / 81 %  cleared: 70 min at the load that overloaded it, no overload
```

| Ergebnis | Bedeutung |
|---|---|
| cleared | Das Betriebsmittel trug die Last, die es früher überlastete, halb so lange wie damals die Überlast (höchstens zwei Stunden), und kein Leiter überschritt seinen Bemessungsstrom |
| too early | Keine Überlast, aber noch zu wenig Last für ein Urteil |
| not cleared | Wieder ein Leiter über seinem Bemessungsstrom: mit den Messwerten seit dem Tausch neu planen |

## Dokumentieren {#document}

`--format markdown` schreibt den Eintrag für die Dokumentation der Maßnahmen: für den Plan und mit
`--moved-at` für seine Wirkung. Er enthält nur Zahlen und nennt keine Ladeeinrichtung. `--format json`
enthält alles, mit den Annahmen. Der Befehl endet mit 0, wenn nichts mehr zu tun ist, mit 1, wenn etwas
offen ist, und mit 2, wenn eine Datei nicht lesbar ist.

`fms bench phases` führt den Plan in einem Vierleiter-Lastfluss aus:
[wie gut er wirkt](@/docs/benchmark.de.md#a-phase-the-balanced-view-cannot-see).
