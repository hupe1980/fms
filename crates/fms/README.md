# fms

The FMS command line, on [`fms-core`](https://crates.io/crates/fms-core): simulate a feeder
day with and without control, verify and report the evidence log, time each limit against the
five minutes of Ziff. 4.2, compute a connection's Mindestleistung, check an SR-ID, publish the
§ 14a figures and document each measure, and benchmark the estimate against an AC power flow,
measured FeederBW feeder load and a voltage-feedback controller, and find a phase overload the
balanced estimate cannot see.

```sh
cargo install fms
fms sim cold-snap
fms floor --help
fms bench accuracy
fms bench baseline
fms bench phases
```

From the workspace root: `cargo run --locked --release -p fms -- sim cold-snap`.
[Command reference](https://hupe1980.github.io/fms/docs/cli/)
