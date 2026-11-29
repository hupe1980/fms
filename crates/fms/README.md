# fms

A Rust decision engine for low-voltage feeder congestion. Supply a radial topology, commissioned premises, a rule set and timestamped observations. `Engine::step` returns decisions, releases and alarms. The caller owns the clock and transport.

| Cargo features | Build |
|---|---|
| `--no-default-features` | Library for estimation, control and evidence |
| `--no-default-features --features sim` | Library plus the closed-loop feeder simulator |
| `cli` (default) | The `fms` binary and simulator |

From the workspace root:

```sh
cargo run --locked -p fms -- floor --help
cargo run --locked --release -p fms -- sim cold-snap
cargo doc --locked -p fms --no-deps --open
```

[Embed the engine](https://hupe1980.github.io/fms/docs/library/) · [Command reference](https://hupe1980.github.io/fms/docs/cli/)
