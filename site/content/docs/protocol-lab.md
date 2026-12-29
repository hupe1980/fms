+++
title = "Rehearse a protocol exchange"
description = "Rehearse Control Measures limits and releases against a local MSB peer, reconcile them with the receiver's capture, and review an OpenADR site cap."
weight = 22

[extra]
seo_title = "Test Control Measures and OpenADR against a local MSB"
group = "rehearse"
+++

`fms-lab` runs synthetic peers on loopback so you can rehearse a protocol exchange end to end, then review its evidence in `fmsd`. The bundled recorded investigation (`fmsd serve --demo partial-delivery`) needs only `fmsd`.

## Run a controller and a development MSB

Install the lab from the repository root.

```sh
cargo install --locked --path tools/fms-lab
```

In a directory where you can write new files, create a 24-hour TLS identity for each role and start the synthetic metering point operator.

```sh
fms-lab msb-identities --out .fms-msb-lab
fms-lab msb-peer --tls-dir .fms-msb-lab/msb &
peer=$!
```

Once the peer prints its listening address, run the controller in the same shell.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --evidence exchange.jsonl
kill "$peer"
```

The example asks for 5 kW at `ems-1`. Its two wallboxes have a combined protected floor of 7.56 kW, so the controller sends 7.56 kW to resource `C1137355923`. After a successful final response it sends a separate release. The command and callback listeners default to `127.0.0.1:8791` and `127.0.0.1:8792`; to change them, pass the same `--msb-port` and `--callback-port` to both commands.

Each role directory holds a private key, a certificate, the development CA and the other role's certificate. Keep the parent directory private to your account. `msb-identities` requires a new directory and discards the CA signing key, so after an interruption or to rotate, generate a fresh pair in a new directory and restart both processes with it. All listeners stay on IPv4 loopback.

Without `--tls-dir` on both sides, the exchange runs over plain HTTP with the same `FMS_MSB_DEMO_TOKEN` set in both environments.

| Peer option | Expected evidence | Controller exit |
|---|---|---|
| `--outcome success` (default) | Final success for the limit and a separate final success for the release | 0 |
| `--outcome refuse` | Final refusal for the limit, with its reason code | 1 |
| `--outcome refuse-release` | Limit succeeded, release refused | 1 |
| `--outcome preliminary-only` | HTTP 202 and preliminary acceptance, then unresolved at the deadline | 1 |
| `--outcome refuse-first-target` | Limits for `ems-1` refused, orders for `ems-2` accepted ([two targets](#rehearse-partial-delivery-to-two-ems-targets)) | 1 |

Restart the peer with the chosen option and use a new evidence file for each run. Pass `--timeout-seconds 3` (default 10) to the controller for a short timeout. The controller saves each observation as it happens and prints the final evidence head on every run.

```sh
printf 'Evidence SHA-256: '
read -r HEAD_FROM_CONTROLLER
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
fmsd serve --log exchange.jsonl --expect-head "$HEAD_FROM_CONTROLLER"
```

Paste the controller's SHA-256 at the prompt. Open the printed desk address, choose **Power limit** for **ems-1**, and follow the **Limit** and **Release** links to their original receipts. HTTP 202 means the receiver accepted the request; the final callback carries the peer's business outcome. Equipment power needs its own measurement. A log with development receipts cannot be used for field reporting.

In a TLS investigation, **Mutual TLS · configured MSB certificate** compares the expected SHA-256 with the MSB's leaf certificate, also on a withheld limit or a failed connection. On an unresolved limit or release, the desk shows whether the receiver returned HTTP 202. Without acceptance, check the listener, role certificates, pins and expiry; after acceptance, check the callback path and the order reference.

### Rehearse a delayed grid result

With the development MSB listening, run both cases from the same shell. The controller replays two mixed-feeder measurements and decision ticks on a shifted clock; both measurements are three seconds old when the EMS decision is available.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --grid-result-age 30 --evidence fresh.jsonl
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --grid-result-age 301 --evidence withheld.jsonl
```

The first run issues the grid-derived limit and release. The second exits 1, records **Limit withheld** and sends no order. Open its log in the desk with the printed head: **Grid result available**, **First-issue check** and **Decision age at check** explain the outcome, and the original receipt holds the exact check time. A further reduction needs a new grid determination.

The five minutes run from the grid result until the grid operator issues the reduction to the MSB. The controller checks the unrounded clock immediately before sending, including the time spent writing evidence; exactly 300 seconds is still eligible. Measurement freshness, command expiry and the asynchronous peer response run on separate clocks. Operator limits get the same age bound. A release can always restore normal operation. [VDE FNN recommendation 2g](https://www.vde.com/resource/blob/2384604/7bdc1bf1263e07c040d53aa0d01381b4/vde-fnn-hinweis-gueltigkeitsdauer-netzzustandsermittlung-data.pdf)

### Follow an automatic limit through recovery

With the development MSB running in another terminal, run one of these scenarios. Each writes a new evidence file and prints its head.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --closed-loop restored --evidence restored.jsonl
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --closed-loop missing --evidence missing.jsonl
```

Set a private `FMS_REVIEW_TOKEN` and open the file with `fmsd serve --log restored.jsonl --expect-head HASH`, using that run's head. Search **Incidents** for **ems-1**, open a power limit and read **Feeder response**. Select a timestamp to inspect the meter tick, or a peer outcome to open its wire receipt. REST `GET /api/v1/incidents/{id}` and MCP `get_incident` return the same sequence in `feeder_response`.

| What the operator sees | What happened |
|---|---|
| **25 kW**, **Above rating** | Transformer T1 is rated at 18 kW. The engine sends a 7.56 kW ceiling to the commissioned EMS and the peer confirms it, yet the next transformer sample still reads 25 kW. |
| **4 kW**, **Within rating** | Fresh readings leave room to restore. The engine raises the ceiling to 10.78, 12.39 and 13.195 kW, then issues a separate release. Every order has its own transaction and peer outcome. |
| **Effect unknown** in the missing scenario | The follow-up sample is absent. The engine records stale data, keeps the existing limit within its original validity and sends no release. |

![Feeder response showing a persistent 25 kW transformer overload, followed by 4 kW readings, progressively higher EMS ceilings and an automatic release.](../../images/feeder-response.png)

Premises and transformer meters are synthetic. Restoration interval and meter freshness are both one second, so the exercise finishes in seconds on the real wire clock. Transformer demand includes other loads; one appliance's contribution needs a measurement at that appliance. [Control Measures wire contract](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml)

## Match orders at the receiving MSB

Start with the [development lab setup](#run-a-controller-and-a-development-msb).

An integration reviewer can check which limits and releases reached the receiver. Capture **one** controller run in a new directory private to the receiver's owner. In the peer terminal:

```sh
fms-lab msb-identities --out roles
fms-lab msb-peer --tls-dir roles/msb --transcript ingress.jsonl
```

Once the peer listens, run the controller from another terminal in the same directory.

```sh
fms-lab dispatch-demo --closed-loop restored --tls-dir roles/controller --evidence controller.jsonl
```

Keep the controller's printed chain head. Stop the peer; its owner keeps the SHA-256 of the completed transcript. Compare the pair locally, or pass both independently kept values for a handoff.

```sh
fmsd reconcile-ingress controller.jsonl ingress.jsonl
fmsd reconcile-ingress controller.jsonl ingress.jsonl --expect-head "$CONTROLLER_HEAD" --expect-sha256 "$TRANSCRIPT_SHA256" --json
```

The **Order ID** under an incident's limit or release in the desk is the same UUID as in the report. Check the commissioned SR-ID and the limit in watts against the receiver's observation. A withheld limit must be absent from the capture. A business refusal can follow a successful match at ingress. An unexpected UUID usually means the capture spans another controller run; a missing row points to the receiver's capture interval or the controller's submission stage.

An independent receiver can export the same version 1 JSON Lines format: one newline-terminated row per admitted order, whole watts for a limit, `{"kind":"release"}` for a release. The reader accepts up to 32,768 rows, 4,096 bytes per row and 8 MiB in total; the controller log may be up to 128 MiB.

```json
{"version":1,"order_reference":"f62898e6-940f-4e5d-a32e-803282dd9fae","resource":"C1137355923","operation":{"kind":"limit","watts":7560},"received_at":"2026-11-24T08:01:02.123Z"}
```

The two timestamps come from different clocks. The controller reads its clock immediately before the issue check; the MSB reads its clock when its authenticated application admits the command, before returning HTTP 202. A receiver more than `--clock-tolerance-ms` (default 1000) behind the controller is `clock-reversed`; within the tolerance the order matches and the report keeps the measured difference. Use `0` only when both read the same clock. A timing qualification needs each clock's uncertainty and agreed timestamp points; equipment response needs a downstream measurement. [RFC 7679 §3.7](https://www.rfc-editor.org/rfc/rfc7679.html#section-3.7)

## Rehearse partial delivery to two EMS targets

Start with the [development lab setup](#run-a-controller-and-a-development-msb).

Two synthetic premises draw 35 kW through transformer T1, rated at 26 kW. The controller computes a separate ceiling for each commissioned resource. The lab profile lets both targets change in one tick, so the MSB can refuse the first order while the second is still pending.

In a fresh directory, start the receiver.

```sh
fms-lab msb-identities --out roles
fms-lab msb-peer --tls-dir roles/msb --outcome refuse-first-target --transcript ingress.jsonl
```

In a second terminal in the same directory, run the controller.

```sh
fms-lab dispatch-demo --closed-loop two-target --tls-dir roles/controller --evidence feeder.jsonl
```

| Target | Commissioned SR-ID | Protected floor and first ceiling | MSB reply |
|---|---|---:|---|
| ems-1 · two wallboxes | C1137355923 | 7.56 kW | Refused |
| ems-2 · one wallbox | C1137355949 | 4.20 kW | Succeeded |

The simulated load applies a ceiling only after a positive final reply. On the second tick T1 reads **30.2 kW**; the engine holds ems-2 and waits before it asks ems-1 again: a refused target gets no new order until five minutes after the refused decision. The controller exits 1 because a business order was refused; a transport or evidence-write failure stops submission instead. For comparison, start a new peer with `--outcome success` and fresh filenames: both limits succeed, T1 reads **23.76 kW** and the controller exits 0.

Stop the MSB and run `fmsd reconcile-ingress feeder.jsonl ingress.jsonl`. Both admissions of the mixed run reconcile, including the one later refused. Open `feeder.jsonl` in the authenticated desk: in either power-limit incident, **Feeder response** shows one transformer sample per tick. Follow a target name to its intervention, or a peer reply to its original evidence.

## Review an OpenADR site cap

```sh
cargo run --locked -p fms-lab -- openadr-site-cap > applied.json
cargo run --locked -p fms-lab -- openadr-site-cap --missed > missed.json
cargo run --locked -p fmsd -- serve --demo --port 0
```

Open the printed desk URL, choose **OpenADR rehearsal** and select `applied.json`. Find the event and receipt IDs, and read the two site meters before the cap, at its start and at expiry. During the one-hour window the dedicated charging site draws 7.56 kW and returns to 14 kW at expiry; the comparison site draws 9 kW throughout. In `missed.json` the addressed site acknowledges receipt, yet its meter stays at 14 kW under the cap. The desk reads the file in your browser; timestamps and meters are synthetic.

The optional `openadr` feature of `fms-adapters` maps a currently valid, first-delivery EMS limit to one targeted OpenADR 3 (1.1.0) `IMPORT_CAPACITY_LIMIT` interval in `KW`. This profile assumes the site's flexible load accounts for all import behind its meter; commission that explicitly. A household meter that also serves other loads needs a different profile. The VTN checks each VEN's target grants. The VEN acknowledges with an `EVENT_STATUS` report carrying `EVENT_RECEIVED`. The cap is fixed to whole watts and written in exact kW by `openadr::event` of [`flexibility`](https://github.com/hupe1980/flexibility), so the receiving peer's `openadr::limits` reads back the same watts. [OpenADR implementation and test suite](https://github.com/hupe1980/openadr)

The event is named only after the decision, `fms-<message id>`, never after the connection or premises. The target stays opaque too: a VEN can probe other VENs' targets, so `SiteCapBinding` refuses a target that is, or contains as a whole word, a market location ID, metering point ID, SR-ID or TR-ID. When the controller releases before the cap ends, `SiteCapBinding::lift` deletes the event (OpenADR 3.1.0 User Guide §7.9). A VEN subscribed to `DELETE` on events learns of it at once, any other VEN on its next read, so commission the VEN's subscription with `DELETE`. The rehearsal lifts the cap after the run and checks that the addressed VEN no longer sees it.

The receiving peer does not reuse FMS arithmetic. It decodes the event with [`flexibility`](https://github.com/hupe1980/flexibility), which reads the cap as exact watts and refuses a missing `KW` unit, a repeated payload or a fraction of a watt. The recording names that decoder in `peer_decoder`, next to each side's OpenADR release. The CLS.EEDI integration test maps a received Control Measures order to a control-box limit the same way.
