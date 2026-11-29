# FMS

FMS is a standalone Flexibilitätsmanagementsystem for distribution grid operators. It estimates loading on a low-voltage feeder, calculates § 14a demand limits and records the inputs and decisions for review. The edge service can observe an IEC 104 station in shadow mode. Protocol dispatch to simulated counterparts runs in the development lab.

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
| [fmsd](https://github.com/hupe1980/fms/tree/main/services/fmsd) | Edge service with the operator desk, read API, MCP, signed webhooks and offline commands such as answering an `erasure@1`. Image: `ghcr.io/hupe1980/fmsd` (amd64, arm64) |
| [fms-lab](https://github.com/hupe1980/fms/tree/main/tools/fms-lab) | Development peers and controller rehearsals |
| [desk](https://github.com/hupe1980/fms/tree/main/desk) | React source for the operator interface embedded in `fmsd` |

Use `just desk` for frontend development. Run `just venv` once to install the power-flow oracle, then `just ci` for the workspace checks. [Operator guide](https://hupe1980.github.io/fms/docs/operator/) · [CLI reference](https://hupe1980.github.io/fms/docs/cli/) · [Changelog](CHANGELOG.md)

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
