+++
title = "Einen Strang in Chronix nachspielen"
description = "Einen simulierten Referenztag in Chronix laden, Trafo-Auslastung und Spannung mit und ohne FMS darstellen und die Engpassminuten per SQL prüfen."
weight = 23

[extra]
seo_title = "Trafo-Auslastung und Spannung in Chronix darstellen"
group = "rehearse"
+++

Der Referenztag „cold-snap“ mit Seed 1 hat ohne FMS 135 Engpassminuten und mit FMS keine. Der Simulator schreibt beide Verläufe auf derselben Uhr als Zeitreihe; laden Sie sie in Chronix, um zu sehen, wann und wie weit sie auseinanderlaufen.

```sh
fms sim cold-snap --seed 1 --out run
```

Das Bündel enthält `telemetry.lp` (InfluxDB-Line-Protocol), einen Punkt auf Strangebene je fünf Minuten, mit Zeitstempeln in UTC-Epoch-Nanosekunden. Die Tags nennen Referenztag, Seed und Auswahlregel. Die Auslastung ist die vorzeichenbehaftete Transformatorleistung in Prozent des Bemessungswerts; die Mindestspannung ist die niedrigste Knotenspannung in p. u. Das Engpass-Kennzeichen erfasst thermische und Spannungsverletzungen an beliebiger Stelle im Strang. Die Befehlszahl enthält Wiederholungen. Alle Werte stammen aus synthetischen Referenzläufen. Bewahren Sie das Bündel auf: `telemetry.lp` baut die Ansicht neu auf, und das hashverkettete Nachweisprotokoll `evidence.jsonl` ist das, was Sie prüfen.

### Einen Referenztag importieren {#import-a-reference-day}

Sie benötigen einen Chronix-Endpunkt und mandantenbezogene Zugangsdaten mit zugehörigem Namensraum. Setzen Sie `CHRONIX_URL` auf den HTTPS-Endpunkt, `CHRONIX_TOKEN` auf die Zugangsdaten und `CHRONIX_NAMESPACE` auf den Namensraum. `backfill=true` lässt Zeitstempel außerhalb des Live-Aufnahmefensters zu. Ein erneuter Import desselben Bündels lässt Punktzahl und Werte unverändert; verwenden Sie einen neuen Namensraum, wenn Sie Simulatorversionen vergleichen.

```sh
curl --fail-with-body "$CHRONIX_URL/write?precision=ns&backfill=true" \
  -H "Authorization: Bearer $CHRONIX_TOKEN" -H "X-Namespace: $CHRONIX_NAMESPACE" \
  -H 'Content-Type: text/plain' --data-binary @run/telemetry.lp
```

### Die beiden Verläufe darstellen {#plot-the-two-trajectories}

Führen Sie dieses SQL in einer Sitzung aus, die auf denselben Namensraum beschränkt ist. Verwenden Sie als Diagrammbereich das Simulationsdatum, das `fms sim` ausgibt; der erste Wert dieses Januartags liegt bei 23:00 UTC am Vortag.

```sql
SELECT _time, baseline_loading_pct, controlled_loading_pct,
       baseline_min_pu, controlled_min_pu, commands
FROM fms_reference
WHERE day = 'cold-snap' AND seed = '1' AND selection = 'netzbereich'
ORDER BY _time
```

Für die Überlastzeiträume filtern Sie auf `baseline_congested = 1` oder `controlled_congested = 1`. So prüfen Sie den gesamten Import gegen `report.json`:

```sql
SELECT count(*) AS samples, 5 * sum(baseline_congested) AS baseline_minutes,
       5 * sum(controlled_congested) AS controlled_minutes, sum(commands) AS command_outputs
FROM fms_reference
WHERE day = 'cold-snap' AND seed = '1' AND selection = 'netzbereich'
```

| Werte | Minuten ohne FMS | Minuten mit FMS | Ausgegebene Befehle |
|---:|---:|---:|---:|
| 288 | 135 | 0 | 397 |

Die 397 ausgegebenen Befehle sind die 382 Befehle und 15 Wiederholungen, die `fms sim` meldet.

### Aus einem Checkout prüfen {#verify-from-a-checkout}

Mit Python 3.9 oder neuer und `chronixd` im `PATH` führen Sie `python3 scripts/check-chronix.py run` aus. Das Skript startet nacheinander zwei temporäre Speicher auf Loopback, richtet namensraumgebundene Zugangsdaten ein, importiert das Bündel, vergleicht jede Zeile des sortierten SQL-Ergebnisses mit der Datei, wiederholt den Import und prüft, dass ein Mandant den Namensraum eines anderen nicht lesen kann. `--chronixd /path/to/chronixd` wählt ein bestimmtes Programm.
