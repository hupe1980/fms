+++
title = "Rotate the phases"
description = "When single-phase EV charging overloads one conductor, § 14a cannot help. Count the chargers to move, find out which, print the work sheet and check the result."
weight = 18

[extra]
seo_title = "Phase imbalance from EV charging: find it and rotate phases"
group = "operate"
+++

A car that charges on one phase draws 3.7 kW, less than the 4.2 kW § 14a guarantees every device.
When many of them share L1, that conductor can pass its rating while the mean of the three phases
looks healthy, and no limit reaches them. Moving some chargers to another phase helps. It is a
Netzoptimierung, one of the measures BK6-22-300 (Anlage 1 Ziff. 7.1 c) asks the operator to document.

`fms rotation` works from the currents the station measures per phase. It proposes; it sends nothing
to a device and changes no master data.

## Count: does the station need it? {#count}

Export the station's readings as CSV, one row per asset and reading:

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

| Measure | Meaning |
|---|---|
| none needed | No conductor above its rating |
| § 14a | The mean phase reaches the trigger, 90 % of the rating: FMS sees it and limits |
| rotate | One conductor above its rating while the mean stays below the trigger: move this many chargers |
| reinforce | Twelve chargers would not clear it |

A rotation aims at 95 % of the rating, where a § 14a reduction would. It assumes 16 A per charger and
the worst case for the receiving phase.

## Measure: which charger hangs on which phase? {#measure}

The register is a CSV you keep, one row per charger. `assets` names every asset of the station that
carries it, separated by spaces. The last four fields stay empty until somebody has measured:

```csv
charger,station,assets,conductors,amps,phase,measured_by,measured_on,measured_with
C-101,ONS-7,T1 F2,3,16,L1,Netzservice Nord,2026-01-20,phase finder
C-102,ONS-7,T1 F2,3,16,,,,
```

`phase` is the **station's** conductor on which the charger's L1 terminal hangs, because a car that
charges on one phase loads that one. The labels inside a house need not match the station's. Only a
phase finder with its reference at the station can tell; a voltage tester or a rotating-field meter
cannot. FMS never guesses a phase.

A semicolon-separated file with decimal commas and `20.01.2026` dates works too. Write the company
into `measured_by`, not a person.

If too few chargers are known, FMS lists the ones to measure, the largest first, and the crew stops
as soon as enough are found:

```console
$ fms rotation station.csv --chargers chargers.csv
ONS L4-01
  3 chargers on L1 are needed, 0 known: measure in this order until 3 are
  H401b, H401c, H402a, H402c, H403b, …
```

## Move: the plan and the work sheet {#move}

With enough measurements the same command names the chargers:

```console
ONS L4-01
  move H401b            L1 → L2   terminals L1 ← L2, L2 ← L3, L3 ← L1
  move H401c            L1 → L3   terminals L1 ← L3, L2 ← L1, L3 ← L2
  move H402a            L1 → L3   terminals L1 ← L3, L2 ← L1, L3 ← L2
  worst conductor afterwards 91.7 %
```

`L1 ← L2` means that terminal L1 gets the wire that was on terminal L2. A three-phase charger turns
all three wires, so the rotating field keeps its direction. A move counts for the feeder and the
transformer above it, and no receiving conductor of either passes 95 %.

`--format sheet` prints the crew's work sheet as an HTML page in German, with room for the
measurements before and after:

```sh
fms rotation station.csv --chargers chargers.csv --format sheet > arbeitsblatt.html
```

The charger is part of the customer's installation. The move needs the customer's consent and a
registered electrician (§ 13 NAV). The sheet does not replace the operator's work instruction.

## Check: did it help? {#check}

Enter the new phases in the register. After some comparable evenings, export the station's readings
again, with the time from before the move:

```console
$ fms rotation station.csv --moved-at 2026-02-01T12:00:00+01:00
station      asset       phase-only      peak L1 / L2 / L3       since      peak L1 / L2 / L3  result
ONS          L4-01           55 min        109 / 78 / 75 %       0 min         91 / 90 / 81 %  cleared: 70 min at the load that overloaded it, no overload
```

| Result | Meaning |
|---|---|
| cleared | The asset carried the load that used to overload it, for half as long as the overload had lasted (at most two hours), and no conductor passed its rating |
| too early | No overload, but not enough load yet to say |
| not cleared | A conductor passed its rating again: plan again with the readings since the move |

## Document it {#document}

`--format markdown` writes the German entry for the measure documentation, for the plan and with
`--moved-at` for its effect. It gives numbers only and names no charger. `--format json` holds
everything, with the assumptions. The command exits with 0 when nothing is left to do, 1 when
something is and 2 when a file cannot be read.

`fms bench phases` carries the plan out on a four-wire power flow:
[how well it works](@/docs/benchmark.md#a-phase-the-balanced-view-cannot-see).
