+++
title = "Benchmarks"
description = "The FMS estimate against an AC power flow and the FNN bounds, limits on measured FeederBW load, a voltage-feedback baseline, and hidden phase overloads."
weight = 21

[extra]
group = "rehearse"
+++

Four `fms bench` commands and one test measure the decision core against something it does not
compute itself.

## Grid-state accuracy against the FNN bounds

The FNN Hinweis Netzzustandsermittlung (V1.0, April 2025, §6) bounds the 99th percentile of the
minute values: the current error within 10 % of the equipment's rating, the voltage error within
2 % of U<sub>n</sub>. `fms bench accuracy` runs a reference day under the three radial metering
configurations of FNN Hinweis 2e and compares every estimate with an AC power flow
([gridflow](https://crates.io/crates/gridflow)) of the same feeder, using each cable's R and X.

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

The estimator assumes unity power factor. `--power-factor 0.95` makes every load lagging in the
truth; the voltage error then roughly doubles and stays far within the bound. The command exits
1 when a row fails, and a test holds the estimator to the same bounds.

## Limits on measured feeder load

[FeederBW](https://zenodo.org/records/19550073) publishes two years of 1-minute measurements at
the heads of 200 Netze BW low-voltage feeders, with each feeder's installed heat pumps, charging
points and PV, but no topology. `fms bench feeder` sizes a synthetic feeder from one feeder's
master data and scales the households' base load every five minutes so that the uncontrolled
feeder draws what was measured at its head. It runs each local day with and without the FMS.

```console
$ fms bench feeder --load crates/fms/tests/data/feederbw/F168.csv \
    --meta crates/fms/tests/data/feederbw/metadata.csv --transformer-kva 160 --out run/
FeederBW F168 · 7 days · real load, synthetic topology (33 households, 160 kVA)
  congested minutes       105 without FMS         0 with
  peak loading         105.7 %               92.1 %
  uncontrolled energy 1.28 × measured
  curtailed 166.6 kWh · 644 commands · floor violations 0
```

- **`run.jsonl`**: per five minutes, the measured head power, the loading with and without
  control, the lowest voltage, and each command with its limit, floor, cause and asset.
- **`summary.json`**: the totals. It always states `"topology": "synthetic"` and the source.
- **The load file** is strict CSV `timestamp_utc,p_kw`, one row per minute, at most 64 MiB, with
  increasing timestamps and finite values. The first bad line is named.
- **Days**: a local day runs when 90 % of its five-minute intervals hold a measurement.
- **`uncontrolled_energy_ratio`**: above 1 where the synthetic wallboxes and heat pumps alone
  draw more than the head measured. On F168, all 14 synthetic wallboxes charge at the evening
  peak, while the real feeder never draws more than 49 kW then.
- **Ratings**: FeederBW publishes none. `--transformer-kva` (default 250) sets how tight the
  feeder is.

The repository carries one winter week (13–19 January 2025) of three feeders (F168, F184, F190)
in `crates/fms/tests/data/feederbw/`. `scripts/feederbw-excerpt.py` cuts other weeks or feeders
from the Zenodo record with HTTP range requests, without downloading the 1.7 GB archive.

FeederBW: Treutlein et al., *Scientific Data* 13, 1283 (2026), measured by Netze BW,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## A baseline to beat

The fair comparison is a controller that needs no grid model. *Voltage-feedback backoff and
restoration* (VFBR, arXiv 2611.33300) reads the lowest voltage every 15 minutes: below 0.95 pu
it suspends another tenth of the wallboxes, most voltage-sensitive first; at 0.955 pu or above it
restores a tenth of those suspended. A suspended household is held at its floor, as § 14a
allows. `fms bench baseline` runs every reference day without control, with VFBR and with the
FMS, on the same demand and seed:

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

The grid comes first: fewer congested minutes win, and curtailed energy only breaks a tie, so a
controller cannot win by doing nothing. `kWh/min` is the price of each congested minute avoided.
VFBR sees voltage only: a transformer overload with healthy voltages (`cold-snap`) is invisible
to it, and on `beyond-14a` it makes congestion worse. On `single-phase-evening` neither acts: the
overload is on one phase, which neither sees ([below](#a-phase-the-balanced-view-cannot-see)).
Where VFBR does act it is cheaper per minute, because it stops early and leaves congestion
behind. The präventiv day is skipped, because VFBR has no präventiv mode. The command exits 1 if
the baseline wins a day.

## A phase the balanced view cannot see

The FMS models a feeder as balanced, and so does every number above. A car that charges on one
phase draws 3.7 kW (16 A); VDE-AR-N 4100 allows at most 4.6 kVA of unbalance per customer. When
installers put these cars on L1 without rotating, L1 and the neutral carry the evening while the
mean phase looks healthy. `fms bench phases` builds the feeder four-wire with gridflow (TN-C-S: a
neutral in every four-core cable, solid at the station, 10 Ω at each house) and counts the
*hidden* minutes: a conductor over its rating, or a phase-to-neutral voltage below the band, while
the mean phase is within. It exits 1 if the FMS leaves a hidden minute.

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

What it shows, on eight seeds:

- **The balanced FMS does not act.** The mean phase peaks between 78 and 91 %, so no limit is
  issued, while a conductor reaches 109 to 128 % on seven of eight seeds: 1,060 hidden minutes.
- **The station sees most of it.** 66 % of the hidden minutes show on the station's per-phase
  current (transformer or a feeder head), 31 % only on a metered household's phase voltage,
  3 % on neither.
- **Reading the worst phase is not enough.** If the station reports each asset at its worst
  conductor (`fms, per-phase RTU`), the FMS acts and the peak falls, but the minutes do not go
  away. § 14a guarantees every device 4.2 kW, more than the 3.7 kW a single-phase car draws, so
  the limit cannot reach the cars that cause the overload; only three-phase heat pumps give, and
  their deferred heat returns.
- **Rotating the phases does.** The same cars placed on L1, L2, L3 in turn at installation clear
  the overload on six of the seven seeds without any control (the seventh keeps a phase voltage
  below the band). That is a measure to avoid reductions (Anlage 1 Ziff. 7.1 c), not a case for a
  per-phase controller.

`--symmetric` is the negative control: the same day with every load on three phases. There the
FMS leaves nothing hidden; without control, one five-minute step can still tip over through the
cable's own asymmetry (a four-core cable is not transposed, about 1 % between phases). `--json`
adds each household's wiring, so a result names its fixture.

## The envelope against an AC power flow

The FMS decides on LinDistFlow. How much more power a node can take before a voltage or a rating
binds, its *envelope*, is checked against gridflow's AC envelope on the reference feeders. At
0.92 pu the thermal limit binds and the two agree within 0.02 %. At 0.95 pu, where voltage binds,
LinDistFlow is optimistic by up to 2.4 %, inside the 3 % the test allows and inside the FMS's own
margin below the trigger.

```console
$ cargo test --release -p fms-core --features sim --test envelope -- --nocapture
```
