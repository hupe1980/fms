+++
title = "Replay a feeder in Chronix"
description = "Load a simulated reference day into Chronix, plot transformer loading and voltage with and without FMS, and check the congested minutes in SQL."
weight = 23

[extra]
seo_title = "Plot transformer loading and voltage in Chronix"
group = "rehearse"
+++

The cold-snap reference day with seed 1 has 135 congested minutes without FMS and none with it. The simulator writes both trajectories on the same clock as a time series; load it into Chronix to see when and how far they diverge.

```sh
fms sim cold-snap --seed 1 --out run
```

The bundle contains `telemetry.lp` (InfluxDB line protocol), one feeder-level point per five minutes, with timestamps in UTC epoch nanoseconds. The tags name the reference day, seed and selection policy. Loading is signed transformer power as a percentage of its rating; minimum voltage is the lowest node voltage in per unit. The congestion flag covers both thermal and voltage violations anywhere on the feeder. The command count includes retries. All values come from synthetic reference runs. Keep the bundle: `telemetry.lp` rebuilds the view, and the hash-chained `evidence.jsonl` is what you verify.

### Import a reference day

You need a Chronix endpoint and a tenant-scoped credential with its namespace. Set `CHRONIX_URL` to the HTTPS endpoint, `CHRONIX_TOKEN` to the credential and `CHRONIX_NAMESPACE` to the namespace. `backfill=true` admits timestamps outside the live ingestion window. Re-importing the same bundle leaves point count and values unchanged; use a fresh namespace when comparing simulator versions.

```sh
curl --fail-with-body "$CHRONIX_URL/write?precision=ns&backfill=true" \
  -H "Authorization: Bearer $CHRONIX_TOKEN" -H "X-Namespace: $CHRONIX_NAMESPACE" \
  -H 'Content-Type: text/plain' --data-binary @run/telemetry.lp
```

### Plot the two trajectories

Run this SQL in a session scoped to the same namespace. For the chart range, use the simulation date `fms sim` prints; the first sample of this January day is 23:00 UTC on the previous date.

```sql
SELECT _time, baseline_loading_pct, controlled_loading_pct,
       baseline_min_pu, controlled_min_pu, commands
FROM fms_reference
WHERE day = 'cold-snap' AND seed = '1' AND selection = 'netzbereich'
ORDER BY _time
```

For the overload windows, filter on `baseline_congested = 1` or `controlled_congested = 1`. To check the whole import against `report.json`:

```sql
SELECT count(*) AS samples, 5 * sum(baseline_congested) AS baseline_minutes,
       5 * sum(controlled_congested) AS controlled_minutes, sum(commands) AS command_outputs
FROM fms_reference
WHERE day = 'cold-snap' AND seed = '1' AND selection = 'netzbereich'
```

| Samples | Baseline minutes | Controlled minutes | Command outputs |
|---:|---:|---:|---:|
| 288 | 135 | 0 | 397 |

The 397 command outputs are the 382 commands and 15 retries `fms sim` reports.

### Verify from a checkout

With Python 3.9 or later and `chronixd` on `PATH`, run `python3 scripts/check-chronix.py run`. It starts two temporary loopback stores one after the other, provisions namespace-bound credentials, imports the bundle, compares every row of the ordered SQL result with the file, repeats the import and checks that one tenant cannot read another's namespace. `--chronixd /path/to/chronixd` selects a particular binary.
