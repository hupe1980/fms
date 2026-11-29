+++
title = "Library"
description = "Embed the decision engine and supply its topology, observations and clock."
weight = 9
+++

```rust,ignore
use fms::prelude::*;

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

- `Engine::new` refuses a rule set that breaks a legal bound, and master data that does not
  fit the topology.
- Every `Command` carries `limit ≥ floor`, an end time `valid_until`, and a `reason`. Each `command::InputRef` in `reason.inputs` records the source, measurement time and a `ReadingTarget::Connection` or `ReadingTarget::Asset`. A retry retains the original references.
- `engine.view()` gives the last cycle's transformer estimate and congestions for a display.
- `fms::evidence::{documentation, publication}` turn the log into reports.

Read a complete evidence file with `Log::from_jsonl` to verify the chain. For a single JSON event, use `Output::from_json`. Both use FMS's replay decoder for fractional readings and integer identifiers, including in a build that enables arbitrary-precision JSON through another dependency.

The default `cli` feature builds the command-line tool and enables `sim`. Use `default-features = false` to embed only the decision engine. Run `cargo doc --locked -p fms --no-deps --open` from the workspace root for the API reference.

## Commissioned feeders

Deserialize a feeder's inventory to `Vec<fms::commission::Premises>` and pass it to `Commissioning::resolve`. Call `preview(&rules, date)` for a dated, serializable explanation. Move the validated layout into `Engine::commissioned(topology, layout, rules)`. Measurements and profiles reference IDs from `engine.connections()`. Commands and replies reference IDs from `engine.targets()`. Each commissioned command includes the parent premises, eligible units and floor calculation. The `connection` field of a dispatch record identifies its addressable target. [Executable example](@/docs/feeder-replay.md#commission-direct-and-ems-targets)

## Observe a decision cycle

`Engine::tick_with_snapshot(now, observe)` returns the same outputs as a tick and gives the observer a borrowed estimator snapshot. The observer receives `None` when the rule set is inactive. Each physical load exposes `Quality::Measured`, `Reconciled` or `Pseudo`. The estimator reports excluded asset observations as `RejectedAsset` with the asset, source, measurement time and reason. A rejected engine event carries the original `InputRef` and its rejection reason. [Observation coverage](@/docs/feeder-replay.md#review-observation-coverage)

A commissioned `Release` carries the original command’s `assignment`. Read its parent connection from `assignment.premises`. The Control Measures adapter checks the recorded SR-ID and control mode against the supplied registration before it encodes either a limit or a release.

`EvidenceHead` incrementally hashes engine output using the same sequence and encoding as `Log`. The paired replay CLI uses it to compare both evidence heads while retaining only the first detailed difference. The library's static-register `publication` projection is a simulation preview. The field workflow uses the dated register and reviewer approval. [Monthly review](@/docs/evidence.md#review-a-reporting-month)

## Flexibility market documents

FMS is the grid operator in a local flexibility market: it asks aggregators for flexibility, orders it and settles it. Enable `fms-adapters`' `flex` feature to turn the UFTP 3.1 messages from the `uftp` crate into the Open Utility Stack's profile documents, and back:

| Direction | Function | Document |
|---|---|---|
| out | `flex::request(&FlexRequest)` | `flex-request@1` |
| out | `flex::order(&FlexOrder)` | `flex-order@1`: the option's power and price, unscaled, as on the wire; the activation factor applies once, at settlement |
| out | `flex::settle(&meta, currency, &order, &settlement, penalty)` | `flex-settlement@1` from a `flexibility::settle` result, with `settlement_digest` |
| out | `flex::settlement(&meta, currency, &order, &item)` | `flex-settlement@1` from a FlexOrderSettlement item |
| in | `flex::read_offer(data)` then `flex::offer(&doc, time, conversation)` | a UFTP `FlexOffer` that has passed uftp's rules |

`market.conversation_id` carries UFTP's ConversationID when it is not the message's own: an order or settlement answering an offer names its conversation, and an offer's stated conversation wins over the one `flex::offer` is given.

The grid operator's market loop builds on the same documents ([guide](@/docs/flexibility-market.md)):

| Step | Function | Result |
|---|---|---|
| assess | `fms::congestion::assess(&topology, asset, &forecast)` | per ISP the asset's forecast flow, σ, rating and the P95 band's excess, in the decision core |
| ask | `flex::market::request(header, expiration, rating_w, &needs)` | a UFTP FlexRequest, `requested` where a need is, or `None` |
| order | `flex::market::select(&request, &needs, &offers, currency, at)` | FlexOrders in merit order, the shortfall per ISP and the skipped offers with reasons |
| settle | `flex::read_order(data)`, `flex::wire_order(&doc, at)`, then `flex::settle` | the order back on the wire, settled by `flexibility` |

The module returns documents only. fmsd's one event catalogue (`services/fmsd/src/review/events.rs`) puts them in structured CloudEvents: `dataschema` is the profile URN (`urn:open-utility-stack:flex-order:1`), `subject` and `partitionkey` are the congestion point of a request or the `client_reference` of an order and its settlement, a request is `internal` and an order or settlement `confidential`. An offer is accepted by its `dataschema` alone, and an unknown classification is refused.

The mapping refuses what a profile cannot say rather than guessing. That covers a request ISP without a disposition, a baseline named both as a D-Prognosis and as a method, a `BaselineReference` that is not a `flexibility` method id such as `mbma@1`, a power beyond ±2^53 W, and a price whose `scale` does not match its digits. Each refusal names the field. A settlement's `power_deficiency` is always a magnitude: uftp carries it with the order's sign, and the mapping drops that sign.
