+++
title = "Simulator"
description = "Ten reference days on a generated LV feeder with AC power-flow truth, late meter data and lossy commands, plus mock EEBUS and CLS.EEDI receivers."
weight = 20

[extra]
seo_title = "Low-voltage feeder simulator with AC power flow"
group = "rehearse"
+++

The simulator runs the FMS against a feeder whose true state it knows, so every decision can be
checked against what physically happened. `fms days` lists the reference days; `fms sim <day>`
runs one with and without the FMS, `fms sim all` runs them all.

## The feeder

The generated feeder has a 400 kVA transformer and four branches of NAYY 4×150 turning into
4×95, with three households per node. Each seed gives another feeder. Households have:

- base load with morning and evening peaks;
- heat pumps whose registered power includes the Heizstab, drawing about a third of it at
  −12 °C and three quarters at the evening peak;
- wallboxes with a real energy need, so curtailed charging comes back later;
- PV and storage.

Half of the heat not delivered is made up later. The truth is an AC power flow of the feeder
([gridflow](https://crates.io/crates/gridflow)) with each cable's R and X, independent of the
linear model the FMS estimates and decides on. On a day with single-phase loads the truth is
four-wire: a neutral in every cable, earthed at the station and at each house, and congestion is
judged phase by phase while the FMS still reads balanced instruments.
[Benchmarks](@/docs/benchmark.md) runs the same core on measured feeder load.

## What the FMS sees

- the metered share of households, with 1 % noise, one minute late;
- the Ortsnetzstation's transformer, or every feeder, depending on the day;
- profiles for everyone, with uncertainty for intermittent loads such as an 11 kW wallbox.

## The other end

Each household has a simulated Steuerbox. It applies commands, loses 2 % of them and of the
acknowledgements, and falls back to its failsafe on a lost channel. Behind it, a household guard
applies the limit locally and counts every limit below the floor it computes itself.

## The days

| Day | What it shows |
|---|---|
| `cold-snap` | relief at the transformer |
| `wallbox-evening` | a cable and the voltage at the end of one branch, measured per feeder |
| `single-phase-evening` | the same estate with its cars on one phase: an overload the balanced view cannot see |
| `pv-noon` | no intervention on a quiet feeder |
| `voltage-dip` | every inverter tripping at once: a true reading that contradicts every profile, followed, and nobody limited |
| `channel-outage` | planning with the failsafe |
| `lying-sensor` | rejection of implausible station and meter readings |
| `beyond-14a` | a shortfall, and Netzausbau proposed |
| `dark-station` | a station that measures nothing and half the households metered: not determinable, nobody limited |
| `blind-feeder` | präventiv control and its rebound |

`cargo test` runs every day on four seeds. It asserts:

- zero limits below a floor;
- relievable days relieved;
- quiet days silent;
- a feeder below the FNN share limits nobody and says so once;
- präventiv within two hours a day;
- that a seed replays bit for bit.

## Develop with a mock household

From an FMS checkout, run the offline protocol demo:

```sh
scripts/mock-hems demo
```

The demo discovers an LPC Controllable System, binds it, applies a limit, then stops heartbeats
and advances virtual time into failsafe. The first run needs Git, Cargo and internet access to
build the pinned EEBUS 0.13.1 examples with the FMS development patch; later runs reuse the
binaries under `target/mock-hems/`.

### Verify a real FMS command on two receivers

```sh
scripts/mock-hems check
scripts/mock-hems check --peer go --json
```

The check runs `cold-snap` with seed 1, takes its first command, converts kW to watts and keeps
the duration between issue and expiry: **10,500 W for 3,600 seconds**. It sends the command
through a simulated Steuerbox over SHIP/TLS to locally launched Rust and Go peers, with
disposable identities, explicit peer trust and dynamic ports.

| What the check observes | Rust household | Go EVSE |
|---|---|---|
| Acknowledgement of a timed write, the FMS command and explicit release | Sender's write counter | Sender's write counter |
| Expiry after a three-second limit | Receiver leaves active state | Only the acknowledgement is checked |
| Missing heartbeat and recovery | Receiver falls back to 4,200 W, then accepts 6,500 W on reconnect | Not checked |
| Write below the configured floor | Sender receives a refusal | Example approves all writes |

The full check takes three to four minutes after the first build, because the Rust run waits for
a real heartbeat timeout. It needs Python 3.11+ and Cargo; the Go check also needs Go and builds
the [enbility EVSE example](https://github.com/enbility/eebus-go/tree/0aa83d264add807f8bd5f54aabd7ba82fd9e8c04/examples/evse).
Use `--peer rust` for a Rust-only run. A missing response, early exit or timeout fails the
command. The JSON output separates protocol acknowledgements from local mock observations. Whether
power actually changed needs a separate measurement.

### Pair an interactive peer

For a network test, start the household in one terminal:

```sh
scripts/mock-hems household
```

Start the simulated Steuerbox in another:

```sh
scripts/mock-hems steuerbox --dial 127.0.0.1:4712 --limit 6000 --for 120
```

The peers listen on all interfaces, advertise over mDNS and print their certificate identifiers
(SKIs). Compare the SKIs before approving pairing. The household models a consumer with a
4,200 W floor and a 4,200 W failsafe and shows the decision and its effective limit. To exercise
refusal, restart the Steuerbox with `--limit 3000`; to release, with `--release`. Each role keeps
its own identity and trust store under `target/mock-hems/`. For another household, give a
distinct `--state DIR`, `--name` and `--port`.

Either peer can be replaced by a compatible external LPC implementation.

## From a feeder decision to a protocol order

`fms sim` compares the same demand with control enabled and disabled. Read congested minutes,
peak loading, curtailed energy and the most affected household together. On `cold-snap`, seed 1,
control reduces congestion from 135 minutes to zero and peak loading from 125.8 % to 93.5 %. It
curtails 513.3 kWh across the feeder, with no limit below a floor.

The protocol lab sends such limits over Control Measures v1 to a development MSB, checks the
five minutes from grid result to issue, and ends with an operator release. The
desk separates the HTTP receipt from the MSB's final reply; whether the feeder was actually
relieved shows only in later timestamped measurements.
[Run the peer and controller](@/docs/protocol-lab.md#run-a-controller-and-a-development-msb) ·
[Use the measurement-derived limit](@/docs/protocol-lab.md#rehearse-a-delayed-grid-result) ·
[Follow a limit through recovery](@/docs/protocol-lab.md#follow-an-automatic-limit-through-recovery)

To compare who is drawn on, run the same day and seed under both selections:

```sh
fms sim wallbox-evening --seed 1 --selection netzbereich --json > netzbereich.json
fms sim wallbox-evening --seed 1 --selection downstream --json > downstream.json
```

Both start from the same uncontrolled baseline: 50 congested minutes and 112.9 % peak loading on
L4-01.

| Seed-1 result | Netzbereich | Downstream |
|---|---:|---:|
| Congested minutes with control | 0 | 0 |
| Peak loading with control | 92.9 % | 92.9 % |
| Curtailed energy, all households | 430.4 kWh | 262.0 kWh |
| Most curtailed household | 23.6 kWh | 24.5 kWh |
| Floor violations | 0 | 0 |
| Relief / renewal / restoration commands | 147 / 230 / 267 | 102 / 83 / 151 |

Downstream selection curtails 168.4 kWh less in total, while its most affected household gives
up 0.9 kWh more: a trade-off that congested minutes alone would hide.

## Check a CLS.EEDI dispatch

Run the CLS.EEDI equipment check from the workspace root. It uses an in-process backend, a
simulated device and a virtual clock.

```sh
just cls-eedi-check
```

The test takes H405c's first limit from `cold-snap`, seed 1. A synthetic registration maps H405c
to SR-ID `C1137355923` and device route `lab-ems-405c`. The Control Measures HTTP router decodes
the FMS order in-process; the receiving fixture then exchanges encoded CLS.EEDI messages with the
local-device simulator.

| Time after issue | What the check verifies |
|---|---|
| 0 s | The MSB accepts a 10.500 kW order with an absolute end one hour later. Its preliminary reply leaves the equipment outcome pending. |
| 7 s | The commissioned device receives a 10,500 W ceiling with 3,593 seconds left. Another route refuses the delivery. |
| 17 s | After a lost acknowledgement, the identical control returns the cached equipment reply. A device state read reports 3,583 seconds remaining. |
| 3,600 s | The device reports the limit inactive at the original FMS deadline. |

Two further runs check that a refusal and an unsupported equipment operation are traced to the
FMS message and target. A positive result shows simulated equipment acceptance; physical delivery
needs independently observed power.
[KEO CLS.EEDI 1.2.0 control limits and state reads](https://github.com/KEO-cls-eedi/specification/blob/1.2.0/doc/clseedi.md)

The two-target MSB rehearsal couples modelled household power to individually confirmed
ceilings. From the same 35 kW, a refused first limit leaves the next aggregate reading at
30.2 kW; with both accepted it is 23.76 kW.
[Compare the two runs](@/docs/protocol-lab.md#rehearse-partial-delivery-to-two-ems-targets)
