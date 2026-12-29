+++
title = "Benchmarks"
description = "FMS measured against AC power flow, FNN accuracy bounds, real FeederBW and WPuQ data, a voltage controller and the Chronos-3 load forecast, with commands to repeat it."
weight = 21

[extra]
seo_title = "Benchmarks: grid state, load forecast, phase overloads"
group = "rehearse"
+++

Eight `fms bench` commands and two tests measure the decision core against something it does not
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
[Measured households](#measured-households) take the first of these away. 12 % is below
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
the mean phase is within. Then it plans a [phase rotation](@/docs/phase-rotation.md) from the
station's per-phase currents and each charger's phase, and carries it out on the truth. It exits 1
when that leaves an overload only one conductor sees.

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

What it shows, on eight seeds:

- **The balanced FMS does not act.** The mean phase peaks between 78 and 91 %, so no limit is
  issued, while a conductor reaches 109 to 128 % on seven of eight seeds: 825 hidden minutes.
- **The station sees most of it.** 84 % of the hidden minutes show on the station's per-phase
  current (transformer or a feeder head), 16 % only on a metered household's phase voltage.
- **Reading the worst phase is not enough.** If the station reports each asset at its worst
  conductor (`fms, per-phase RTU`), the FMS acts and the peak falls, but most of the minutes stay.
  § 14a guarantees every device 4.2 kW, more than the 3.7 kW a single-phase car draws, so the limit
  cannot reach the cars that cause the overload; only three-phase heat pumps give, and their
  deferred heat returns.
- **Placing the cars in turn does.** The same cars on L1, L2, L3 in turn at installation leave no
  hidden minute on any seed, without any control. That is a measure to avoid reductions
  (Anlage 1 Ziff. 7.1 c), not a case for a per-phase controller.
- **Moving a few afterwards does too.** The plan moves 3 to 10 chargers per station and clears all 11
  overloaded assets on the truth. It aims at 95 % of the rating; one asset ends at 99.5 %, because
  the chargers moved were not all charging in the overloaded minutes. That is the assumption the
  result prints.

`--symmetric` is the negative control: the same day with every load on three phases. There the
FMS leaves nothing hidden and no rotation is planned; without control, one five-minute step
can still tip over through the cable's own asymmetry (a four-core cable is not transposed, about
1 % between phases). `--json` adds each household's wiring and the plan with its check, so a result
names its fixture. `--export DIR` writes the station's currents before and after the moves and the
charger register, the files `fms rotation` reads.

## Households somebody measured {#measured-households}

The reference days draw their loads from the profiles the estimator assumes. `fms bench households`
takes loads no profile has seen: 33 single-family houses with heat pumps, measured per phase in one
village in Lower Saxony, and the voltage at their transformer
([WPuQ](https://zenodo.org/records/5642902)). They sit on the synthetic four-wire feeder, because
the dataset does not describe its cables.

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

Four errors, because one figure would hide the others:

- **Against the mean phase**, 0.29 V RMS: what the balanced model claims to estimate.
- **Against each phase**, 0.48 V: a house hangs on one phase, not on the mean.
- **At the customer's meter**, 2.12 V: the medium-voltage grid moves the busbar, and an estimator
  told nothing holds it at 230 V.
- **With the busbar read**, 0.82 V: the station's three phase voltages, with a class 0.5 meter's
  error. This is the figure to compare with a field study (RMSE 0.84–1.14 V).

So limits for voltage start from the busbar where the station measures it, and a node outside
230 V ± 10 % raises a `voltage-band` alarm. [The voltage band](@/docs/grid-state.md#voltage-band)

The current error stays within FNN's 10 % at the 99th percentile. The excerpt covers 10–23 February
2020 and lies in `crates/fms/tests/data/wpuq/`.

WPuQ: Schlemminger et al., *Scientific Data* 9, 56 (2022),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## Faults the fuse does not see {#faults}

An overload estimate must not be mistaken for protection. `fms bench faults` puts the weakest
single-phase fault at each branch's end (IEC 60909), fed by the grid or by inverters alone, and asks
two things: does the fuse melt, and would the FMS take the fault for load?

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

Half of the sixteen faults, those through 0.5 Ω, leave the 274 A fuse whole, and in a balanced
reading they look like an ordinary evening. The FMS stays silent, as it should: it neither detects
nor clears a fault. The command exits 1 if such a fault would ever trigger a limit. The day
`voltage-dip` tests the neighbouring case, every inverter tripping at once: the station's true reading
contradicts all profiles. Told how far the forecast of the sun may be off for all roofs at once, the
FMS follows the reading; not told, it refuses it as bad data. Either way it limits nobody.

## An envelope for the aggregator {#operating-envelopes}

A flexibility request says what the grid needs. It does not say what the cars may do afterwards, and
the energy they catch up can overload the feeder the request protected. An operating envelope does.
As a **box** it is one number per connection, valid whatever the neighbours do. As a **polytope** it
is the feeder's limits themselves, one coefficient per connection and limit, so an aggregator may
use the room other phases leave free.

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

On 20 feeders the polytope lets 91 to 100 % of a random request through, the box 60 to 98 %. Both
keep every evening free of congestion; without an envelope, up to 270 minutes are congested.
**Delivered**, **short** and **rebound** follow arXiv 2612.21909: the energy delivered against the
baseline, the intervals with less than 0.9 of the request (none to two per evening), and what comes
back above the baseline afterwards.

The limits come from gridflow's sensitivities and are pulled in until an exact four-wire power flow
of each limit's worst point stays 1 % inside. That is a check, not a proof: fresh requests are
tried afterwards and counted, 0 of about 3,900 were unsafe. The command exits 1 on one.
`--export DIR` writes the 19:00 envelope as JSON. `fmsd` does not send envelopes, and no
§ 14a limit is derived from one. Voltage and conductor limits cover drawing cars, not feed-in.

## Day-ahead feeder load against an open foundation model

A congestion request and präventive Steuerung both rest on a day-ahead forecast of the feeder head.
`fms bench forecast` backtests one with [probcast](https://crates.io/crates/probcast): issued at
10:00 the day before from what is metered by then, scored on deciles by weighted interval score
(WIS) and by the median's error at the daily peak. Both are paired against the open model, with a
95 % interval from day resamples.

The model to beat is Chronos-3 (Amazon, Apache-2.0). It may not enter the control path, because
requests and limits are computed deterministically, without AI. fms's own forecast stays a model a
planner can read:

1. **Calendar profile** (`fms-profile`): per quarter hour, the median of the same local time on the
   last four weeks' days of the same kind (working day; Saturday; Sunday or holiday).
2. **Correction**: least squares over the profile's own errors on up to eight weeks. It reads this
   morning's error, the error of the last complete day and of the last week and, with `--weather`,
   kW per K and per 100 W/m² for each six-hour block.
3. **Conformal recalibration** (probcast's `Conformal`): on its own forecasts of the last 14
   metered days, so the 80 % interval covers about 80 %.

**The result: Chronos-3 forecasts better, and fms's interval is honest.** On 37 feeders that were
never used to choose a constant, 24 February to 23 March 2025, same weather for both:

| 37 held-out feeders, with weather | WIS relative to it | Peak error relative to it |
|---|---|---|
| fms against Chronos-3 base | 1.129 (1.101–1.155): Chronos-3 wins | 1.008 (0.967–1.046): no significant difference |
| fms against Chronos-3 tiny | 1.053 (1.017–1.092): Chronos-3 wins | 0.965 (0.924–1.000) |
| fms against last week's same day | 0.597 | |

These intervals treat days as independent. The board below allows for dependent days, which widens
them, so the lead of tiny (1.017) may not hold. The 37 feeders are not in the repository.

fms's 80 % interval covers 80.0 % of the quarter hours with weather and 79.7 % without. The 13 % on
WIS are the measured price of a forecast that can be read and recomputed.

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

These three feeders ship with the repository, so the board reproduces without torch. They are harder
for fms than the 37: it loses by 24 % with weather and by 40 % without. At the peak
the difference is not significant either way (1.092 and 1.155). The plain profile has the smaller
peak error here, but covers only 65 %.

**What makes the comparison fair**

- **Weather as it was known.** `scripts/day-ahead-weather.py` fetches DWD's ICON-EU forecast from
  the run of about a day before (Open-Meteo's archive of previous runs, CC BY 4.0). Every row
  carries `available_at`, and no model sees a value before then. A file without that column is
  refused. FeederBW hides its feeders' places, so one mean over five places in Baden-Württemberg
  serves all of them; weather at the feeder would help every model.
- **A window after the training data.** Chronos-3 was trained on data up to 15 January 2025;
  scoring starts on 24 February.
- **Pinned models.** `scripts/chronos-baseline.py` records Chronos-3's forecasts at a fixed
  revision, under the same cutoff and with the same covariates.
- **Gaps are normal.** Recalibration counts a day with at least 95 % of its quarter hours. With too
  few such days fms forecasts without it, and the bench counts those feeder-days.

**Alarm F1** follows Kaas et al. ([arXiv 2607.01966](https://arxiv.org/abs/2607.01966)): an hour
whose rolling mean exceeds 40 % of the feeder's maximum, alarmed by the median or by the 90 %
quantile. **Hong's vanilla regression** (GEFCom 2012) is the classic weather baseline; on less than
a year of history the bench uses its pooled form.

The command exits 1 unless fms's WIS interval lies wholly below the open model's. `--json` carries
both rankings, each model's coverage and every feeder-day a model could not forecast, with the reason.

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
