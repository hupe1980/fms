+++
title = "Operator workspace"
description = "Use the fmsd operator desk: feeder topology, measurement trends, incidents with their evidence, station directory, webhooks, erasure and probes."
weight = 10

[extra]
seo_title = "Operator desk for low-voltage congestion"
group = "operate"
+++

The operator desk (`fmsd serve`) is a read-only workspace on loopback. It shows a feeder's topology and equipment, its measurements and every incident with the evidence record behind it. Start with a bundled recording or open your own feeder. [Import a feeder](@/docs/feeder-import.md) · [Commission and replay](@/docs/feeder-replay.md) · [Observe a live station](@/docs/telemetry.md) · [Rehearse a protocol exchange](@/docs/protocol-lab.md)

## Find your way

| Key | What it does |
|---|---|
| <kbd>⌘ K</kbd> or <kbd>Ctrl K</kbd> | Search incidents, premises, stations and plants, or jump to any area |
| <kbd>g</kbd>, then a letter | Go to an area; <kbd>?</kbd> lists the letters |
| <kbd>/</kbd> | Search in this view |
| <kbd>?</kbd> | List the keys of this view |
| <kbd>Esc</kbd> | Close, or one step back |

The desk is in German, and in English when the browser asks for it. `?lang=de` or `?lang=en` in the
address decides otherwise. It follows the system’s light, dark and high-contrast settings. What the
service recorded, such as reasons and diagnostics, is shown as it was written.

![The incident of connection H304c in dark mode: its 7.56 kW protected floor and the linked confirmation record.](../../images/operator-desk-dark.png)

## Inspect a measurement trend

```sh
fmsd serve --demo feeder-trends --port 0
```

Open **View measured trend** on the network overview. In **Measurement channel**, choose **H1 · Premises · premises-meter**. The desk shows Berlin time. At 13:06 the meter recorded zero. At 13:14 it exported 11 kW, shown as **−11 kW**. The observation was withdrawn at 13:18 and the next reading from H1 arrived at 13:26. Select **T1 · Grid asset · station-meter** to see what the transformer reported over the same interval.

![Riverside H1 at 13:14. The selected observation is −11 kW. A dashed withdrawal marker and a gap appear before the meter resumes reporting positive power.](../../images/measurement-trend.png)

Select a point on the plot or use the arrow keys on **Inspect event**. **Exact readings** gives the signed kW, event time, admission time and source record. The desk keeps the latest 120 events per channel and shows the retained count. A quality gap has no numeric value. Power limits and acknowledgements appear in the incident evidence.

`fmsd example feeder-trends --out riverside.json` writes the same measurements as a portable input. A log that holds only commands can explain decisions but has no measurements to plot.

## Review a plant’s controllability

Choose **Plant reviews** on a bundled feeder desk, or start directly at the solar test with `fmsd serve --demo plant-response --port 0`. In the plant directory, find Linden solar park by `PV-17` or Hafen battery by `BESS-04`. Each review shows the requested injection, the meter at the plant boundary and the actual-value query. Choose **Missing readings** under **Compare demo cases** to see what can be established from an acknowledgement and a recovery reading alone. [Single-plant walkthrough](@/docs/steuerbarkeitscheck.md)

## Inspect a recorded partial delivery

```sh
fmsd serve --demo partial-delivery --port 0
```

From a checkout without an installed service, run `cargo run --locked --release -p fmsd -- serve --demo partial-delivery --port 0`. Open the printed investigation URL, or choose **Investigate partial delivery** on the network overview. In **Feeder response**, open each target’s original reply. The development MSB answered `unable` to the 7.56 kW limit for **ems-1** and reported success for the 4.2 kW limit for **ems-2**. The next synthetic T1 sample reads 30.2 kW: down from 35 kW, still above the 26 kW rating. The initial HTTP 202 records technical acceptance only; each later callback reports the outcome of one order. [Control Measures v1 wire contract](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml)

![Feeder response in the bundled replay. Record 9 contains the refusal and record 15 contains the successful reply. Record 17 is the next T1 sample.](../../images/partial-delivery.png)

Open the second EMS incident, then choose **Inspect premises H2** under **Command evidence**. The registered connection opens with its EMS assignment and SR-ID **C1137355949**. **Configuration** shows the rule set and simultaneous switching limit of this run. The service verifies the bundled evidence and feeder model before opening the recording. To send fresh protocol messages, run the two-process exercise. [Run the controller and MSB](@/docs/protocol-lab.md#rehearse-partial-delivery-to-two-ems-targets)

## Explore the channel outage

```sh
fmsd serve --demo
```

[Build from source](@/docs/getting-started.md#build-from-source) if `fmsd` is not installed. The workspace opens on **Network overview**. Each outgoing line shows the number of line sections and registered premises along its branch; the small schematic highlights the supply path to the selected node. **Find a line or node** jumps to an ID, **Supply path** moves to any upstream node and **View premises at this node** opens the local register. Line ratings come from the model. The incident chart counts recorded openings across the snapshot.

| View | What you can do |
|---|---|
| **Master data** | Search for a premises, node, device, control target or SR-ID. Expand a premises to see its connection rating, installed equipment and direct or EMS assignments. |
| **Configuration** | See the topology and assignment revisions, rule set, loading trigger and timing settings of this replay. To review a change, edit a copy of the export, run `fmsd commission`, then open the revised bundle. |
| **Incidents** | Trace a recorded condition or power limit to its decision, outcome and evidence. |

The network model comes from the demo or a verified feeder bundle. With an evidence log alone, the desk shows the recorded incidents and explains how to load the model.

For a voltage-limited feeder, open the West example: the recorded decision names the node whose estimated voltage crossed the trigger and the resource whose active power FMS proposed to limit. [Trace the voltage decision](@/docs/telemetry.md#locate-a-voltage-drop)

![Network overview showing the transformer and four outgoing lines. Each line links to its downstream node.](../../images/feeder-overview.png)

Open **Incidents**. The replay stops during a channel outage; its timestamps belong to the replay. Search for **H304c** and select its confirmed power limit. The requested limit and the protected floor are both 7.56 kW. Open evidence record **#80** to see the acknowledgement. **Copy link** gives another authorised reader that record directly. On a narrow screen, **Incident register** returns to your filtered list. Print from the browser for a handover.

![The operator desk showing connection H304c, its 7.56 kW protected floor and the linked confirmation record](../../images/operator-desk.png)

## Choose a station and feeder

A desk started with `--stations FILE` serves a directory at `/stations`. Search by station, feeder name or ID; each result shows the station, feeder ID and destination. Select a feeder to open its network overview. The destination checks the selected ID against its loaded replay before showing evidence. Browser Back restores the search, page and focused row.

![Two stations named North and South each have an Outgoing 1 feeder. Each row shows its distinct feeder ID and destination.](../../images/station-directory.png)

To try two stations, run this from an empty directory. The rehearsal uses a different credential for each desk.

```sh
fmsd example stations --out stations.json
FMS_REVIEW_TOKEN=north-demo fmsd serve --demo --feeder N-01 --stations stations.json --port 8787
```

Start the second desk in another terminal:

```sh
FMS_REVIEW_TOKEN=south-demo fmsd serve --demo --feeder S-01 --port 8788
```

Open `http://127.0.0.1:8787/stations` and sign in as `operator` with password `north-demo`. Both stations have an **Outgoing 1**. Search for **South**, open **S-01** and sign in with `south-demo` at the destination; its heading reads **S-01**. To rehearse a changed assignment, restart the second desk with `--feeder S-02` and reopen **S-01** from the directory.

In a deployment, replace the sample labels, origins and credentials with your own. Give every feeder a directory-wide unique ID that matches the bundle’s `feeder` (or the `--feeder` value for an evidence log). Use `/` for the hosting desk and a separate HTTPS origin for each remote desk; plain HTTP is accepted on numeric loopback only. Restart the host after editing the manifest. Everyone who can read the host’s replay can read the whole directory.

A version 1 manifest holds up to 256 stations and 1,024 feeders within 512 KiB. Search shows 25 feeders per page in manifest order; **Station results page** jumps to a range. The directory says where a feeder is served, not whether it is reachable or what its grid state is. REST clients read `GET /api/v1/stations`, MCP clients call `list_stations` on the same authenticated host.

## Explore a larger topology

The built-in demo has four outgoing branches with 8, 8, 7 and 9 line sections. Search for `B4N09` and press Enter to jump to the end of the longest one. One feeder bundle holds one transformer, up to 256 radial line sections and 128 registered premises. A network with parallel supply paths, switching states or several stations needs a richer electrical model.

From a checkout, generate the SimBench urban LV benchmark for a different shape:

```sh
just venv
just simbench-example urban.json
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run --release -p fmsd -- serve --bundle urban.json
```

The script reads the public `1-LV-urban6--0-no_sw` network locally: 7 outgoing lines and 57 sections, with one illustrative site at each of the 53 occupied load buses. Topology and line parameters come from SimBench; site ratings are examples and there is no telemetry. [SimBench dataset and documentation](https://github.com/e2nIEE/simbench) · [Benchmark methodology](https://doi.org/10.3390/en13123290)

![Urban benchmark showing the supply route to bus 24 across five line sections and the number of premises further downstream.](../../images/simbench-topology.png)

## Read why a limit was set

Open a power-limit incident and expand **Why this limit?** below the command evidence. It reads the incident’s opening evidence record and states, in order:

- the limit, its target, regime, decision time and expiry;
- the trigger: the congested asset’s estimate (± one standard deviation, with its quality) against the decision threshold, and the relief needed;
- how many measurements from how many sources fed the estimate, and when they were taken;
- the protected floor with its calculation and Annex 1 clause (Ziff. 4.5.1 or 4.5.2), when the record carries one;
- the rule set and the evidence sequence number.

Every number is copied from the record; nothing is recomputed. An incident that did not open with a limit says so.

### When a limit is not kept {#limit-not-kept}

**Limit not kept** opens when a premises' own meter still shows more than its limit after five minutes. It names the limit and the reading and stays open until a reading keeps the limit. FMS asks the other households for what is missing. Check in this order: did the MSB confirm the order, does the meter belong to this target, and does the energy manager control the device that is drawing? [How FMS counts relief](@/docs/decision.md#delivered)

REST clients read the same explanation from `GET /api/v1/incidents/{id}/explanation`; MCP clients call `explain_limit` with `{"incident": "<id>"}` (level `read`). The JSON carries the structured fields and the text as German (`de`) and English (`en`) sentences. It sits behind the same access gate as the incident detail; an unknown incident answers 404.

## Integrate a control room or AI client

| Read | REST | MCP |
|---|---|---|
| Topology, revisions and rules | `GET /api/v1/feeder` | `get_feeder` |
| Premises inventory | `GET /api/v1/premises` | `list_premises` |
| Incidents | `GET /api/v1/incidents` | `list_incidents` |
| One incident | `GET /api/v1/incidents/{id}` | `get_incident` |
| Why a limit was set | `GET /api/v1/incidents/{id}/explanation` | `explain_limit` |
| Station directory | `GET /api/v1/stations` | `list_stations` |

Premises take `q` for text search, `node` to filter by network node or `premises` for an exact, case-sensitive ID. Incidents take `q` (such as `q=H304c`) to search connections, conditions and outcomes before pagination. Lists return up to 25 items per page; follow `next_offset` with `?offset=N`. The MCP endpoint is Streamable HTTP at `/mcp` and takes the same arguments; every tool only reads. The contract is at `/openapi.json`.

Authenticate both with `Authorization: Bearer $FMS_REVIEW_TOKEN`. All readers of one instance share one feeder scope. To share links remotely, terminate TLS at your reverse proxy, set `--public-origin https://fms.example.org` and preserve that Host header.

The opening record’s hash identifies an incident across a replay and its extensions. A release, idle transition or replacement command ends a power-limit interval. Channel recovery, restored data and a cleared shortfall close their conditions. A rejected observation or notice is a point in time. A delivery receipt means transport succeeded. A confirmed transition records an acknowledgement; what it proves about execution depends on the agreed MSB profile and independent field evidence.

## Try the signed handoff

From a checkout, run these in one shell. The reference receiver stores accepted event IDs in `leitstelle.sqlite` in its working directory.

```sh
export FMS_WEBHOOK_SECRET="whsec_$(openssl rand -base64 32)"
python3 services/fmsd/examples/leitstelle.py &
fmsd serve --demo --webhook http://127.0.0.1:8788/events --cursor ./review.cursor
```

Open the receiver at `http://127.0.0.1:8788/` and follow an alarm to its evidence. Each incident opening or closure produces a CloudEvent with a stable ID and type `de.fms.incident.opened` or `de.fms.incident.resolved`. Its `dataschema` names the event’s closed JSON Schema ([opened](https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.opened.json), [resolved](https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.resolved.json)). It is classified `internal`: an incident names a feeder, never a person. The receiver verifies the signed body and timestamp, then deduplicates by source and ID.

Signing follows [Standard Webhooks](https://www.standardwebhooks.com/); each key is 24 to 64 bytes. To rotate without downtime, set `FMS_WEBHOOK_SECRET` to the new and the old secret separated by a space: each delivery then carries one signature per secret until you drop the old one. The sender retries in order until it gets a 2xx response. Keep the log and the cursor together to resume after a restart; a fresh cursor replays from the beginning. The API reports delivery progress under `source.webhook`.

## Answer an erasure

When the metering point operator or an aggregator erases a person, it sends an `erasure@1` event naming them by references fms received, such as an EMS target, a market resource or a device operator. Answer it where the exports and the evidence are kept:

```sh
fmsd erasure erasure.json --export feeder.json --evidence evidence.jsonl --actor dpo.weber > confirmation.json
```

fms holds connections, not people. It matches the references by ID against every premises in the exports (its ID, control targets, market resources, devices and device operators) and every record in the verified logs. It reads the event first: an event with another `dataschema` or an unknown classification is refused. Fields the profile does not know are skipped and never kept. It never changes an export or a log. `--actor` (or `FMS_ACTOR`) names you in the confirmation’s `authid`; repeat `--export` and `--evidence` for each file.

| What fms holds | Exit | Answer |
|---|---|---|
| a premises in an export | 3 | `pending`, with the final answer `expected_by` a month later (`--expected-by` to change); stderr names the export and premises to remove |
| a reduction of the connection that ended within the last two years | 0 | `retained` until two years after the last one, under Art. 17(3)(b) GDPR with BK6-22-300 Anlage 1 Ziffer 7.1 b and 7.3 |
| only older records | 0 | `anonymised` |
| nothing | 0 | `none-held` |

The evidence log is a hash chain and stays as it is. Erasure removes the mapping, not the record: once no export ties a connection ID to its premises, area and postcode, the log names a connection fms can no longer link to anyone. Whether that is anonymous in the sense of the GDPR depends on who else holds the mapping; the metering point operator usually does. Your data protection officer decides whether `anonymised` is the word to forward. Forward `confirmation.json`, a CloudEvent `de.fms.erasure.confirmed` classified `confidential` / `GDPR` / `standard`, to the erasure’s `confirm_to`. Forward a `pending` answer at once, remove the premises from the export, then run the command again for the final answer.

## Run fmsd from the image

Each release publishes `ghcr.io/hupe1980/fmsd` for linux/amd64 and linux/arm64 with an SBOM and SLSA provenance, and attaches `openapi.json`. The image runs as a non-root user in `/work`:

```sh
docker run --rm -v "$PWD:/work" -e FMS_ACTOR=dpo.weber ghcr.io/hupe1980/fmsd:<version> erasure erasure.json --export feeder.json --evidence evidence.jsonl
```

`fmsd serve` listens on loopback only, inside the container too (`--bind-all` is for the demo). Run a TLS-terminating reverse proxy in the same network namespace, such as a sidecar in one pod, and pass `--public-origin`. Do not expose the review port directly: `FMS_REVIEW_TOKEN` authenticates people, not other systems. `FMS_REVIEW_TOKEN_FILE` and `FMS_WEBHOOK_SECRET_FILE` read a secret from a mounted file instead.

### Name the operator

Behind an authenticating proxy (oauth2-proxy, Keycloak Gatekeeper or your SSO gateway), the proxy names the person and fms records it. The proxy signs the person in, adds the token and puts their name in a header of its choice:

```sh
fmsd serve --bundle feeder.json --public-origin https://desk.dso.example --identity-header X-Forwarded-User
```

Every request must then carry the header besides the token: without it the answer is 401; a blank value, a control character or more than 128 bytes gives 400. The top bar shows who is signed in, and each API or MCP request writes one access line to stderr:

```text
access operator="Jana Schulz" method=GET route=/api/v1/incidents/{id} status=200
```

The route is the template, so the line says what kind of record was opened, not which. Ship stderr to the log store that keeps your audit trail. The header is trusted because only the proxy reaches the loopback desk and only it holds the token; strip the header from inbound requests at the proxy. `fmsd monitor` takes the same option for its telemetry desk.

### Probes and metrics

`--ops-listen ADDR` on `serve`, `monitor` and `market` opens a second, plain-HTTP listener with three routes and no token: `/livez`, `/readyz` and `/metrics` (OpenMetrics text). It carries counts only, never a premises, reading or certificate subject. A station outage leaves the monitor ready, because the desk is where it shows; a failed recording, or a group without a majority, makes it not ready. `fmsd probe [ADDR]` (default `127.0.0.1:9464`) exits 0 when `/readyz` answers 200, for a healthcheck in an image without a shell.

```yaml
ports: [{name: ops, containerPort: 9464}]
args: [serve, --bundle, feeder.json, --ops-listen, "0.0.0.0:9464"]
livenessProbe: {httpGet: {path: /livez, port: ops}}
readinessProbe: {httpGet: {path: /readyz, port: ops}}
```

| Metric | Service |
|---|---|
| `fms_build_info{version,command}`, `fms_http_requests_total{route,status}`, `fms_http_request_duration_seconds{route}` | all; `route` is the route template |
| `fms_incidents`, `fms_evidence_records`, `fms_webhook_backlog`, `fms_webhook_attempts_total{outcome}` | `serve` |
| `fms_telemetry_link_up`, `fms_telemetry_points{freshness}`, `fms_decision_ticks_total`, `fms_proposals_total`, `fms_open_alarms`, `fms_capture_failed` | `monitor` |
| `fms_dispatch_issue_seconds`, `fms_dispatch_answer_seconds`, `fms_dispatch_unresolved_total`, `fms_dispatch_release_failed_total` | `monitor --msb` |
| `fms_cluster_leading`, `fms_cluster_spare_nodes` | `monitor --cluster` ([Failover](@/docs/failover.md#watch-it)) |
| `fms_market_connections_total{outcome}`, `fms_market_deliveries_total{outcome}`, `fms_market_inbox_events` | `market` |

On SIGTERM, `serve` and `market` stop accepting and finish open requests; `monitor` records what became of its open orders and closes its recording.
