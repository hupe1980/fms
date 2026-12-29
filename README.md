# FMS

FMS is an open-source Flexibilitätsmanagementsystem for distribution grid operators. It estimates a low-voltage feeder's loading, lets the planner ask the flexibility market a day ahead (UFTP), and calculates § 14a limits only when the grid needs them and its state is determinable (VDE FNN). Every input and decision goes into a hash-chained evidence log, any one record provable to its customer with a signed RFC 9162 proof, and each measure is documented for BK6-22-300. The edge service reads IEC 104 stations over IEC 62351-3, sends limits to a commissioned MSB within five minutes, and serves an operator desk, REST, MCP and signed webhooks.

> **Experimental.** These are pre-1.0 releases. APIs can change. Test with your counterparties before production use.

![The operator desk with the incident register searched to H304c: a confirmed power limit of 7.56 kW at its protected floor, with the estimated load, the decision threshold and the rule set behind it.](site/static/images/operator-desk.png)

![Live IEC 104 telemetry for the North station over IEC 62351-3: TLS 1.3 with post-quantum key exchange and the station's certificate subject, fresh 8 kW readings for T1 and H1, and the first sample in the measured trend.](site/static/images/live-telemetry-tls.png)

## Try it

```sh
brew install hupe1980/tap/fms   # or: cargo install fms
fms sim cold-snap
```

This compares the same synthetic feeder day with and without control. The operator desk runs from source, with Rust 1.96 or newer:

```sh
cargo run --locked --release -p fmsd -- serve --demo feeder-trends --port 0
```

The command prints the desk's local URL. Open **View measured trend** to inspect the station and premises readings. [Getting started](https://hupe1980.github.io/fms/docs/getting-started/)

With Docker instead, `just demo` serves the desk at http://127.0.0.1:8787/.

## Workspace

| Component | Purpose |
|---|---|
| [fms-core](https://github.com/hupe1980/fms/tree/main/crates/fms-core) | The decision core: estimation, Mindestleistung floors, limits and the evidence log. Pure: no socket, file or clock |
| [fms](https://github.com/hupe1980/fms/tree/main/crates/fms) | The command line: simulate feeders; benchmark the estimate against AC power flow and the day-ahead forecast against Chronos-3; verify, time, prove and sign evidence; report and document measures; plan and check phase rotations; compute operating envelopes |
| [fms-adapters](https://github.com/hupe1980/fms/tree/main/crates/fms-adapters) | Feeder import, IEC 104 telemetry with IEC 62351-3, Control Measures (with a signing mTLS sender) and OpenADR |
| [fms-events](https://github.com/hupe1980/fms/tree/main/crates/fms-events) | fms's event types, classifications and JSON Schemas; CloudEvents envelopes. `no_std` without features |
| [fms-service](https://github.com/hupe1980/fms/tree/main/crates/fms-service) | What a daemon beside fms needs: secrets, Standard Webhooks, probes and metrics, an inbox, an access gate, a clock |
| [fmsd](https://github.com/hupe1980/fms/tree/main/services/fmsd) | Edge service with the operator desk (feeder map included), read API, MCP, signed webhooks, the flexibility market service (register and signed event inbox), probes and metrics, and offline commands such as answering an `erasure@1`. Image: `ghcr.io/hupe1980/fmsd` (amd64, arm64) |
| [fms-lab](https://github.com/hupe1980/fms/tree/main/tools/fms-lab) | Development peers and controller rehearsals |
| [web/desk](https://github.com/hupe1980/fms/tree/main/web/desk) | React source for the operator interface embedded in `fmsd` |

Use `just desk` for frontend development. Run `just venv` once to install the power-flow oracle, then `just ci` for the workspace checks. [Operator guide](https://hupe1980.github.io/fms/docs/operator/) · [CLI reference](https://hupe1980.github.io/fms/docs/cli/) · [Dokumentation auf Deutsch](https://hupe1980.github.io/fms/de/) · [Changelog](CHANGELOG.md)

## Part of the Open Utility Stack

fms is the platform for the grid operator's flexibility management in the [Open Utility
Stack](https://hupe1980.github.io/open-utility-stack/), open source for energy, e-mobility
and telco. `fmsd` is the reference implementation: run it as it is, or build your own
service on `fms-core`, `fms-adapters`, `fms-events` and `fms-service`
([Build a service](https://hupe1980.github.io/fms/docs/build-a-service/)). It speaks the stack's role contracts (`flex-request@1`,
`flex-order@1`, `flex-settlement@1`, `flex-register@1`, `flex-offer@1`), so any system
that speaks them can work beside it or take its place. See the
[platforms](https://hupe1980.github.io/open-utility-stack/docs/platforms/) and the
[contracts](https://hupe1980.github.io/open-utility-stack/docs/contracts/).

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
