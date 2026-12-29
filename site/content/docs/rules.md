+++
title = "The rules"
description = "BNetzA BK6-22-300 and the VDE FNN Hinweise as FMS executes them, clause by clause: who is controllable, the Mindestleistung, when and how to reduce."
weight = 32

[extra]
seo_title = "BNetzA BK6-22-300 and VDE FNN rules, clause by clause"
group = "engine"
+++

Every number below is a field of a `RuleSet` and covered by a test. A rule set is dated data:
every command records the edition it was made under, and a recording replays under that edition.
Because a rule set is configuration, and configuration can be edited, `RuleSet::validate` refuses
any value outside the legal bounds.

| Edition | Valid from | Voltage control acts below | Voltage from | Heat pumps are summed |
|---|---|---|---|---|
| `bk6-22-300/netzorientiert/2026-12` (current) | 1 March 2025 | 0.91 p.u. (−9 %) | the measured busbar | per operator |
| `bk6-22-300/netzorientiert/fnn-2025-03` | 1 March 2025 | 0.91 p.u. (−9 %) | a nominal busbar | per connection |
| `bk6-22-300/netzorientiert` | 1 January 2024 | 0.928 p.u. (−7.2 %) | a nominal busbar | per connection |

Each edition corrects the one below it, and new decisions use the current one. The first took the
−8 % of FNN Hinweis 2c for the whole permitted voltage drop; it is 80 % of the 10 % that DIN EN 50160
permits. The second summed the heat pumps of different operators and ignored what the station
measures at its busbar.

## Who is controllable

| Rule | Clause |
|---|---|
| Non-public charging points, heat pumps incl. Heizstab, space cooling, storage when charging | Ziff. 2.4.1 |
| Netzanschlussleistung **above** 4.2 kW, on low voltage | Ziff. 2.4.1 |
| Several heat pumps (or cooling units) **of one operator** behind one connection are **one** SteuVE if their sum is above 4.2 kW | Ziff. 2.4.2 |
| Qualifying devices commissioned from 1 January 2024 participate, subject to the documented special-rights and space-use exceptions | Ziff. 3.1.b |
| Eligible pre-2024 devices with a prior § 14a reduced charge enter by 1 January 2029. Other eligible legacy devices can transfer voluntarily. Night storage keeps its separate regime. | Ziff. 10.1–10.4 |
| Technical exemption requires evidenced inability to control, unreasonable retrofit effort and commissioning by 31 December 2026 | Ziff. 10.6 |

**Two operators behind one connection.** Ziff. 2.4.2 speaks only of the connection; the
Bundesnetzagentur [reads it per operator](https://www.bundesnetzagentur.de/DE/Vportal/Energie/SteuerbareVBE/artikel.html),
for the Mindestleistung too. FMS follows that reading, and it never lowers a floor:

| Heat pumps of two operators | Summed | Per operator |
|---|---|---|
| 8 + 8 kW, direct control | 6.4 kW | 8.4 kW |
| 8 + 8 kW, one EMS | 6.4 kW | 7.56 kW |
| 3 + 3 kW | one SteuVE, 4.2 kW | not controllable |

The operator is a field of each device in the feeder model, so check it when you commission.

## What is owed: the Mindestleistung

| Mode | Floor | Clause |
|---|---|---|
| Direktansteuerung | 4.2 kW per SteuVE; 0.4 × power for heat pumps or cooling above 11 kW | Ziff. 4.5.1 |
| One EMS | Base + (n − 1) · GZF · 4.2 kW, GZF 0.8 … 0.45. The base is 4.2 kW, or 0.4 × the largest thermal SteuVE (heat pumps or cooling) when it exceeds 11 kW. | Ziff. 4.5.2 |
| Relay (W4) | holds every SteuVE at the minimum | FNN Hinweis 2a |

The operator chooses direct or EMS control per eligible unit. Each commissioned target receives
its own protected floor in whole watts.
[Mixed-premises walkthrough](@/docs/feeder-replay.md#commission-direct-and-ems-targets)

FMS computes the floors with [metering](https://crates.io/crates/metering)'s `grid::para14a`,
the same code energy managers use, so the floor FMS documents is the floor a device enforces. A
test compares both over every device mix up to the thresholds. A rule set whose numbers metering
cannot compute (a minimum other than 4.2 kW, a thermal threshold other than 11 kW, a GZF outside
(0, 1]) is refused when it is loaded.

A `Limit` can only be built through the floor computation. A request below the floor is raised
to it, and the command records that it was.

## When a reduction may happen

- **Netzorientiert** (Ziff. 4). A reduction needs a congestion that the
  Netzzustandsermittlung establishes. It lasts as long as it is necessary; there is no fixed
  maximum. FMS starts one only when the estimate is *determined* in the sense of FNN Hinweis
  2e: its 99th-percentile error is within 10 % of the rating for current, or 2 % for voltage
  ([Grid state](@/docs/grid-state.md#determined-or-not)). Measurements older than five minutes
  are not used.
- **Five minutes to the MSB** (Ziff. 4.2, FNN Hinweis 2g). A limit counts as issued without delay
  when it leaves for the MSB within five minutes of the grid state determination. FMS checks the
  original decision time against the clock immediately before sending; an older limit needs a
  new decision. `fms timing` reads the delays from the evidence log.
  [Runnable timing exercise](@/docs/protocol-lab.md#rehearse-a-delayed-grid-result)
- **Trigger** (FNN Hinweis 2c). The grid operator may act from 80 % of the permissible loading
  (temperature-dependent) or of the permitted voltage drop, which is −8 % of nominal. FMS acts at
  90 % by default, for voltage at −9 %, and a rule set that acts earlier than −8 % is refused. For
  loading it aims 5 % below the trigger.
- **Which voltage** (DIN EN 50160). The band holds at the customer, so a station that measures its
  busbar decides from there. Limits still answer only for the feeder's own drop.
  [The voltage band](@/docs/grid-state.md#voltage-band)
- **Präventiv** (Ziff. 10.5). Planning data are allowed only where netzorientierte control is
  not yet possible:
  - at most two hours per day;
  - for at most 24 months per Netzbereich;
  - never after 31.12.2028.

  In FMS the depth tapers over the last half hour of a household's daily budget, and a release
  forced by the budget is never deferred.

## How it is shared

- **Non-discriminatory** (Ziff. 4.3). Ziff. 4.3 presumes that every SteuVE of the Netzbereich
  relieves the grid equally, and it prescribes no formula. FMS gives every SteuVE it draws on the
  same depth α: each may draw `floor + (1 − α) · (installed − floor)`. By default that is the
  whole Netzbereich. `--selection downstream` limits it to the SteuVE behind the congested
  asset, and `fms sim` shows what each reading costs
  ([Simulator](@/docs/simulator.md#from-a-feeder-decision-to-a-protocol-order)).
- **Stepwise back** (Ziff. 4.3, FNN Hinweis 2c). The depth returns in 15-minute slots, by half of
  what remains, and only with margin to spare. Every command carries an end time (60 minutes by
  default) and is renewed while needed.

## What is recorded and published

- **Documentation** (Ziff. 7). Every command carries its reason: the asset, the estimate and its
  uncertainty, the relief needed, the measurements used, and the rule set. Records are kept for
  at least two years (Ziff. 7.3). In the simulator the acknowledgements are simulated; in the
  field, execution is evidenced by a partner response with agreed semantics.
  [Evidence](@/docs/evidence.md#document-each-measure)
- **VNBdigital** (Ziff. 8.4, BDEW format v1.0). The publication is monthly, by the 15th, with
  one row per Netzbereich:
  - NeBe-ID and PLZ;
  - type of control;
  - the maximum registered SteuVE population in the dated area register, as the BDEW
    application guide of May 2025 asks;
  - hours with any intervention;
  - Eingriffsintensität: the withheld share of the area's registered kW, weighted by duration,
    over the month;
  - the measure and its expected completion.
