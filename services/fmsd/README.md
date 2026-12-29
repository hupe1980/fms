# fmsd

The FMS edge service hosts the operator desk and its read API. It imports and commissions feeder models, observes IEC 104 telemetry in shadow mode and replays evidence.

```sh
fmsd serve --demo feeder-trends --port 0
```

Open the printed URL to inspect signed meter readings and gaps. From a source checkout, prefix the service arguments with `cargo run --locked --release -p fmsd --`.

| Task | Entry point |
|---|---|
| Import a radial feeder | `fmsd import-cim --help` |
| Validate equipment and assignments | `fmsd commission --help` |
| Observe a station | `fmsd monitor --recording DIR`, which goes on after a restart ([guide](https://hupe1980.github.io/fms/docs/telemetry/#recording)) |
| Survive the loss of a machine | `--cluster FILE` on `monitor`, three nodes ([guide](https://hupe1980.github.io/fms/docs/failover/)) |
| Reproduce decisions | `fmsd replay-input FILE`, or a recording from a date on: `DIR --since INSTANT` |
| Inspect a private model or log | Set `FMS_REVIEW_TOKEN`, then use `fmsd serve --bundle FILE` or `--log FILE`. |
| Name the person behind the proxy | `--identity-header X-Forwarded-User` on `serve` ([guide](https://hupe1980.github.io/fms/docs/operator/#name-the-operator)) |
| Take the aggregators' offers and serve `flex-register@1` | `fmsd market --help` ([guide](https://hupe1980.github.io/fms/docs/flexibility-market/#run-the-market-service)) |
| Ask the flexibility market | `fmsd flex request|order|settle --actor ID` ([guide](https://hupe1980.github.io/fms/docs/flexibility-market/)) |
| Answer an `erasure@1` | `fmsd erasure EVENT --export FILE --evidence FILE` ([guide](https://hupe1980.github.io/fms/docs/operator/#answer-an-erasure)) |
| Probe and scrape it | `--ops-listen 0.0.0.0:9464` on `serve`, `monitor` or `market` ([guide](https://hupe1980.github.io/fms/docs/operator/#probes-and-metrics)) |
| Run from the image | `docker run --rm -v "$PWD:/work" ghcr.io/hupe1980/fmsd:<version> --help` ([guide](https://hupe1980.github.io/fms/docs/operator/#run-fmsd-from-the-image)) |

The replay service exposes its REST contract at `/openapi.json` and its read-only MCP tools at `/mcp`. [Operator guide](https://hupe1980.github.io/fms/docs/operator/) · [Telemetry](https://hupe1980.github.io/fms/docs/telemetry/) · [Signed webhooks](https://hupe1980.github.io/fms/docs/operator/#try-the-signed-handoff)
