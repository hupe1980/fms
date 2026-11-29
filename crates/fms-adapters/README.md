# fms-adapters

Rust adapters between the FMS decision engine and external systems. The default build includes feeder export types, Control Measures v1 order mapping and receipt processing, the `register` module (read and check a `flex-register@1` and build each provider's view), and the `erasure` module: read an `erasure@1` document and decide, from what FMS holds, whether to confirm it `none-held`, `anonymised` or `retained` (BK6-22-300 Anlage 1 Ziffer 7.3), or what must happen first. [Answer an erasure](https://hupe1980.github.io/fms/docs/operator/#answer-an-erasure)

| Optional feature | Boundary |
|---|---|
| `cim` | Import a CGMES 3.0 radial equipment extract using the operator’s LV root and approved kW ratings. [Feeder import](https://hupe1980.github.io/fms/docs/feeder-import/) |
| `iec104` | Receive IEC 60870-5-104 measurements through a commissioned point map, in plain text on loopback or over IEC 62351-3 mutual TLS. Receive only. [Live telemetry](https://hupe1980.github.io/fms/docs/telemetry/) |
| `flex` | Map UFTP 3.1 FlexRequest, FlexOrder and FlexOrderSettlement (or a `flexibility` settlement) to the Open Utility Stack's `flex-request@1`, `flex-order@1` and `flex-settlement@1`, and read `flex-offer@1` back into a UFTP FlexOffer. `flex::market` is the grid operator's loop: a FlexRequest from forecast congestion, then FlexOrders from the offers in merit order with the shortfall. The documents only: fmsd's event catalogue builds the CloudEvents. [Flexibility market](https://hupe1980.github.io/fms/docs/library/#flexibility-market-documents) |
| `openadr` | Publish a targeted OpenADR 3.1 site import cap for a commissioned, dedicated flexible-load site. [Site-cap rehearsal](https://hupe1980.github.io/fms/docs/protocol-lab/#review-an-openadr-site-cap) |

Run `cargo test --locked -p fms-adapters --all-features` from the workspace root. With the umbrella checked out next to FMS (or `FMS_UMBRELLA` set) and `uv` installed, the `flex` and `erasure` tests also run `contracts/check.py` on every emitted document.
