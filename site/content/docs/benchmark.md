+++
title = "Benchmarks"
description = "The FMS estimate against an AC power flow, the FNN bounds and a sparse field study; limits on measured FeederBW load; a voltage-feedback baseline; hidden phase overloads and the rotation that clears them; day-ahead feeder forecasts against Chronos-2."
weight = 21

[extra]
group = "rehearse"
+++

Five `fms bench` commands and two tests measure the decision core against something it does not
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

The estimator assumes unity power factor. `--power-factor 0.95` makes every load lagging in the
truth; the voltage error then roughly doubles and stays far within the bound. The command exits
1 when one of FNN's configurations fails, and a test holds the estimator to the same bounds.

**Against a field result.** The last rows put fms where a published field study measured: a real
50-node Danish feeder (400 kVA) with per-phase voltage meters at 6 of 50 nodes, 15-minute values,
three withheld nodes scored on four dates (arXiv 2609.29315, Table 1, CC BY 4.0). fms gets the
station and 12 % of the households, the same sparsity, and reports the voltage error in volts
phase to neutral as the study does. Read the comparison with its caveats, which the command
prints. The synthetic truth flatters fms: its loads follow the profiles the estimator assumes,
the feeder is balanced, fms's meters report power rather than voltage, and every node is scored.
The field figure (RMSE 0.84–1.14 V) is the one to meet on an operator's feeder. 12 % is below
FNN's 30 %, so fms estimates there but would not limit.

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
phase draws 3.7 kW (16 A); VDE-AR-N 4100 allows at most 4.6 kVA of unbalance per customer (⚠ from memory). When
installers put these cars on L1 without rotating, L1 and the neutral carry the evening while the
mean phase looks healthy. `fms bench phases` builds the feeder four-wire with gridflow (TN-C-S: a
neutral in every four-core cable, solid at the station, 10 Ω at each house) and counts the
*hidden* minutes: a conductor over its rating, or a phase-to-neutral voltage below the band, while
the mean phase is within. Then, asset by asset, it proposes the rotation the station's per-phase
currents call for and carries it out on the truth. It exits 1 when the station sees a phase-only
overload that no proposed rotation clears.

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
- **The station names the rotation.** From its per-phase currents alone, fms proposes the
  fewest chargers to move off the overloaded phase and where to put them, aiming 5 % below the
  rating as a § 14a reduction would (11 assets on eight seeds, 2 to 10 chargers each). Carried
  out on the truth, all 11 clear. Without the margin one of them did not, because the chargers
  moved were not all charging in the overloaded minutes. That is the assumption the result
  prints.

`--symmetric` is the negative control: the same day with every load on three phases. There the
FMS leaves nothing hidden and the station proposes nothing; without control, one five-minute step
can still tip over through the cable's own asymmetry (a four-core cable is not transposed, about
1 % between phases). `--json` adds each household's wiring and each station proposal with its
check, so a result names its fixture. `--export DIR` writes each seed's station currents as the
CSV `fms rotation` reads.

### On an operator's station data {#on-an-operators-station-data}

`fms rotation FILE` reads what a station reports per phase, as CSV
`timestamp_utc,station,asset,rated_a,i_l1_a,i_l2_a,i_l3_a`, and assesses each asset. An asset is
within its rating, or seen by § 14a (the mean phase reaches the rule set's trigger, 90 %, and fms
acts), or phase-only: a conductor above its rating while the mean phase stays below the trigger.
For a phase-only asset it proposes the fewest single-phase chargers to move off the phase with the
most excess, split over the other two so the worst conductor stays lowest. Overloaded readings
must end at or below 95 % of the rating, the rule set's margin, and a receiving phase must stay
there at every reading. It proposes reinforcement when twelve chargers do not get there.

```console
$ fms rotation station-seed6.csv
station      asset         rated  phase-only      peak L1 / L2 / L3    mean  measure
ONS          T1            577 A     150 min        121 / 72 / 68 %    85 %  rotate: move 10 single-phase chargers off L1: 1 to L2, 9 to L3 → 93.2 %
ONS          L1-01         274 A       0 min         48 / 37 / 36 %    40 %  none needed
…
ONS          L4-01         274 A     150 min        127 / 75 / 53 %    81 %  rotate: move 6 single-phase chargers off L1: 6 to L3 → 91.8 %
```

`--format markdown` writes the German Ziff. 7.1 c entry (Netzoptimierung: Phasentausch) for the
measure documentation; `--format json` the assessments with the assumptions. The command exits 1
when an asset needs a grid measure. It proposes; it never sends anything.

## Day-ahead feeder load against an open foundation model

A congestion request (spec 040) and präventive Steuerung both rest on a day-ahead forecast of the
feeder head. `fms bench forecast` backtests one with [probcast](https://crates.io/crates/probcast):
issued at 10:00 the day before from what is metered by then, scored on deciles by weighted
interval score and, because a congestion request is about the peak, by the median's error at the
observed daily maximum. Both are paired against the open model, with a 95 % interval from day
resamples, and each model's 80 % coverage stands beside them.

The state of the art on these feeders is Chronos-2 with weather covariates: on all 200 FeederBW
feeders it beats every trained baseline (Kaas et al., [arXiv 2607.01966](https://arxiv.org/abs/2607.01966)).
fms cannot put it on the control path (requests and limits are computed deterministically, without AI), so
fms's own forecast, `fms`, stays a model a planner can read, built in three layers:

1. **Calendar profile** (`fms-profile`): per quarter hour, the median of the same local time on
   the last four weeks' days of the same kind (working day; Saturday; Sunday or holiday).
2. **Weather and persistence** (`--weather`): least squares over the profile's own errors on up
   to the last eight weeks give an offset, how the issue day's morning error persists, and per six-hour
   block kW per K and per 100 W/m² of departure from the weather its days had. The quantiles come
   from what the corrected median still missed.
3. **Conformal recalibration** (probcast's `Conformal`, with adaptive tracking) on its own
   forecasts of the last 14 fully metered days, each replayed at its own issue, so the 80 %
   interval covers about 80 % and follows a drifting season.

With `--weather`, every model reads the weather through probcast's covariates, so it sees only
what was available at its issue, and Hong's vanilla regression (probcast's `vanilla`, or `pooled-vanilla` on less than a year)
joins the board as the classic weather baseline.

Chronos-2 runs under the same cutoff from `scripts/chronos-baseline.py`, with `--weather` given
the same temperature and radiation as past and future covariates.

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

On nine winter weeks of FeederBW (28 days scored, Christmas included), with the same weather for
both:

| | WIS against Chronos-2 | Peak error against Chronos-2 | 80 % coverage |
|---|---|---|---|
| Without weather | fms 1.009 (0.959–1.061): no significant difference | 0.933 (0.871–1.011) | fms 77 %, Chronos-2 74 % |
| With weather | fms 1.114 (1.068–1.168): Chronos-2 wins | 0.945 (0.877–1.022) | fms 78 %, Chronos-2 78 % |

Weather is what decides, as AI20 says: it moves Chronos-2 about a quarter ahead of every model
that reads only the calendar and the past, and fms's own correction closes about two thirds of that
(1.332 → 1.114). At the daily peak, which a congestion request turns on, fms is not worse with
or without weather. The remaining tenth on WIS is the price of staying explainable on the control
path, measured.

The windows (a four-week profile, up to eight weeks of fit) were chosen on these three feeders.
On ten feeders they never saw, FeederBW's test split F161–F171 without F168, with the same
weather for both (`scripts/feederbw-excerpt.py --feeders=…`):

| Ten held-out feeders, with weather | WIS against Chronos-2 | Peak error against Chronos-2 |
|---|---|---|
| fms | 1.010 (0.959–1.061): no significant difference | 0.846 (0.778–0.923): fms wins |

Meter gaps are routine: F170 misses a quarter hour on half its days. Recalibration counts a day
with at least 95 % of its quarter hours metered. Where that still leaves fewer than 14 days in the
last 21, fms forecasts without recalibration and the bench counts those feeder-days.

FeederBW's weather is a 1–3 h forecast (Kaas et al., Sec. 4.1), so both weather rows are upper
bounds; a real day-ahead forecast is noisier, and noisy covariates hurt Chronos-2 more than
simpler models ([arXiv 2610.07232](https://arxiv.org/abs/2610.07232)). The command exits 1 unless
fms's WIS interval lies wholly below the open model's.

Two more columns and rows round off the board:

- **Alarm F1** follows Kaas et al.: an alarm is an hour whose rolling mean exceeds 40 % of the
  feeder's maximum, raised by the median or by the 90 % quantile. With weather, Chronos-2 scores
  0.87 / 0.84 and fms 0.85 / 0.83. Without weather all models sit at 0.77–0.79. Hour windows with
  a missing quarter hour are left out and counted.
- **Hong's vanilla regression** (GEFCom 2012's reference) is the weather baseline. On less than a
  year of history the bench uses its pooled form without month terms, because a month it has
  barely seen makes the cubic extrapolate. It is last on WIS (1.411) but has the best peak error
  (0.910, not significant).

The repository carries the 15-minute excerpt, FeederBW's weather and both sets of Chronos-2's
recorded forecasts in `crates/fms/tests/data/feederbw/` (`F<n>-15min.csv`, `F<n>-weather.csv`,
`F<n>-chronos2.csv`, `F<n>-chronos2-weather.csv`), so both boards reproduce without torch.
`--json` carries both rankings, each model's coverage and every feeder-day a model could not
forecast, with the reason.

## The decision reads per-unit values only

`Topology` normalises a feeder once, on its transformer's base (S = the rating, V = the nominal
voltage, Z = V²/S). Only per-unit values reach the decision. A test runs five reference days on
the same feeder given at 0.4, 0.69 and 20 kV with every ohm scaled by V². Commands, limits, alarms
and their times are the same, and recorded estimates agree to nine digits. The rule set's
parameters are shares of the rating or of U<sub>n</sub>, so one rule set serves every feeder.
Normalisation is what let a voltage controller transfer between networks in arXiv 2612.16236.
Only the household side keeps kilowatts, because § 14a's 4.2 kW is a legal quantity, not a share.

```console
$ cargo test --release -p fms-core --features sim --lib per_unit
```

## The envelope against an AC power flow

The FMS decides on LinDistFlow. How much more power a node can take before a voltage or a rating
binds, its *envelope*, is checked against gridflow's AC envelope on the reference feeders. At
0.92 pu the thermal limit binds and the two agree within 0.02 %. At 0.95 pu, where voltage binds,
LinDistFlow is optimistic by up to 2.4 %, inside the 3 % the test allows and inside the FMS's own
margin below the trigger.

```console
$ cargo test --release -p fms-core --features sim --test envelope -- --nocapture
```
