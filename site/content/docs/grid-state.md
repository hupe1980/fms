+++
title = "Grid state"
description = "How FMS estimates load and voltage with stated uncertainty, refuses implausible measurements, and limits nobody when the grid state is not determinable."
weight = 30

[extra]
seo_title = "Low-voltage grid state estimation (VDE FNN)"
group = "engine"
+++

Netzorientierte Steuerung may only limit a device when the grid operator has established a
congestion from the actual grid state (BK6-22-300 Ziff. 4). FMS therefore estimates every
loading and voltage together with its uncertainty, and acts only when that uncertainty is small
enough.

## The estimator

Every connection's load starts as a Gaussian: its profile's expected value and spread. Without a
profile, the prior is uninformative, bounded only by the fuse. Each fresh measurement is a linear
observation of those loads:

- a smart meter gateway's TAF 10 value observes one connection;
- the transformer at the Ortsnetzstation observes their sum;
- an LV feeder measured at the busbar observes the sum of its branch.

Each measurement is folded in by the exact Gaussian update over the full covariance: a Kalman
step, which on this problem is weighted least squares.

A measurement at a feeder's sending end includes the losses of everything beyond it. The
predicted losses are subtracted before the reading updates the loads, so they are not counted
twice.

FMS's own limits are part of the estimate. A profile does not know them, and a meter value does not
know those that came after it. What they take off is subtracted, with its uncertainty while a
household may still be reacting, so a station reading after an order is not mistaken for an error.

Flows and voltages are linear in the loads: a cable carries everything behind it, and the voltage
drops by `R · P / V²` along the path. Their mean and standard deviation therefore follow exactly
from the posterior. A second-order term adds each section's I²R losses, which grow as the voltage
sags.

## Checked against pandapower and Power Grid Model

The oracle test builds the same feeder in two independent engines, pandapower and LF Energy's
Power Grid Model, loads it near its rating, and solves the full AC equations in each:

| | Agreement | Test bound |
|---|---|---|
| line and transformer flows | 0.03 % of rating | 1 % |
| node voltages | 0.003 p.u. | 0.005 p.u. |
| losses | 0.1 kW of ~13 kW | — |

```console
$ pip install pandapower power-grid-model
$ FMS_REQUIRE_ORACLES=1 cargo test --release -p fms-core --features sim --test grid_oracle -- --nocapture
```

In the simulator, the truth is an AC power flow. On the days the station measures, the
transformer estimate's mean error is 0.2–1.3 kW on a 400 kVA transformer, and its stated 95 %
interval holds the truth in at least 98 % of cycles; a test fails if it covers less than 95 %. Against the FNN bounds, the 99th
percentile of the current error is 4–6 % of the rating and of the voltage error 0.2–0.3 % of
U<sub>n</sub> ([Benchmarks](@/docs/benchmark.md)). The voltage figure holds on a balanced feeder whose
line data are right; on measured houses the error is larger
([Measured households](@/docs/benchmark.md#measured-households)).

## Determined or not

The estimate of every asset carries its σ. FMS calls it *determined* when 2.326 σ (the 99th
percentile) is within 10 % of the rating, or within 2 % for voltage, as FNN Hinweis 2e asks. An
undetermined asset gets no new netzorientierte reduction.

Before that, the feeder as a whole must be determinable. The FNN Hinweis Netzzustandsermittlung,
Table 1, says for a radial feeder how many connections must deliver fresh TAF 10 values,
depending on what the Ortsnetzstation measures:

| At the Ortsnetzstation | Share of connections that must deliver TAF 10 values |
|---|---|
| every LV feeder measured | 15 % |
| the transformer total | 30 % |
| nothing | 70 % |

Below that share the grid state is *not determinable*: FMS limits nobody, and one
`not-determinable` alarm names the setup, the share and what is required. A refused transformer
reading does not count as a station measurement. When the share is reached again, a
`determinable` alarm closes it. The desk shows the feeder's setup and share above its activity.
Limits already sent run to their end; none is renewed while the feeder is not determinable. On
the reference day `dark-station`, half the connections are metered and the station measures
nothing: no limit, one alarm.

## The voltage band {#voltage-band}

A station that measures its low-voltage busbar tells the FMS what the medium-voltage grid does. With
that reading the FMS estimates each node and phase in volts and compares it with the ±10 % of
230 V that EN 50160 allows. The desk shows an open alarm when a node is out with 95 % confidence,
and closes it once every node is 1 % inside again. A reading below 115 V or above 345 V is refused.

**Limits start from the same reading.** A station at 1.02 p.u. has room that a nominal busbar would
hide, and one at 0.98 p.u. reaches its limit sooner. Three rules keep the reading honest:

- **All three phases, fresh.** The lowest one decides. Without them the FMS assumes a nominal busbar,
  and the reason of every limit says which of the two it used.
- **Customers answer for their own feeder.** Where the busbar alone is at 0.91 p.u. or below, the
  medium-voltage grid or the transformer tap is the cause. Then only the feeder's own drop counts,
  and the alarm asks for a look at the station.
- **A lost reading changes nothing.** Limits in force stand and run to their end. None is changed or
  renewed until the reading returns or they have ended.

[Connect a busbar point](@/docs/telemetry.md#commission-a-source)

## When every profile is wrong at once {#shared-error}

The σ of a profile says how far one household may be off, independently of its neighbours. A cloud or
a voltage dip is not independent: it moves every roof together. `Profile.shared` carries that common
part, for example a quarter of the expected feed-in. The FMS then believes a station reading that
all profiles contradict in the same direction, and one metered roof never corrects another. Left
out, the errors count as independent.

## Bad data

A smart meter is the only direct observation of its connection, so there is nothing redundant to
test it against. It is checked for plausibility instead: finite, within 1.1 × its fuse, and its
SteuVE share within what is installed. Station measurements *are* redundant: they are tested together
against everything else, and while one is more than 5 σ off, the one furthest off is refused before
use. Where two contradict each other and nothing says which is wrong, both go. Refused in two
cycles, with no accepted reading in between, it raises an `inconsistent` alarm for someone to look
at; the next accepted reading clears it. On `lying-sensor` the transformer reading is spoofed 80 % high and one meter claims 120 kW: both are refused, and
nothing is sent.
