+++
title = "Build a service"
description = "Build your own daemon beside fms on its published Rust crates: typed CloudEvents, signed webhooks, probes and metrics, secrets and a clean stop."
weight = 42

[extra]
seo_title = "Build an energy service in Rust with CloudEvents and webhooks"
group = "reference"
+++

`fmsd` is one way to run fms. A station-side daemon, a gateway to another control system or a consumer of fms's incidents can be built from the same published crates:

| Crate | What it gives you |
|---|---|
| `fms-core` | The decision engine: `Engine::step(input, now)`, floors, limits, the evidence log. [Library](@/docs/library.md) |
| `fms-adapters` | CGMES import, IEC 104 telemetry over IEC 62351-3, Control Measures, OpenADR |
| `fms-events` | fms's event types with their `dataschema`, classification and JSON Schema; CloudEvents envelopes |
| `fms-service` | Secrets, Standard Webhooks, probes and OpenMetrics, an inbox, an access gate, a clock, RFC 9457 problem documents |

## Run the heartbeat

The example `heartbeat` is a complete daemon in one file: once a minute it sends a signed CloudEvent to a receiver. Start a receiver, then the daemon:

```sh
python3 -m http.server 8788 &   # any HTTP receiver; this one answers 501 to POST, which the daemon logs
HEARTBEAT_SECRET=whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw \
HEARTBEAT_URL=http://127.0.0.1:8788/ \
cargo run -p fms-service --example heartbeat
curl -s http://127.0.0.1:9464/readyz       # ready
curl -s http://127.0.0.1:9464/metrics      # heartbeat_build_info, heartbeat_deliveries_total
```

`heartbeat_deliveries_total` counts deliveries the receiver accepted with a 2xx. `HEARTBEAT_OPS` moves the probe listener off `127.0.0.1:9464`. The daemon stops cleanly on Ctrl-C or SIGTERM, and `/readyz` answers 503 before it exits.

## What each part does

**Declare your events.** An event type is a constant: its name, the URI of its schema (absolute, no fragment), the lowest classification it may carry and whether it concerns a person. `Envelope::new(&TYPE, id, source, subject, time, data, actor).build()` builds the event; the subject is also the partition key, a classification below the type's is refused, and a person who caused the event is named in `authid`.

```rust,ignore
const HEARTBEAT: EventType = EventType {
    name: "com.example.station.heartbeat",
    dataschema: "https://example.com/schemas/events/v1/com.example.station.heartbeat.json",
    classification: Classification::Internal,
    personal: None,
};
```

**Read fms's events.** `fms_events::envelope::open_as(&fms_events::INCIDENT_OPENED, body)` reads one structured CloudEvent within cloudevents-kit's limits and refuses another type, a missing time, subject or partition key, and a classification that is unknown or below the type's. `fms_events::schema(&t)` returns the JSON Schema to validate the data against.

**Keep secrets out of logs.** `fms_service::secret("NAME")` reads `NAME`, or the file that `NAME_FILE` points to (a mounted secret), and refuses if both are set. A `Secret` prints as `***`.

**Sign and verify.** `webhook::Keys::parse(var, value)` takes one to four `whsec_` secrets separated by spaces. `sign` puts one signature per secret in the header, so a receiver keeps working through a rotation; `webhook::check` and `Keys::verify` refuse a delivery more than 300 s off or signed with none of them, before you parse its body.

**Probes and metrics.** `Ops::new(Build { prefix, version, command }, register)` and `ops::listen(addr, &ops)` serve `/livez`, `/readyz` and `/metrics` on their own listener. Add the `ops::track` middleware to your router to count requests by route template, never by path.

**An inbox.** `inbox::Inbox::open(path)` holds an append-only JSON Lines file for one process. `offer(sender, event, received)` answers `Accepted`, `Duplicate` or `Conflict`, keyed by sender, `source` and `id`, and is on disk before it answers.

**A clock you can move.** Ask `Clock` for the time once per step and pass it to the engine. `Clock::simulated(at)` stands still until you `set` or `advance` it, so an evening peak can be rehearsed at noon.

**MCP and TLS** (features `mcp` and `tls`). `mcp::service(factory)` serves an rmcp handler over Streamable HTTP without sessions. Return `mcp::supported_revisions()` from the handler's `supported_protocol_versions`, so the protocol revisions spoken are ones you chose, not whatever a newer rmcp knows. Mount it behind the access gate. `tls::server(dir)` reads `cert.pem`, `key.pem` and `ca.pem` into a TLS 1.3 configuration on aws-lc-rs that prefers the post-quantum X25519MLKEM768 key exchange.
