# fms-service

What a daemon beside FMS needs, and what `fmsd` is built on:

| Module | |
|---|---|
| `secret` | `NAME` or `NAME_FILE` (a mounted secret), never both; a `Secret` never prints its value |
| `webhook` | Standard Webhooks: sign with every current `whsec_` secret, verify against several, 300 s |
| `ops` | `/livez`, `/readyz`, `/metrics` (OpenMetrics) on their own listener; requests by route template |
| `inbox` | An append-only JSON Lines file keyed by (sender, `source`, `id`): duplicate, conflict or new, fsynced |
| `access` | A bearer token compared by digest in constant time; the person a proxy names |
| `clock` | The system clock, or a simulated one to set and advance |
| `shutdown`, `problem` | SIGTERM and Ctrl-C; RFC 9457 problem documents |
| `mcp` (feature) | MCP over Streamable HTTP without sessions, its protocol revisions pinned |
| `tls` (feature) | A TLS 1.3 server configuration on aws-lc-rs, X25519MLKEM768 preferred |

```sh
HEARTBEAT_SECRET=whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw HEARTBEAT_URL=http://127.0.0.1:8788/ \
  cargo run -p fms-service --example heartbeat
```

The example is a whole daemon: probes and metrics, a secret, a signed CloudEvent a minute,
a clean stop. [Build a service](https://hupe1980.github.io/fms/docs/build-a-service/)
