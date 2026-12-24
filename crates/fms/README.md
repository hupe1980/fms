# fms

The FMS command line, on [`fms-core`](https://crates.io/crates/fms-core): simulate a feeder
day with and without control, verify and report the evidence log, prove one record to its
customer without the rest of the log (RFC 9162, signed C2SP checkpoints), time each limit against the
five minutes of Ziff. 4.2, compute a connection's Mindestleistung, check an SR-ID, publish the
§ 14a figures and document each measure, plan a phase rotation from a
station's per-phase currents and check its result, and benchmark: the estimate against an AC
power flow, a sparse field study and measured households; limits on measured FeederBW feeder load;
a voltage-feedback controller; hidden phase overloads, faults and operating envelopes; and the
day-ahead feeder forecast against an open foundation model.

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
