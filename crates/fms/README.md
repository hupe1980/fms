# fms

The FMS command line, on [`fms-core`](https://crates.io/crates/fms-core): simulate a feeder
day with and without control, verify and report the evidence log, compute a connection's
Mindestleistung, check an SR-ID, publish the § 14a figures, and benchmark the estimate against
an AC power flow and measured FeederBW feeder load.

```sh
cargo install fms
fms sim cold-snap
fms floor --help
fms bench accuracy
```

From the workspace root: `cargo run --locked --release -p fms -- sim cold-snap`.
[Command reference](https://hupe1980.github.io/fms/docs/cli/)
