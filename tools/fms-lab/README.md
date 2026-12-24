# fms-lab

Development peers for exercising FMS on loopback. Install from the workspace root with `cargo install --locked --path tools/fms-lab`.

| Exercise | Commands |
|---|---|
| IEC 104 feeder telemetry | `iec104-station` supplies a synthetic outstation for `fmsd monitor`; `--tz cet-cest` (or `±HH:MM`) tags station time, `--hold-secs` keeps the station up. [Walkthrough](https://hupe1980.github.io/fms/docs/telemetry/) |
| Failover | `cluster-identities` creates three nodes for `fmsd monitor --cluster` on loopback. [Walkthrough](https://hupe1980.github.io/fms/docs/failover/) |
| Control Measures v1 | `msb-identities` creates local role credentials. Run `msb-peer` and `dispatch-demo` in separate terminals to capture the order and reply. [Two-target rehearsal](https://hupe1980.github.io/fms/docs/protocol-lab/#rehearse-partial-delivery-to-two-ems-targets) |
| OpenADR 3 (1.1.0) | `fms-lab openadr-site-cap > applied.json` writes a recording for **OpenADR rehearsal** in the desk. Use `--missed` for an acknowledged cap with no measured reduction. [Walkthrough](https://hupe1980.github.io/fms/docs/protocol-lab/#review-an-openadr-site-cap) |
| Evidence in a factlog journal | `cargo test -p fms-lab --test transparency`: a simulated day's evidence as [factlog](https://github.com/hupe1980/factlog) facts, proven record by record; its tree root matches fms's own. |

The receiving peers decode what FMS sends with [`flexibility`](https://github.com/hupe1980/flexibility), an independent exact-watt library, rather than FMS code. Run `cargo test --locked -p fms-lab` to verify the peers, or `just cls-eedi-check` for the CLS.EEDI and OpenADR integration tests.
