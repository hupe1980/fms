+++
title = "How it works"
description = "How FMS turns measurements into a grid state, limits controllable devices under § 14a, tracks each command and records the evidence."
weight = 2

[extra]
seo_title = "How § 14a grid-oriented control works"
group = "start"
+++

```text
measurements ─▶ grid state ──posterior──▶ decision ──commands──▶ dispatch ─▶ MSB ─▶ Steuerbox
profiles     ─▶ (estimator)  mean + σ     (controllers) + reasons (tracker)  ◀─ acknowledgements
                                             │ every output
                                             ▼
                                          evidence ─▶ documentation · VNBdigital
```

## One engine, no I/O

`Engine::step(input, now)` takes one input and the time and returns what it caused. The engine owns no socket, thread, database or clock. Measurements, profiles, acknowledgements, a lost channel and an operator’s instruction are all inputs; a `Tick` runs a control cycle. Replaying the original timestamped inputs reproduces every decision. The simulator and the edge service run the same engine.

## The cycle

1. **Bookkeeping.** Unacknowledged commands are retried; after the last attempt the resource is *unknown*. Expired limits end.
2. **Grid state.** The estimator turns fresh measurements and profiles into a posterior over every connection. Flows and voltages follow, each with a standard deviation. See [Grid state](@/docs/grid-state.md).
3. **Decision.** Every cable, the transformer and the worst voltage have a controller. A controller acts when its estimate is *determined* and crosses the trigger. It holds a depth from 0 to 1 that applies to every controllable device (SteuVE) it draws on. See [Decision](@/docs/decision.md).
4. **Changes.** Deeper reductions go out first, then stepwise restores, then releases. The rule set caps how many resources change state in one cycle (by default half of the feeder’s). Renewals keep end times ahead.
5. **Evidence.** Every output goes to the hash-chained log. See [Evidence](@/docs/evidence.md).

## What the FMS believes is in effect

| State | Meaning | Planning assumes |
|---|---|---|
| Idle | no reduction | nothing |
| Commanded | sent, not yet acknowledged | the commanded limit |
| Confirmed | the Steuerbox acknowledged it | the commanded limit |
| Failsafe | channel lost; the EMS holds its failsafe value for 2–24 h | the failsafe value, then nothing |
| Unknown | never acknowledged | nothing: the conservative assumption for the grid |
