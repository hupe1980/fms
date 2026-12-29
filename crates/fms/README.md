# fms

The FMS command line, on [`fms-core`](https://crates.io/crates/fms-core):

- **Simulate** a feeder day with and without § 14a control.
- **Verify, report and prove** the evidence log: one record for its customer without the rest of
  the log (RFC 9162, signed C2SP checkpoints), each limit against its five minutes, each measure
  documented, the § 14a figures published.
- **Compute** a connection's Mindestleistung, check an SR-ID, plan a phase rotation from a
  station's per-phase currents and check its result.
- **Benchmark** the estimate against an AC power flow, limits on measured feeder load, and the
  day-ahead forecast against an open foundation model.

```sh
cargo install fms
fms sim cold-snap
fms floor --help
fms bench accuracy
fms bench baseline
fms bench phases
fms rotation station.csv
```

From the workspace root: `cargo run --locked --release -p fms -- sim cold-snap`.
[Command reference](https://hupe1980.github.io/fms/docs/cli/)
