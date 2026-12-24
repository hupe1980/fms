# fms-core

The decision core of FMS, a Flexibilitätsmanagementsystem for § 14a EnWG. Supply a radial
topology, commissioned premises, a dated rule set and timestamped observations.
`Engine::step(input, now)` returns limits, releases and alarms, each with the inputs and the
clause behind it; the hash-chained `evidence::Log` records them. The caller owns the clock
and the transport: the core opens no socket and file and reads no clock.

| Cargo features | Build |
|---|---|
| none | Per-unit estimation with the VDE FNN determinability gate, Mindestleistung floors (computed by metering's `grid::para14a`), limits under a named curtailment rule, receipts, evidence, RFC 9162 tree heads and proofs over it (`merkle`, `transparency`); `phases` assesses a station's per-phase currents, `rotation` names the chargers to move or to measure and checks the result, `delivery` judges a request by delivery and rebound |
| `sim` | Plus the closed-loop feeder simulator, its truth an AC power flow ([gridflow](https://crates.io/crates/gridflow)), balanced or four-wire on an unbalanced day, a voltage-feedback baseline, measured households and operating envelopes |

```sh
cargo add fms-core
cargo doc --locked -p fms-core --no-deps --open
```

The command line is the crate [`fms`](https://crates.io/crates/fms).
[Embed the engine](https://hupe1980.github.io/fms/docs/library/)
