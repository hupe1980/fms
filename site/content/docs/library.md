+++
title = "Library"
description = "Embed the fms-core decision engine in Rust: supply topology, measurements and a clock, send its commands, and keep its hash-chained evidence log."
weight = 41

[extra]
seo_title = "fms-core, a § 14a decision engine in Rust"
group = "reference"
+++

`fms-core` is the decision engine on its own: no socket, database or clock. You supply the topology, observations and time; it returns commands, releases and evidence.

```rust,ignore
use fms_core::prelude::*;

let grid = GridSpec { v_nom_kv: 0.4, transformer, lines };          // e.g. from a CIM export
let mut engine = Engine::new(Topology::new(grid)?, connections, RuleSet::bk6_22_300())?;
let mut log = Log::new();

loop {
    let now = clock.now();
    log.extend(now, engine.step(Input::Measurements(meters.drain()), now));
    log.extend(now, engine.step(Input::Profiles(forecast.at(now)), now));
    for out in engine.step(Input::Tick, now) {
        if let Output::Command(c) = &out { transport.send(c)?; }
        if let Output::Release(r) = &out { transport.release(r)?; }
        log.append(now, out);
    }
    for ack in transport.acknowledgements() {
        log.extend(now, engine.step(Input::Ack { connection: ack.connection, msg: ack.msg }, now));
    }
}
```

- `Engine::new` refuses a rule set that breaks a legal bound, and master data that does not fit the topology.
- Every `Command` carries `limit ≥ floor`, an end time `valid_until` and a `reason`. Each `command::InputRef` in `reason.inputs` records the source, measurement time and a `ReadingTarget::Connection` or `ReadingTarget::Asset`. A retry keeps the original references.
- `engine.view()` gives the last cycle's transformer estimate and congestions for a display.
- `fms_core::evidence::{documentation, publication}` turn the log into reports.
- `fms_core::transparency::{head, Inclusion, Consistency}` give the log's RFC 9162 tree head and prove one record, or the log's growth, to someone without the log. The log's records are unchanged. [Prove one record](@/docs/evidence.md#prove-one-record)

`Log::from_jsonl` reads a complete evidence file and verifies its chain; `Output::from_json` reads a single event. Both use FMS's own decoder for fractional readings and integer identifiers, even in a build where another dependency enables arbitrary-precision JSON.

`cargo add fms-core` adds the engine; the feature `sim` adds the feeder simulator. The command line is the separate crate `fms`. For the API reference, run `cargo doc --locked -p fms-core --no-deps --open` from the workspace root.

## Commissioned feeders

Deserialize a feeder's inventory to `Vec<fms_core::commission::Premises>` and pass it to `Commissioning::resolve`. `preview(&rules, date)` gives a dated, serializable explanation. Move the validated layout into `Engine::commissioned(topology, layout, rules)`. Measurements and profiles reference IDs from `engine.connections()`; commands and replies reference IDs from `engine.targets()`. Each commissioned command includes the parent premises, eligible units and floor calculation; the `connection` field of a dispatch record names its addressable target. [Executable example](@/docs/feeder-replay.md#commission-direct-and-ems-targets)

## Observe a decision cycle

`Engine::tick_with_snapshot(now, observe)` returns the same outputs as a tick and passes the observer a borrowed estimator snapshot, or `None` when the rule set is inactive. Each physical load has a `Quality`: `Measured`, `Reconciled` or `Pseudo`. The estimator reports excluded asset observations as `RejectedAsset` with asset, source, measurement time and reason. A rejected engine event carries the original `InputRef` and its rejection reason. [Observation coverage](@/docs/feeder-replay.md#review-observation-coverage)

A station's busbar voltage enters as `Reading::Busbar { phase, volts }`. `Snapshot::supply_voltage` then estimates the voltage a customer sees at a node and phase; `Snapshot::voltage` stays the drop from a nominal busbar. `RuleSet::voltage_reference` says which one decides. `Profile::shared` names the part of a forecast's error that every connection has in common. [Grid state](@/docs/grid-state.md#voltage-band)

A commissioned `Release` carries the original command's `assignment`; its parent connection is `assignment.premises`. The Control Measures adapter checks the recorded SR-ID and control mode against the supplied registration before it encodes a limit or a release.

`EvidenceHead` hashes engine output incrementally, with the same sequence and encoding as `Log`. `fmsd compare` uses it to compare two evidence heads while keeping only the first detailed difference. `publication` over a static register is a simulation preview; field reporting uses the dated register and reviewer approval. [Monthly review](@/docs/evidence.md#review-a-reporting-month)

`fms_core::congestion::assess(&topology, asset, &forecast)` gives, for each imbalance settlement period (ISP), the forecast flow through one asset, its spread, the rating and the excess of the P95 band. fmsd's [flexibility market](@/docs/flexibility-market.md) commands build on it.

## Per-unit values and phase assessment

`Topology::new` takes the feeder in volts, ohms and kilowatts and holds it in per-unit values on the transformer's base (`s_base`, `z_pu`). The decision reads nothing else, so one rule set fits every voltage level. `fms_core::phases::assess(&series, trigger, margin)` reads a station's per-phase currents for one asset and returns a `Verdict` (`within-rating`, `controlled`, `rotate`, `reinforce`) with the fewest single-phase chargers to move and where. `phases::from_csv` reads the format `fms rotation` takes; `phases::ASSUMPTIONS` names the engineering judgement behind a proposal.

`fms_core::rotation::plan(&series, &chargers, trigger, margin)` names the chargers to move, or to measure first, from a register of measured phases (`rotation::chargers_from_csv`). `rotation::effect(&series, moved_at, trigger, margin)` compares the station before and after. [Rotate the phases](@/docs/phase-rotation.md)

`fms_core::delivery::judge(&baseline, &metered, &requested, window, step_h)` gives the energy delivered, the intervals that fell short and the rebound after the window; it returns `None` for a series with a gap. [Envelopes](@/docs/benchmark.md#operating-envelopes)
