# FMS

FMS is a Flexibilitätsmanagementsystem for distribution grid operators. It estimates the loading of a low-voltage feeder, asks the local flexibility market first (UFTP), calculates § 14a limits when it must, and records every input and decision in a hash-chained evidence log. The edge service reads IEC 104 stations over IEC 62351-3 in shadow mode and serves an operator desk, REST, MCP and signed webhooks.

> **Experimental.** These are pre-1.0 releases. APIs can change. Test with your counterparties before production use.

![The operator desk with the incident register searched to H405c: a confirmed power limit of 10.5 kW at its protected floor, with the estimated load, the decision threshold and the rule set behind it.](site/static/images/operator-desk.png)

![Live IEC 104 telemetry for the North station over IEC 62351-3: TLS 1.3 with post-quantum key exchange and the station's certificate subject, fresh 8 kW readings for T1 and H1, and the first sample in the active power trend.](site/static/images/live-telemetry-tls.png)

## Try it from source

Requires Rust 1.96 or newer. Run these from the workspace root.

```sh
cargo run --locked --release -p fms -- sim cold-snap
cargo run --locked --release -p fmsd -- serve --demo feeder-trends --port 0
```

The first command compares the same synthetic feeder day with and without control. The second prints the local operator desk URL. Open **View active power trend** to inspect the station and premises readings. [Getting started](https://hupe1980.github.io/fms/docs/getting-started/)

## Workspace

| Component | Purpose |
|---|---|
| [fms](https://github.com/hupe1980/fms/tree/main/crates/fms) | Decision engine, simulator and command-line tools for evidence and reporting |
| [fms-adapters](https://github.com/hupe1980/fms/tree/main/crates/fms-adapters) | Feeder import, IEC 104 telemetry with IEC 62351-3, Control Measures and OpenADR |
| [fmsd](https://github.com/hupe1980/fms/tree/main/services/fmsd) | Edge service with the operator desk (feeder map included), read API, MCP, signed webhooks, the flexibility market service (register and signed event inbox), probes and metrics, and offline commands such as answering an `erasure@1`. Image: `ghcr.io/hupe1980/fmsd` (amd64, arm64) |
| [fms-lab](https://github.com/hupe1980/fms/tree/main/tools/fms-lab) | Development peers and controller rehearsals |
| [desk](https://github.com/hupe1980/fms/tree/main/desk) | React source for the operator interface embedded in `fmsd` |

Use `just desk` for frontend development. Run `just venv` once to install the power-flow oracle, then `just ci` for the workspace checks. [Operator guide](https://hupe1980.github.io/fms/docs/operator/) · [CLI reference](https://hupe1980.github.io/fms/docs/cli/) · [Changelog](CHANGELOG.md)

## Part of the Open Utility Stack

fms is the platform for the grid operator's flexibility management in the [Open Utility
Stack](https://hupe1980.github.io/open-utility-stack/), open source for energy, e-mobility
and telco. Its services are a reference implementation: run them as they are, or build
your own on its published crates. It speaks the stack's role contracts (`flex-request@1`,
`flex-order@1`, `flex-settlement@1`, `flex-register@1`, `flex-offer@1`), so any system
that speaks them can work beside it or take its place. See the
[platforms](https://hupe1980.github.io/open-utility-stack/docs/platforms/) and the
[contracts](https://hupe1980.github.io/open-utility-stack/docs/contracts/).

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
