# Changelog

## [Unreleased]

### Removed

- Dependabot.

## [0.8.0] — 2026-12-04

### Added

- `fmsd market`: one TLS 1.3 listener for market partners. It serves `flex-register@1` to pinned client certificates and takes `flex-offer@1` and `flex-prognosis@1` at `POST /api/v1/events`, signed with Standard Webhooks, into an fsynced, deduplicated JSON Lines inbox (`--inbox`). Errors are RFC 9457 problem documents; metrics carry no party.
- `fmsd flex order|settle --inbox` read offers and prognoses from that inbox.
- `--identity-header NAME` on `serve` and `monitor` names the operator behind an authenticating proxy: "Signed in as …" in the desk, `GET /api/v1/session`, one access line per API request.
- `fmsd import-cim --locations GL.xml` reads CGMES 3.0 GeographicalLocation-EU; the desk draws the feeder as a map beside the schematic. No tiles, no outside request, no premises placed.
- The desk's IEC 62351-3 status names the key exchange, e.g. `X25519MLKEM768`.
- Guide screenshots open full size.
- CI: actions pinned to SHAs, Dependabot, a weekly advisory run, an OpenAPI breaking-change check and image provenance.

### Changed

- **Breaking:** `fmsd serve-register` is `fmsd market`; `--parties FILE` replaces `--clients`. An unpinned client gets 401 or 403 instead of a failed handshake.
- **Breaking:** `fmsd flex request|order|settle` and `fmsd erasure` require `--actor` (or `FMS_ACTOR`), recorded as the events' `authtype`/`authid`.
- **Breaking:** documents from others (`flex-*@1`, `erasure@1`, `flex-register@1`) ignore unknown fields instead of refusing them.
- **Breaking:** `PointMap.time_zone` is iec60870's `TimeZone` (`utc`, `cet-cest` or `±HH:MM`); `StationClock` is gone. `fms-lab iec104-station --tz ZONE` replaces `--cet-cest`.
- **Breaking:** OpenADR 3 1.1.0 (openadr 0.13, flexibility 0.5). A VTN on 3.1.0 no longer interoperates.
- **Breaking:** `fms-adapters` with `iec104` links no TLS provider; the application installs one, as fmsd does.
- TLS runs on aws-lc-rs only and prefers X25519MLKEM768 everywhere, IEC 62351-3 included. ring is gone from the build.
- The IEC 104 monitor holds no session handle that could send (iec60870 `listen`).
- Europe/Berlin is compiled in and never falls back to UTC.
- Dependencies: iec60870 0.5, openadr 0.13, flexibility 0.5.

## [0.7.0] — 2026-12-01

### Added

- The IEC 104 point map takes `"time_zone": "cet-cest"` for a station that stamps CP56Time2a in CET, or CEST with the SU flag; a flag that disagrees with the calendar is refused. `utc` stays the default. `fms-lab iec104-station --cet-cest` rehearses it.

### Changed

- **Breaking:** `PointMap` has a `time_zone` field. The diagnostic `invalid-utc-time` is now `invalid-time`.
- After a station outage the monitor reconnects after 1 s, doubling to 60 s (`iec60870::Session`); it retried every second.
- Dependencies: flexibility 0.4, iec60870 0.3, energy-api 0.49, cls-eedi 0.3 (lab).

## [0.6.0] — 2026-11-30

### Added

- `fmsd flex settle --prognosis EVENT` settles against received `flex-prognosis@1` events: the one `baseline.d_prognosis` names, else the highest `revision` received before the order.
- `erasure@1#Confirmation` `outcome: pending` with `expected_by`; `device` references.

### Changed

- **Breaking:** while a premises is still in an export, `fmsd erasure` prints a `pending` confirmation (id `<erasure>/<consumer>/pending`) and exits 3; the actions move to stderr.
- Dependencies: sha2 0.11.3 (0.11.2 was yanked).

## [0.5.0] — 2026-11-30

### Changed

- **Breaking:** the incident event schemas move to `…/schemas/events/v1/` (CE-3); `dataschema` names the new URI. The unversioned paths stay served until 2027-12-01 (CE-11).

## [0.4.0] — 2026-11-30

### Added

- `--ops-listen ADDR` on `fmsd serve`, `monitor` and `serve-register` serves `/livez`, `/readyz` and OpenMetrics `/metrics` on a listener of their own. The metrics cover requests per route template, the webhook backlog, the telemetry link, point freshness, ticks, proposals and register connections; no label carries a premises or a reading.
- SIGTERM stops `serve` and `serve-register` after open requests finish, and `monitor` after a final tick, as Ctrl-C does.

### Changed

- Dependencies: base64 0.23, rmcp 3.12, axum-server 0.9 (lab).

### Fixed

- A `requested` ISP in `flex-request@1` asks for its need in one direction, as UFTP 3.1 § 3.8.2 requires: `[−rating, need]` for less consumption, `[need, rating]` for more. It sent the full `±rating` band, which names no direction. ISPs merge only when their need is equal.

## [0.3.3] — 2026-11-29

The first release of these changes: `v0.3.0` to `v0.3.2` were tagged but never published.

### Added

- The `fmsd` edge service includes an operator desk, read-only REST and MCP interfaces, signed webhooks and offline feeder replay. Incident links identify the feeder, input and evidence record.
- Commissioning supports separate direct and EMS targets, CGMES 3.0 radial feeder imports and topology-only review. Operators can search stations, equipment, premises and control assignments.
- Receive-only IEC 104 telemetry produces replayable shadow proposals. The desk displays signed measurements, data gaps, decision thresholds and source readings.
- Plant reviews support synthetic controllability checks, work-order search, dated retests and evidence handoff.
- The development lab exercises Control Measures v1 over mutual TLS, per-target receipts, ingress reconciliation, CLS.EEDI and OpenADR 3.1 site caps. The household simulator exercises EEBUS LPC.
- `fmsd flex request|order|settle` asks the local flexibility market before § 14a control acts. `fms::congestion::assess` gives each ISP's forecast flow through one asset with its P95 band; offers are ordered cheapest per watt-ISP first with the smallest sufficient activation factor, the shortfall is reported, and D-Prognosis orders are settled per UFTP § 2.6. The same files give the same documents.
- The `flex` adapter maps UFTP to `flex-request@1`, `flex-order@1` (unscaled, as on the wire), `flex-settlement@1` and `flex-offer@1`; it returns documents, and reproduces UFTP § 2.6's settlement byte for byte.
- `fmsd serve-register` serves `flex-register@1` over TLS 1.3 mutual TLS; each client certificate is pinned to the operator or one provider, who sees only its own units.
- `fmsd monitor --tls-dir` reads a station over IEC 62351-3 mutual TLS; plain IEC 104 stays loopback-only. The desk shows the TLS session or the refused handshake.
- `fmsd erasure` answers an `erasure@1` event with `none-held`, `anonymised` or `retained` (BK6-22-300 Anlage 1 Ziffer 7.3), or exits 3 while an export still holds the premises. Inputs are never changed.
- Every event names its closed schema or profile URN and its classification, set in one table that builds every envelope; an inbound event with an unknown classification is refused. Every MCP tool declares its autonomy level (`x-mcp`, all `read`).
- `fms-adapters` is published beside `fms`, free of the stack's contracts; the profile mappings live in fmsd.
- W3C trace context: the flex request, its orders and their settlement share one trace (`traceparent`), an erasure confirmation continues its event's trace, and REST answers a traced request with `traceresponse`.
- The estimator is checked against LF Energy's Power Grid Model beside pandapower.
- An `fmsd` image for linux/amd64 and linux/arm64 (distroless, non-root) with an SBOM and provenance at `ghcr.io/hupe1980/fmsd`. Each release attaches `openapi.json`. `platform.toml` declares fms to the Open Utility Stack.
- `AGENTS.md` lists the build commands, the rules an agent works under and what it must never touch.
- Reference-day runs export telemetry for Chronix. Paired feeder replay identifies the first changed decision or observation.

### Changed

- The OpenADR site cap is written by `flexibility::openadr::event` in exact kW from whole watts. The lab's OpenADR and CLS.EEDI peers decode with `flexibility`.
- Dependencies: jiff 1, openadr 0.11.1, flexibility 0.2, energy-api 0.48, cls-eedi 0.2, cim-kit 0.6, reqwest 0.13 and sha2 0.11, as caret requirements.
- `reconcile-ingress` compares the controller's and the receiver's clocks with a stated tolerance (`--clock-tolerance-ms`, default 1000) instead of none, so ordinary skew between hosts is not reported as `clock-reversed`.
- Webhooks are signed with `standardwebhooks`. `FMS_WEBHOOK_SECRET` takes up to four space-separated secrets for rotation, each 24 to 64 bytes.
- The operator desk uses Tailwind CSS for navigation, forms and feeder summaries. Each view shows its operating mode when available.
- Rust 1.96 is the minimum supported toolchain.
- Feeder export v2 requires explicit device participation and target membership. Commissioned commands record their target floor and expire before a participation change. Fractional-watt floors round upwards.
- Command evidence includes the original decision time and typed measurement references. Commissioned releases retain the original assignment. Regenerate incompatible development logs from their inputs.
- The Control Measures adapter withholds future, expired or over-five-minute first submissions and rejects a changed resource or control mode.
- Monthly reporting uses `fms publish review` and `fms publish export`. A field export requires a reconciled month and independent approval tied to the reviewed inputs.

### Fixed

- CIM feeder import refusals name the line and column. A cut-off file is `truncated`, a second description of one object `duplicate-mrid`, and an unbound namespace prefix is refused.
- Voltage decisions identify the affected node, including on feeders with an asset named `voltage`. Voltage shortfalls report the remaining deficit in per unit.
- Fractional evidence values replay correctly when another dependency enables arbitrary-precision JSON.
- Exact premises lookup and feeder checks prevent a register from a different feeder appearing alongside incident evidence. Returning to a replay restores the selected trend row or incident search.

## [0.2.0] — 2026-11-22

- Introduced the radial grid model, estimator, § 14a floor calculation, dispatch state machine and SHA-256 evidence chain.
- Added the closed-loop simulator, seven reference days, evidence and reporting CLI, and native packaging workflows.
- Version 0.1.0 reserved the crate name.
