# Changelog

## [0.14.0] — 2026-12-29

> ⚠ **Limits differ from 0.13.** The core counts the relief that arrives, not the one it ordered, and new
> decisions use the rule-set edition `2026-12`. The same measurements can give other limits, orders and
> evidence heads. Recorded logs verify as before.

### Upgrade

- `fmsd monitor --capture FILE` is now `--recording DIR`. A capture recorded by 0.13 still replays.
- Remove `max_attempts` from `msb.json`.
- A group (`--cluster`): stop all nodes, update them together and
  [give the group a new journal](https://hupe1980.github.io/fms/docs/failover/#renew-the-journal).
- `fmsd flex request` asks for relief at the trigger, where § 14a control would act, instead of the
  rating. The report's `rating_kw` is `limit_kw`.
- `fms rotation --format json` lists the moves as `shifts` (`from`, `to`, `chargers`).
- `fms-core`: `EvidenceHead::append` takes the output and returns its `Record`; `Connection::steuve` and
  `Commissioning::resolve` take the rule set's `Grouping`; `state::Inputs` takes `limits`;
  `congestion::assess` takes the trigger.

### Added

- **A recording without an end.** `fmsd monitor --recording DIR` goes on after a restart, an update or a
  power cut, with every limit, open order, budget and the same evidence log. `fms verify`, `checkpoint`
  and `prove` read `evidence.jsonl` while the monitor runs; `replay-input DIR` checks the recording,
  from `--since` if given; `serve --bundle DIR` opens it.
- ⚠ **Rule set `bk6-22-300/netzorientiert/2026-12`** and its präventiv twin. Limits for voltage start from
  the station's busbar when all three phases are measured, and customers answer only for their own
  feeder's drop. Heat pumps and cooling units are summed per operator, as the Bundesnetzagentur reads
  Ziff. 2.4.2: two operators' 8 kW heat pumps keep 7.56 kW under one EMS instead of 6.4 kW. Earlier
  editions are untouched.
- ⚠ **Limit not kept.** When a premises' own meter shows more than its limit after five minutes, the alarm
  `limit-not-kept` names it and the others are asked for what is missing, never below their
  Mindestleistung. `limit-kept` ends it.
- `fms explain` and the documentation of measures say what became of each order: sent, unresolved,
  confirmed or refused.
- The metric `fms_dispatch_release_failed_total` counts releases refused or never confirmed.
- A congestion forecast may name `shared` beside `sigma`: the part that moves every home at once.
- Library: `Engine::state` and `Engine::resume` move a running engine to another process;
  `EvidenceHead::follow` verifies a log record by record.

### Changed

- ⚠ **Orders are repeated for five minutes** after the decision instead of three times. A newer order for
  a target replaces the one being repeated.
- ⚠ **After a refusal** FMS waits five minutes from the refused decision before it asks that target again.
  `communicationFailure` is no refusal: the order stays *unresolved*, and a late answer settles it.
- ⚠ **The asset furthest down the feeder is solved first**, and its relief counts for the assets above it.
- ⚠ An eased limit deepens again only for as much of a change as easing it needed, unless the asset is
  congested. Limits could swing between two values every five minutes.
- A node that lost its journal gets it back from its group at any length.
- `fms sim` runs a day under the rule set in force on it.
- energy-api 0.60, flexibility 0.12, cim-kit 0.7, gridflow 0.22, metering 0.42, factlog 0.9,
  openadr 0.16, probcast 0.12, iec60870 0.7, uftp 0.5.

### Fixed

- ⚠ After a refused order the earlier limit still applies, and FMS counts on it until its end.
- ⚠ Reports count what was instructed: no order withheld before it left, no refused one. A shortfall that
  began before the month counts from the month's first instant.
- ⚠ Right station readings were refused as bad data after FMS's own orders, because the estimate did not
  know its limits. Of two readings that contradict each other, the wrong one could stay; now both go.
- ⚠ A household that ignored its limit could leave the transformer overloaded while others could still
  have been limited, and a small missing amount was not asked for.
- ⚠ A limit could outlast a präventiv budget, its rule set's last day or an operator's order, and an old
  depth came back after a gap in the data.
- A home whose solar power covers part of a device's load is no longer refused as inconsistent.
- `fmsd compare` ignored the curtailment rule of both exports.
- `fmsd example corrected` corrects the controllable share of a reading instead of its total.
- `fms bench feeder` ran without any control on days before 1 March 2025.
- `fmsd monitor` waits out a small correction of its clock instead of ending the session.
- The market inbox takes back an append that failed halfway.

## [0.13.0] — 2026-12-24

> ⚠ **Limits for voltage start later.** New decisions use the rule-set edition of March 2025 and limit
> for voltage below 0.91 p.u. instead of 0.928. Limits for current are unchanged.

### Added

- **Failover.** `fmsd monitor --cluster FILE` shares one journal among three or more nodes over mutual
  TLS. When the leader fails, another node decides again after about five seconds, repeats an open
  order under its first transaction, and derives the same evidence log. A node without a majority
  decides and sends nothing. The desk names the leading node; `fms_cluster_leading` and
  `fms_cluster_spare_nodes` go to Prometheus. `fms-lab cluster-identities` makes three nodes for a
  rehearsal.
- **Rule set `bk6-22-300/netzorientiert/fnn-2025-03`** and its präventiv twin. FNN Hinweis 2c names
  −8 % as the earliest action, 80 % of the 10 % that DIN EN 50160 permits. The first edition took it
  for the whole permitted drop. It stays as published, and its recordings replay as before; a live
  monitor refuses it. `RuleSet::current()` and `RuleSet::named()` choose an edition.
- **Phase rotation, from the count to the check.** With `--chargers`, a register of measured phases,
  `fms rotation` names the chargers to move or the ones to measure first; `--format sheet` prints the
  crew's work sheet (German). `--moved-at` compares the station before and after.
  `fms bench phases` carries the whole plan out on the four-wire truth. Library: `fms_core::rotation`.
- **Operating envelopes.** `fms bench envelope` compares one number per connection (a box) with the
  feeder's limits themselves (a polytope) for an aggregator, checks every point by a four-wire power
  flow, and judges an evening by delivery and rebound. `--export` writes the envelope as JSON.
  Library: `fms_core::delivery`, `sim::envelope`. `fmsd` does not send envelopes.
- **Measured households.** `fms bench households` estimates 33 WPuQ houses no profile has seen:
  0.29 V RMS against the mean phase, 0.48 V against each phase, and at the customer's meter 0.82 V
  with the busbar voltage read, 2.12 V without.
- **Busbar voltage.** `Reading::Busbar` and an IEC 104 point (`{"busbar": "L1"}`, unit `V`) tell FMS
  what the medium-voltage grid does. A node outside 230 V ± 10 % raises `voltage-band`. The reading
  is for the operator: no limit rests on it.
- **Shared forecast error.** `Profile::shared` names what every household's forecast may miss at
  once. FMS then follows a true station reading that contradicts all profiles instead of refusing it.
- **Open alarms in the live view** of `fmsd monitor`, with `fms_open_alarms` for Prometheus. Before,
  the live desk showed no alarm of the decision core.
- **Faults and a voltage dip.** `fms bench faults` shows which weak faults leave the fuse whole and
  that FMS does not take them for load. On the new reference day `voltage-dip` every inverter trips at
  noon; FMS follows the station and limits nobody.
- **Forecast against Chronos-3**, with weather as it was forecast the day before
  (`scripts/day-ahead-weather.py`) and a window after the model's training data. On 37 held-out
  feeders fms's 80 % interval covers 80.0 %; Chronos-3 wins on WIS (1.129, 95 % interval
  1.101–1.155) and is level at the daily peak (1.008). fms's correction now also reads how the last
  day and the last week went.
- **The desk in German and English**, light, dark and high contrast, with a command palette
  (<kbd>⌘ K</kbd>) and keyboard shortcuts (<kbd>?</kbd>), on the stack's design.
- A contributor licence agreement (`CLA.md`), named in the pull request template.

### Changed

- **Breaking:** checkpoints are signed with ML-DSA-44 and Ed25519 (factlog 0.8), and keys are C2SP
  verifier keys. `fms keygen` needs `--origin` and writes `KEY.vkey`; `fms prove` and
  `fms check-proof` take `--log-key FILE` and `--witnesses FILE`. `--public-key` and
  `--witness NAME=KEY` are gone. Checkpoints and signed proofs of 0.12 must be issued again. The
  evidence log and its records are unchanged.
- **Breaking:** `fms bench forecast --weather` takes one file for all loads with the columns
  `timestamp_utc,available_at,temperature_c,radiation_w_m2`.
- **Breaking:** `sim::PhaseFlows` gains `phase_voltage`, `sim::Day` gains `dip`, `sim::PhaseError`
  gains `Input`.
- **Breaking:** in the desk's API, telemetry points, proposal inputs and trend samples carry `value`
  and a `unit` (`kW` or `V`) instead of `kw`. `kind` gains `busbar`, `connection` gains
  `standby`, and an incident's source reading may be a busbar voltage.
- **Breaking:** a point map's `direction` is required for a power and refused for a voltage.
- **Breaking:** `sim::PhaseReport` holds the assessments in `station` and the plan with its check in
  `rotation`; `sim::StationProposal` is gone. `Phase::slot` replaces `of_mut`; `Alarm` gains `VoltageBand`, `FeedInCleared` and
  `InconsistentCleared` with their counterparts; `Profile`, `Inputs` and `Snapshot` gain fields.
- **Breaking:** `msb::client::Sender::send` takes whether it is the first attempt and leaves recording
  the submission to the caller, before it sends. `Callbacks` hands over `Received`, and the MSB gets
  its 202 only once the caller has kept the answer. `RuleSet::validate` refuses a voltage limit
  below 0.90 p.u. and an action before 0.92.
- `fmsd monitor` stops at the start when the MSB's callback address is taken.
- `fms checkpoint` refuses an empty state directory by name: signing on would hide a rollback.
- flexibility 0.9, rubo4e 0.16, energy-api 0.58, gridflow 0.20, metering 0.39, probcast 0.11,
  cloudevents-kit 0.3.

### Fixed

- `fms rotation` counted a gap in the station's data as overload when it followed an overloaded
  reading.
- **`fmsd monitor --msb` never sent an order.** It refused its own clock, which is finer than the whole
  seconds of the Control Measures API, and looked for the target among the premises instead of the
  control targets. A test now runs the command against the lab MSB.
- The `inconsistent` alarm never fired when readings came more slowly than the decision ticks. It now
  counts readings, not ticks, and `inconsistent-cleared` ends it.
- `feed-in` was recorded on every tick. It is recorded once, and `feed-in-cleared` ends it.
- The forecast bench compares days by local clock time, so the days around a clock change keep their
  peaks, and knows all public holidays of Baden-Württemberg.
- `fms check-proof` refuses a trust option its kind of proof does not use, instead of ignoring it.
- `fms bench households` reports a step the power flow cannot solve instead of skipping it.
- The desk: the focus stays where it was when a record closes, a search runs or another area loads;
  paused or without a feed, no reading claims to be current; "5 min ago" keeps counting; German
  words find incidents, devices and plants; the focus ring and the feeder drawing reach 3:1.

## [0.12.0] — 2026-12-15

### Added

- **Evidence proofs.** `fms prove` and `fms check-proof` show one record to its customer or the
  regulator without the rest of the log: an RFC 9162 inclusion proof, or a consistency proof that
  the log only grew. `fms keygen` and `fms checkpoint` sign the tree head as a C2SP checkpoint
  (Ed25519, through [factlog](https://crates.io/crates/factlog)); `check-proof` takes
  `--witness NAME=KEY --quorum N`. `fms verify` prints the tree head and takes `--anchor`. The
  records are unchanged. Library: `fms_core::merkle`, `fms_core::transparency`.
- **Phase rotation.** `fms_core::phases` and `fms rotation FILE` assess a station's per-phase
  currents and propose the fewest single-phase chargers to move (Anlage 1 Ziff. 7.1 c).
  `fms bench phases` checks the proposal on the four-wire truth.
- **Feeder forecast.** `fms bench forecast` ranks fms's day-ahead forecast against Chronos-2 and
  probcast's baselines on FeederBW ([probcast](https://crates.io/crates/probcast) 0.10): WIS,
  daily-peak error, peak-alarm F1, coverage, each with a paired 95 % interval. With the same
  weather, on ten held-out feeders, fms ties Chronos-2 on WIS (1.010) and beats it at the peak
  (0.846).
- `fms bench accuracy` reports voltage error in volts beside a published field result.
- `fms timing --page --measured-at NAME` writes the timing page from a commissioned run.

### Changed

- **Breaking:** gridflow 0.18. `Topology` is per unit on the transformer's base (`s_base`,
  `z_pu`); the same rule set decides at 0.4, 0.69 and 20 kV.
- **Breaking:** `Phase` moved to `fms_core::phases`. `sim::PhaseFlows` and `sim::PhaseReport`
  gain `station`; `sim::Accuracy` gains `voltage_mae_v`, `voltage_rmse_v`, `voltage_max_v`;
  `fms bench accuracy --json` is `{"rows", "field"}`.
- **Breaking:** `fms bench phases` exits 1 when a proposed rotation does not clear the overload.

## [0.11.1] — 2026-12-14

### Changed

- energy-api 0.56. A failed Control Measures delivery records its cause in the evidence log: `transport: request timed out`, `connection refused` or `TLS certificate verification failed`.
- A trust file in `msb.json` may hold a whole issuer bundle; a trust or certificate file without a certificate is refused at startup. fms-adapters no longer needs `base64ct`.

## [0.11.0] — 2026-12-14

### Added

- Four-wire truth for unbalanced days (gridflow's `Grid::four_wire`, TN-C-S): `sim::PhaseTruth` judges each conductor, neutral included, and each phase-to-neutral voltage; a load without a phase assignment is refused by name. `Day::phases` (`Unbalance`) wires the households; a single-phase car charges at 3.7 kW.
- Reference day `single-phase-evening`: the estate's cars on one phase, most on L1. Reading balanced instruments, fms leaves the overload alone.
- `fms bench phases`: minutes a conductor or a phase voltage is out of limits while the mean phase is not, the observation that would have seen each (station per-phase current, gateway phase voltage, neither), with fms reading the station's worst phase, and with the phases rotated; `--symmetric` is the negative control; exit 1 when fms leaves a hidden minute.

### Changed

- **Breaking:** energy-api 0.55. Content signatures are ECDSA brainpoolP256r1, as the SM-PKI issues them (TR-03116-3, TR-03109-4); a P-256 signing key is refused at startup. The signing certificate needs key usage digitalSignature and no extended key usage.
- **Breaking:** `msb.json` needs `callback.origin`, the https origin the MSB calls. The callback listener accepts an answer only with a content signature chained to `callback.trust` (401 otherwise) and without a body (413).
- **Breaking:** flexibility 0.8, gridflow 0.16. `sim::Feeder` keeps each line's length (`lengths_m`), `sim::Day` has `phases`, and `sim::Report` carries `phases` on an unbalanced day.
- `fms_adapters::msb::client::Sender` sends through energy-api's `ControlMeasuresClient`; `callback_router` takes the `Callback` configuration and returns a `Result`. `Order::command` gives the typed order.
- `fms-lab msb-identities` issues a brainpool content-signing certificate for both roles; the lab MSB signs its callbacks and answers with the first transaction.
- The site is in English and German, with a landing page, grouped docs, structured data (WebSite, SoftwareApplication, FAQPage, TechArticle) and hreflang alternates.

## [0.10.0] — 2026-12-12

### Added

- `fmsd monitor --msb FILE` sends limits and releases to a commissioned MSB over Control Measures: mutual TLS, a TR-03116-3 content signature, `initialTransactionId` on a retry, no redirect, no proxy. ⚠ What reaches a device: with `--msb` the destination receives real orders; without it nothing is sent. Answers arrive on a callback listener that requires a client certificate. The desk shows each order's receipts and timing; metrics `fms_dispatch_issue_seconds`, `fms_dispatch_answer_seconds`, `fms_dispatch_unresolved_total`.
- `fms_adapters::msb::client` (feature `control-measures`): `MsbConfig`, `Sender` and the callback router.
- ⚠ A limit later than five minutes after its grid result (Anlage 1 Ziff. 4.2) is withheld and recorded, never sent late.
- ⚠ VDE FNN Netzzustandsermittlung, Table 1: below the required meter share (15 %, 30 % or 70 %, by what the station measures) a feeder is not determinable and nobody is limited. The desk shows the share.
- A named curtailment rule (`curtailment` in the bundle): Kalai–Smorodinsky with utopia `installed` (default) or `demand`. Each limit names its rule.
- `fms timing LOG`: grid result to first issue and to answer per limit; exit 1 past five minutes.
- `fms bench baseline`: fms beside a voltage-feedback controller on the reference days; exit 1 when the baseline wins a day.
- `fms publish document`: each measure for Ziff. 7.1 with its retention date (Ziff. 7.3) and the präventiv window per area (Ziff. 10.5); exit 1 with findings.
- Reference day `dark-station`; reference outcomes carry voltage-band shares and curtailed kWh.

### Changed

- **Breaking:** gridflow 0.13, metering 0.36, energy-api 0.54.
- **Breaking:** `Output::Dispatch` and `Event::Dispatch` carry a commissioned receipt; `Reason` gains `curtailment`.
- **Breaking:** no fresh measurement is recorded as `not-determinable` (share 0) instead of `stale-data`, and its end as `determinable` instead of `data-restored`. Older logs still read.
- ⚠ The simulator's gateway share is exact, not a per-connection draw. The demo's confirmed limit is now H304c.

## [0.9.0] — 2026-12-09

### Added

- `SiteCapBinding::lift` ends a published OpenADR cap early by deleting the event (OpenADR 3.1.0 User Guide §7.9). ⚠ What reaches a device: a VEN subscribed to `DELETE` drops the cap at once.
- `fms_core::model::TrId`, beside `SrId`.
- `fms-events`: fms's event types with their `dataschema`, classification and JSON Schema, `no_std` without features; with `envelope`, CloudEvents built and opened on cloudevents-kit 0.2 (a classification below the type's is refused).
- `fms-service`: secrets from `NAME` or `NAME_FILE`, Standard Webhooks keys, probes and OpenMetrics, the append-only inbox, the access gate, a simulated clock, shutdown and RFC 9457 problems; with `mcp`, a stateless MCP endpoint with pinned revisions, with `tls`, a TLS 1.3 server configuration. Its example `heartbeat` is a whole daemon; [Build a service](https://hupe1980.github.io/fms/docs/build-a-service/) walks through it.
- `just demo` (and `deploy/compose.yaml`): the desk on a demo replay in a container at http://127.0.0.1:8787/, healthy once `/readyz` answers. `just demo-down`, `just doctor` and `just dev` beside it.
- `fmsd serve --demo --bind-all` listens on every interface of a container and still answers only to `127.0.0.1:PORT`.
- `fmsd probe [ADDR]`: exit 0 when the ops listener is ready, the healthcheck of an image without a shell.
- Each release attaches attested CycloneDX 1.6 SBOMs of `fms` and `fmsd` (BSI TR-03183-2).
- `FMS_REVIEW_TOKEN_FILE`, `FMS_WEBHOOK_SECRET_FILE` and `<VAR>_FILE` for each market secret read a mounted secret; setting both forms is refused.
- `fms bench accuracy`: the grid-state estimate against an AC power flow, per FNN Hinweis Netzzustandsermittlung §6 (P99 current error ≤ 10 %, voltage ≤ 2 %), for the three metering configurations; exit 1 on a miss.
- `fms bench feeder`: limits on a measured FeederBW feeder-head load (CC BY 4.0) on a synthetic feeder sized from its master data, with and without control; `run.jsonl` and `summary.json`. A one-week excerpt of three feeders and `scripts/feederbw-excerpt.py` come with it.
- Why this limit: the desk's incident panel, `GET /api/v1/incidents/{id}/explanation` and the MCP tool `explain_limit` (`read`) state a limit's trigger, estimate, inputs and floor in German and English, from the evidence record only.
- `Line::x_ohm`: a cable's reactance; the CIM import fills it.

### Changed

- **Breaking:** the decision core is the crate `fms-core` (`use fms_core::…`, no default features, `sim` adds the simulator); `fms` is the command line alone. `cargo install fms` still installs the `fms` binary.
- **Breaking:** fmsd builds every event through `fms-events` and reads every inbound one with cloudevents-kit: an event that breaks a CloudEvents rule (an invalid `time`, a duplicate member, an `id` over 256 bytes) is refused with the rule it breaks.
- The Dockerfile is `deploy/Dockerfile`; the desk's source is `web/desk/`.
- **Breaking:** the unversioned schema copies under `schemas/events/` are gone; `schemas/events/v1/` serves them.
- **Breaking:** energy-api 0.53, iec60870 0.6, flexibility 0.6, openadr 0.14 and uftp 0.4. A programme in OpenADR 3.0 form and a sub-second start are refused.
- **Breaking:** `fms_core::model::SrId` is rubo4e's `SrId`: the same text on the wire, one check-digit rule in the stack. `SrId::check_digit` takes the ten-character base with its `C` and returns a `Result`; `as_str()` is `as_ref()`. The publication checks a Netzbereich ID with rubo4e's `NebeId`.
- **Breaking:** the erasure confirmation's `dataschema` is `urn:open-utility-stack:erasure:1:confirmation` (D-025, no fragment); the market inbox keeps it under that URN.
- ⚠ The OpenADR event name is `fms-<message id>`; it no longer carries the connection ID. A target that is, or contains as a word, a MaLo, Messlokation, SR-ID or TR-ID is refused.
- ⚠ Heat pumps (and cooling units) behind one connection are one SteuVE whoever operates them (Anlage 1 Ziff. 2.4.2); fms grouped them per operator before. A connection with two operators' thermal devices gets one EMS floor instead of two. `Device::operator` stays as the Betreiber in the commissioning evidence.
- Mindestleistung floors are computed by metering's `grid::para14a`, the code the energy managers enforce. An edition with a minimum other than 4.2 kW, a thermal threshold other than 11 kW or a GZF table metering cannot take is refused when loaded.
- The simulator's truth is an AC power flow ([gridflow](https://crates.io/crates/gridflow) 0.2) of the feeder, independent of the estimator's LinDistFlow. The reference days' figures hold; their evidence changed.
- fmsd's MCP endpoint keeps no session and speaks the revisions 2026-07-28 and 2025-11-25 only.
- IEC 104 reconnects wait 1 s doubling to 60 s with half of each wait random (`fms_adapters::iec104::RECONNECT`), so a station area does not reconnect in step.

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
