# fms-adapters

Protocol adapters between the FMS decision engine and external systems. The default build includes feeder export types and Control Measures v1 order mapping and receipt processing.

| Optional feature | Boundary |
|---|---|
| `cim` | Import a CGMES 3.0 radial equipment extract using the operator’s LV root and approved kW ratings. [Feeder import](https://hupe1980.github.io/fms/docs/feeder-import/) |
| `control-measures` | Send Control Measures v1 orders to a commissioned MSB: HTTPS with mutual TLS, a TR-03116-3 content signature, `initialTransactionId` on a retry and no order past its five minutes; accept only signed callbacks behind client certificates. Built on energy-api's client and verified router. [Send to an MSB](https://hupe1980.github.io/fms/docs/telemetry/#send-limits-to-a-commissioned-msb) |
| `iec104` | Receive IEC 60870-5-104 measurements through a commissioned point map, in plain text on loopback or over IEC 62351-3 mutual TLS on the TLS provider the application installs. Receive only. [Live telemetry](https://hupe1980.github.io/fms/docs/telemetry/) |
| `openadr` | Publish a targeted OpenADR 3 (1.1.0) site import cap for a commissioned, dedicated flexible-load site. [Site-cap rehearsal](https://hupe1980.github.io/fms/docs/protocol-lab/#review-an-openadr-site-cap) |

Run `cargo test --locked -p fms-adapters --all-features` from the workspace root.
