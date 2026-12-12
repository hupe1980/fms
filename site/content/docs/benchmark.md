+++
title = "Benchmarks"
description = "The FMS estimate against an AC power flow and the FNN bounds, limits on measured FeederBW load, and a voltage-feedback baseline."
weight = 7
+++

Three commands measure the decision core against something it does not compute itself.

## Grid-state accuracy against the FNN bounds

The FNN Hinweis Netzzustandsermittlung (V1.0, April 2025, §6) bounds the 99th percentile of the
minute values: the current error within 10 % of the equipment's rating, the voltage error within
2 % of U<sub>n</sub>. `fms bench accuracy` runs a reference day under the three radial metering
configurations of FNN Hinweis 2e. It compares every estimate with an AC power flow
([gridflow](https://crates.io/crates/gridflow)) of the same feeder, using each cable's R and X.

```console
$ fms bench accuracy --day cold-snap --seeds 3
Grid state accuracy · cold-snap · cos φ 1 · AC truth (gridflow)
  configuration          seed   current P99 (≤ 10 %)   voltage P99 (≤ 2 %)
  feeders + 15 %            1         4.18 %                0.194 %         ✓
  transformer + 30 %        1         5.57 %                0.275 %         ✓
  none + 70 %               1         5.74 %                0.286 %         ✓
  …
```

The estimator assumes unity power factor. `--power-factor 0.95` makes every load lagging in the
truth. The voltage error then roughly doubles and stays far within the bound. The command exits
1 when a row fails, and a test runs it.

## Limits on measured feeder load

[FeederBW](https://zenodo.org/records/19550073) publishes two years of 1-minute measurements at
the heads of 200 Netze BW low-voltage feeders, with each feeder's installed heat pumps, charging
points and PV, but no topology. `fms bench feeder` takes one feeder's measured head power and
sizes a synthetic feeder from its master data. It then scales the households' base load every five
minutes, so that the uncontrolled feeder draws what was measured. It runs each local day with
and without the FMS.

```console
$ fms bench feeder --load F168.csv --meta feeder_metadata.csv --transformer-kva 160 --out run/
FeederBW F168 · 7 days · real load, synthetic topology (33 households, 160 kVA)
  congested minutes       105 without FMS         0 with
  peak loading         105.6 %               92.4 %
  uncontrolled energy 1.28 × measured
  curtailed 234.5 kWh · 966 commands · floor violations 0
```

- **`run.jsonl`**: per five minutes, the measured head power, the loading with and without
  control, the lowest voltage, and each command with its limit, floor, cause and asset.
- **`summary.json`**: the totals. It always states `"topology": "synthetic"` and the source.
- **The load file** is strict CSV `timestamp_utc,p_kw` of at most 64 MiB, with increasing
  timestamps and finite values. The first bad line is named.
- **Days**: a local day runs when 90 % of its five-minute intervals hold a measurement.
- **`uncontrolled_energy_ratio`**: above 1 where the synthetic wallboxes and heat pumps alone
  draw more than the head measured. On F168, all 14 synthetic wallboxes charge at the evening
  peak, while the real feeder never draws more than 49 kW then.
- **Ratings**: FeederBW publishes none. Pick `--transformer-kva` to set how tight the feeder is.

The repository carries one winter week of three feeders (F168, F184, F190) in
`crates/fms/tests/data/feederbw/`. `scripts/feederbw-excerpt.py` cuts other weeks or feeders
from the Zenodo record with HTTP range requests, without downloading the 1.7 GB archive.

FeederBW: Treutlein et al., *Scientific Data* 13, 1283 (2026), measured by Netze BW,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## A baseline to beat

A controller that needs no grid model is the honest comparison. *Voltage-feedback backoff and
restoration* (VFBR, arXiv 2611.33300) reads the lowest voltage every 15 minutes: below 0.95 pu
it suspends another tenth of the wallboxes, most voltage-sensitive first; at 0.955 pu or above it
restores a tenth of those suspended. A suspended household is held at its floor, as § 14a
allows. `fms bench baseline` runs every reference day without control, with VFBR and with the
FMS, on the same demand and seed:

```console
$ fms bench baseline
day              policy  congested    band   <0.95   curtailed      kWh/min
cold-snap        none      135 min   0.0 %   0.0 %     0.0 kWh
                 vfbr      135 min   0.0 %   0.0 %     0.0 kWh            –
                 fms         0 min   0.0 %   0.0 %   513.3 kWh          3.8   ✓ fms
wallbox-evening  none       50 min   0.0 %   0.4 %     0.0 kWh
                 vfbr       20 min   0.0 %   0.4 %   109.9 kWh          3.7
                 fms         0 min   0.0 %   0.0 %   430.4 kWh          8.6   ✓ fms
beyond-14a       none      215 min   0.0 %   0.9 %     0.0 kWh
                 vfbr      225 min   0.0 %   0.7 %   340.0 kWh            –
                 fms       190 min   0.0 %   0.1 %   888.1 kWh         35.5   ✓ fms
…
FMS better on 4 of 7 days · baseline better on 0
```

The grid comes first: fewer congested minutes win, and curtailed energy only breaks a tie, so a
controller cannot win by doing nothing. `kWh/min` is the price of each congested minute avoided.
VFBR sees voltage only: a transformer overload with healthy voltages (`cold-snap`) is invisible
to it, and on `beyond-14a` it makes congestion worse. Where it does act it is cheaper per minute,
because it stops early and leaves congestion behind. The präventiv day is skipped: VFBR has no
präventiv mode. The command exits 1 if the baseline wins a day, and a test runs it.

## The envelope against an AC power flow

The FMS decides on LinDistFlow. How much more power a node can take before a voltage or a
rating binds, its *envelope*, is checked against gridflow's AC envelope on the reference feeders.
At 0.92 pu the thermal limit binds and the two agree within 0.02 %. At 0.95 pu, where voltage
binds, LinDistFlow is optimistic by up to 2.4 %, inside the 3 % the test allows and inside the
FMS's own margin below the trigger.

```console
$ cargo test --release -p fms-core --features sim --test envelope -- --nocapture
```

