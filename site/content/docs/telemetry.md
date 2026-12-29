+++
title = "Live feeder telemetry"
description = "Read IEC 104 stations over IEC 62351-3, follow a shadow proposal, and send limits to a commissioned MSB over Control Measures within five minutes."
weight = 13

[extra]
seo_title = "IEC 104 telemetry and § 14a limits to the MSB"
group = "operate"
+++

`fmsd monitor` reads one IEC 60870-5-104 station, runs the decision engine on every tick and records each input and decision for replay. Without `--msb` it only proposes; with it, limits go to the metering point operator.

## Where the data comes from

The grid operator supplies the station and feeder register, topology, equipment ratings and commissioned control assignments. Load the feeder as a version 2 model with empty or omitted `rows`. A second file maps the RTU's common address and information object address (IOA) to an asset, a premises or a busbar phase in that feeder revision. Measurements arrive over IEC 104. A household EMS may receive limits over a separately commissioned delivery path; it does not supply topology.

## Follow an overload in the lab

Build both programs and start the development outstation in one terminal. It waits for the controller, reports 8 kW, raises the load to 25 kW and disconnects. `--sample-age-secs 295` backdates the samples so the five-minute freshness limit is reached within the exercise.

```sh
cargo build --locked --release -p fmsd -p fms-lab
target/release/fms-lab iec104-station --port 24040 --sample-age-secs 295
```

In a second terminal at the workspace root, prepare a new directory and start the monitor. Enter a private desk password when prompted.

```sh
run="$(mktemp -d)"
target/release/fmsd example telemetry-model --out "$run/model.json"
target/release/fmsd example telemetry-map --out "$run/points.json"
printf 'Local desk password: '
read -rs FMS_REVIEW_TOKEN
echo
export FMS_REVIEW_TOKEN
target/release/fmsd monitor --model "$run/model.json" --map "$run/points.json" \
  --station 127.0.0.1:24040 --recording "$run/recording" \
  --port 0 --tick-seconds 1 --ticks 12
```

Open the printed **Telemetry** URL and sign in as `operator` with that password. Transformer **T1** and premises **H1** see the same load at different points. After the station disconnects, the last good readings stay fresh until they are five minutes old; the decision clock keeps running. Restarting the station on the same port supplies fresh readings.

![T1 and H1 still have fresh 25 kW readings immediately after the station disconnects.](../../images/live-telemetry.png)

## Inspect recent measurements

The **Measured trend** above the point cards keeps the 8 kW and 25 kW readings even if you open the desk after the rise. **View trend** on a point card shows its channel and source times. **Pause updates** freezes the view while the monitor keeps recording; every state on screen then says it was true when paused. If the desk loses its feed, live values are hidden until it returns, and what you had opened stays open. Reopen the recording to inspect the same rows offline. [Read a signed power trend](@/docs/operator.md#inspect-a-measurement-trend)

## Watch the open alarms

**Open alarms** lists what the decision core reports and has not withdrawn: a grid state that is not determinable, a shortfall the floors leave, feed-in above a rating, a station whose readings contradict everything else, or a voltage outside 230 V ± 10 %. Each line names the subject, since when, and the evidence record. An alarm asks for a look; it limits nobody. With `--ops-listen`, `fms_open_alarms` carries the count to Prometheus.

## Explain a proposed limit

Under **Proposed limits**, expand a target.

| Operator question | Where to look |
|---|---|
| Why did FMS propose a limit? | Compare the decision's estimate with its operating threshold. Here the transformer is rated at 18 kW with a 90 % trigger at 16.2 kW; T1 and H1 both report 25 kW. Thermal estimates are in kW, voltage estimates in per unit (p.u.). |
| What would the target receive? | The proposed ceiling, the protected floor, the reason and the expiry. Without `--msb` these are shadow proposals; equipment response is confirmed only by a delivery record. |
| Which observations supported it? | Source, target, measured kW, measurement time and receiver arrival time. These stay tied to the decision while the point cards go stale or update. |

The desk keeps the latest 20 proposals. Each shows up to 12 referenced observations, the constraining thermal asset and the addressed premises first. If an observation is no longer available, its identity and source time remain visible; the evidence record carries the full list.

![Record 6 proposes 9.326 kW for ems-1 with a 7.56 kW floor. The estimated transformer load is nearly 25 kW against the 16.2 kW threshold. Both original meter readings are 25 kW.](../../images/proposal-evidence.png)

## Locate a voltage drop

With `FMS_REVIEW_TOKEN` set as above, open the two-branch example.

```sh
run="$(mktemp -d)"
target/release/fmsd example voltage-drop --out "$run/west.json"
target/release/fmsd serve --bundle "$run/west.json" --port 0
```

In **Incidents**, open the limit for **ems-west**. **H1** reported 25 kW of active power. FMS estimates **0.9033 p.u. at west-end**, below the **0.91 p.u.** operating threshold, and proposes **18.66 kW** for ems-west with a **4.2 kW** protected floor. Open the node in the feeder topology to see its supply path through **L-west**; the second branch ends at **east-end**. An independent AC power flow on the same inputs gives 0.9031 p.u. at west-end and 1.0000 p.u. at east-end. [pandapower bus results](https://pandapower.readthedocs.io/en/stable/elements/bus.html#result-parameters)

![Command evidence for ems-west. The voltage node links to west-end in the same feeder. The panel separates estimated voltage and its threshold from the proposed limit and protected floor.](../../images/voltage-location.png)

To reproduce the decision from live IEC 104 input, start the lab station again. In another terminal with the same `FMS_REVIEW_TOKEN`, run the monitor; `jq` removes the recorded inputs so the station supplies them.

```sh
run="$(mktemp -d)"
target/release/fmsd example voltage-drop --out "$run/example.json"
jq 'del(.rows)' "$run/example.json" > "$run/model.json"
target/release/fmsd example voltage-map --out "$run/points.json"
target/release/fmsd monitor --model "$run/model.json" --map "$run/points.json" \
  --station 127.0.0.1:24040 --recording "$run/recording" --port 0 --tick-seconds 1 --ticks 12
```

Expand the live proposal, note the node and record number, then verify the recording as below. Voltage evidence without a recorded node is marked as unrecorded.

## Verify the handoff

After **Capture complete**, open **Evidence head** and choose **Copy evidence head**. Keep it together with the proposal's record number; a head from an earlier tick differs from the completed one. Press Ctrl-C, then run the following in the same terminal and paste the head.

```sh
printf 'Completed evidence head: '
read -r expected_head
target/release/fmsd replay-input "$run/recording" --expect-head "$expected_head" \
  --evidence "$run/evidence.jsonl" > "$run/report.json"
```

A matching head produces the run report and a new evidence file. A mismatch exits with an error before writing either. To inspect one decision, read its record from the verified file.

```sh
printf 'Proposal record number: '
read -r seq
jq -c --argjson seq "$seq" 'select(.seq == $seq) | .event' "$run/evidence.jsonl"
```

The command records its target, floor and expiry; its input references are under `reason.inputs`. The recorded rows give the local time the engine admitted each input; the live desk also shows when the receiver read it from the wire. `target/release/fmsd serve --bundle "$run/recording" --port 0` opens the network model and coverage in the replay desk. To verify the exact input bytes as well, pass an independently recorded SHA-256 with `--expect-sha256`.

## Commission a source

The examples use common address 1, IOA 100 for T1 and IOA 101 for H1. Each power binding declares W, kW or MW and its import or export sign. A station that measures its low-voltage busbar adds up to three voltage points, phase to neutral in volts and without a direction. With all three, limits for voltage start from the [measured busbar](@/docs/grid-state.md#voltage-band):

```json
{"ca": 1, "ioa": 110, "target": {"busbar": "L1"}, "unit": "V"}
```

Before connecting, the monitor checks unique addresses, unique destinations and the exact feeder and topology revision. One monitor observes one station. A map holds 1 to 512 points, each on a distinct commissioned destination. A feeder model holds one transformer, up to 256 line sections and up to 128 premises.

Send periodic or spontaneous short floating-point values with time tag (M_ME_TF_1) and good quality. CP56Time2a is read as UTC unless the map sets `"time_zone"`: `"cet-cest"` reads CET, or CEST when the summer-time (SU) flag is set; a fixed offset such as `"+01:00"` applies all year. A tag whose SU flag the station clock could not have written at that instant is refused as `invalid-time`: SU on a UTC or fixed-offset map, SU missing in summer, or a local time skipped by the spring change. `fms-lab iec104-station --tz cet-cest` rehearses a local-time station.

The desk shows the source measurement time and the time the receiver read the point; the recording orders inputs by local admission time. A new unusable observation withdraws the point's previous value, and older or repeated readings cannot refresh it. After a link loss the monitor reconnects after 1 s, doubling up to 60 s, with half of each wait random so that an area's stations do not all return in the same second. It never sends a general interrogation: an untimed reply would withdraw a good reading. Field use needs the operator's commissioned RTU, point list and clock convention. [IEC 60870 protocol implementation](https://github.com/hupe1980/iec60870)

## Connect over IEC 62351-3

To read a station over the network, give the monitor its IEC 62351-3 identity: a directory with the trust anchors (`ca.pem`), the master's certificate chain (`cert.pem`) and its key (`key.pem`). The station's certificate must chain to the anchors and carry `--tls-server-name` (default: the station's IP address). Both sides authenticate, with TLS 1.2 or 1.3 and AEAD suites only, on the registered port 19998. Over TLS 1.3 the monitor offers the post-quantum hybrid X25519MLKEM768 first and falls back to X25519.

```sh
target/release/fms-lab iec104-identities --out ids
target/release/fms-lab iec104-station --port 19998 --tls-dir ids/station &
target/release/fmsd monitor --model feeder.json --map map.json --station 127.0.0.1:19998 \
  --tls-dir ids/master --tls-server-name station.localhost --recording recording --port 0
```

![The North station's desk over IEC 62351-3. Below Station connected · Recording, the session reads TLSv1_3, TLS13_AES_256_GCM_SHA384, the post-quantum key exchange X25519MLKEM768 and CN=station; T1 and H1 show fresh 8 kW readings.](../../images/live-telemetry-tls.png)

The desk status names the session, for example `IEC 62351-3 · TLSv1_3 · TLS13_AES_256_GCM_SHA384 · X25519MLKEM768 · CN=station`, or the reason the last handshake was refused, before any IEC 104 frame. Plain IEC 104 is accepted only to a numeric loopback address, such as the local end of a protected forward. The monitor only receives: its session has no way to send a command. [Profile deviations](https://docs.rs/iec60870/0.7.0/iec60870/tls/index.html)

## Send limits to a commissioned MSB

With `--msb FILE` the monitor sends each limit and release to the metering point operator over the BDEW Control Measures API and records every step in the evidence log as a receipt:

```json
{
  "destination": "https://msb.example.de/api",
  "identity": {"cert": "emt/cert.pem", "key": "emt/key.pem"},
  "trust": ["sm-pki/root.pem"],
  "signing": {"cert": "emt/signing.pem", "key": "emt/signing.key"},
  "callback": {
    "listen": "0.0.0.0:8443",
    "origin": "https://fms.example.de",
    "identity": {"cert": "emt/cert.pem", "key": "emt/key.pem"},
    "trust": ["sm-pki/root.pem"]
  }
}
```

- **Transport.** HTTPS only, mutual TLS with `identity`, the MSB's certificate chained to `trust`, no redirect, no proxy, 10 s per request. A trust file may hold the root and its sub-CAs; a file without a certificate stops the start. Private keys must be readable by their owner only (`chmod 600`), or the monitor does not start.
- **Signature.** Each request carries a TR-03116-3 content signature (`X-BDEW-SIGNATURE`, ECDSA brainpoolP256r1) over the URL and its headers. The signing certificate is an SM-PKI content-signing certificate (key usage digitalSignature, no extended key usage). A retry carries a new `transactionId` and repeats the first as `initialTransactionId`, the order's idempotency key.
- **Five minutes.** A limit leaves within five minutes of the grid result it answers (Anlage 1 Ziff. 4.2) or not at all; later it is recorded as *withheld*. A release is sent for five minutes after it was decided. Until then the monitor repeats a failed attempt, first after half a second, then after up to 32 s. An order nobody accepted by then is *unresolved*, and the engine is not told it arrived. A newer order for the same target replaces one still being repeated.
- **Answers.** The MSB's callbacks arrive on `callback.listen`. Each needs a client certificate and a content signature over `callback.origin` plus the path, both chained to `callback.trust`; an unsigned answer gets 401, one with a body 413. An answer references the order's first transaction. A positive answer settles the incident; `unable` and `overload` are refusals, and the engine waits five minutes from the refused decision before it asks that target again. `communicationFailure` means the MSB lost the control box: the limit may still apply, so the order is *unresolved* and a later answer still settles it.

The desk status names the destination and counts sent, accepted, confirmed, refused, withheld and unresolved orders; without `--msb` it reads *Shadow only · nothing is sent*. Each incident lists its receipts with the time from grid result to first issue and from first issue to answer. `fms timing evidence.jsonl` reads the same times from the log and exits 1 if any first issue took longer than 300 s. With `--ops-listen`, the metrics `fms_dispatch_issue_seconds`, `fms_dispatch_answer_seconds`, `fms_dispatch_unresolved_total` and `fms_dispatch_release_failed_total` carry them to Prometheus. Watch the last one: a release that failed leaves a customer limited until the order ends.

Rehearse against the lab MSB:

```sh
read -rs FMS_REVIEW_TOKEN && export FMS_REVIEW_TOKEN    # the desk password
target/release/fmsd example telemetry-model --out feeder.json
target/release/fmsd example telemetry-map --out map.json
target/release/fms-lab msb-identities --out msb-ids
target/release/fms-lab msb-peer --tls-dir msb-ids/msb &
target/release/fms-lab iec104-station --port 24041 --hold-secs 600 &
target/release/fmsd monitor --model feeder.json --map map.json --station 127.0.0.1:24041 \
  --recording recording --msb msb-ids/controller/msb.json --port 0
```

The station raises its load, FMS limits the EMS target **ems-1**, and the desk status counts one order sent, accepted and confirmed. The feeder's second target, **bay-1**, has a direct control box; the monitor says that its limit cannot go out as an aggregate EMS order.

To keep deciding and sending when a machine fails, run three nodes: [Failover](@/docs/failover.md).

A field destination is a commissioning decision taken by people: the MSB's address, its SM-PKI roots and the certificate it answers with.

## Access the desk

The desk and `GET /api/v1/telemetry` require the same private credential; clients use it as a bearer token. The service contract is at `/openapi.json`.

## Keep a recording for years {#recording}

`--recording DIR` begins a recording or continues the one in `DIR`. A monitor that was stopped, updated or lost its power goes on where it stood: limits in force keep their end, open orders are repeated under their first transaction, the präventiv budget runs on, and there is one evidence log.

| File | Holds |
|---|---|
| `000001.jsonl` | the feeder model, then one input a line |
| `000002.jsonl` … | the model and the state the file before ended in, then the inputs that follow. A new file begins after 10,000 rows or 8 MiB, and at every regular stop |
| `evidence.jsonl` | every evidence record, as one hash chain from record 1. `fms verify`, `fms checkpoint` and `fms prove` read it while the monitor runs |

- **What is safe on disk.** A row is written before anything it caused leaves the house. After a power cut, at most the inputs since the last tick are missing.
- **Check it.** `fmsd replay-input DIR` derives the whole evidence log again and compares it with `evidence.jsonl`. It also checks that each file begins with the state the one before it ends in. `--since 2027-03-01T00:00:00Z` starts at the file that holds this instant; `fmsd serve --bundle DIR --since …` opens the same part in the desk. One replay holds up to a million rows, about two months of five-second ticks.
- **Update fmsd.** Stop the monitor with SIGTERM and start the new version. After a crash, a version that may decide otherwise is refused until the old one has closed the file.
- **Change the feeder.** Another model, or a new rule-set edition, begins a new recording in a new directory.
- **Keep it.** The files are the grid operator's documentation and name connections: keep them all, readable only by the service account.

If writing fails, the desk shows the cause, and everything recorded until then stays.
