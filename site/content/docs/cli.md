+++
title = "CLI reference"
description = "fms and fmsd commands for simulation, evidence, reporting, feeder import, commissioning, replay, live telemetry, the flexibility market and erasure."
weight = 40

[extra]
seo_title = "fms and fmsd command reference"
group = "reference"
+++

`fms` runs the decision engine offline and checks its evidence. `fmsd` is the edge service: operator desk, telemetry, market and offline commands. Every command has `--help`.

## Decision engine and evidence

| Command | Result |
|---|---|
| `fms days` | List the ten reference days. |
| `fms sim cold-snap --seed 1 --out run` | Run one day with and without control and save its evidence, register, telemetry and monthly review manifest. `all` runs every day. |
| `fms floor --mode ems heat-pump:9 wallbox:11` | Calculate a connection’s protected minimum power (`--mode direct` for direct control). |
| `fms verify LOG --expect-head HASH` | Verify the hash chain, and with an independently recorded head that nothing was cut off. |
| `fms prove LOG --record SEQ` | Prove one record without the rest of the log (RFC 9162 inclusion proof, JSON); `--extends SIZE` proves the log only grew since its first SIZE records. `fms verify` prints the tree head `SIZE:ROOT`; `--anchor SIZE:ROOT` checks the log extends one recorded elsewhere. |
| `fms check-proof PROOF --head SIZE:ROOT` | Check a proof offline against a tree head from elsewhere (`--old SIZE:ROOT` for growth); exit 1 if it fails. |
| `fms keygen --out KEY --origin O` | Make a checkpoint signing key (never overwritten, mode 0600) and, beside it, `KEY.vkey`: the ML-DSA-44 verifier key to publish. Also prints the Ed25519 one for older verifiers. |
| `fms checkpoint LOG --origin O --key KEY --state DIR` | Sign the log's tree head as a C2SP checkpoint; refuse a log shorter than, or different from, the last one signed. `fms prove --checkpoint NOTE --log-key KEY.vkey` then writes a C2SP proof, and `fms check-proof PROOF --log-key KEY.vkey [--witnesses FILE --quorum N]` checks it. |
| `fms explain LOG CONNECTION` | List a connection’s recorded limits, reasons and acknowledgements. |
| `fms publish review --manifest FILE --json` | Review one reporting month. Check the status and blockers before export. |
| `fms publish export --manifest FILE --approval NAME --out NEW.csv` | Export an approved, reconciled field month. |
| `fms publish document --manifest FILE --out NEW.md` | Document each measure of the month (Ziff. 7.1) and check präventive Steuerung per area (Ziff. 10.5). `--json` for JSON. Exit 1 with findings. |
| `fms timing LOG` | Time each limit from grid result to first issue and to the MSB’s answer. Exit 1 when a first issue took longer than 300 s. |
| `fms timing LOG --page --measured-at WHERE` | Print the site’s timing page from a recorded run, naming where it was measured and the evidence head it came from. Refused for a log whose limits met the lab’s development peer. |
| `fms rotation STATION.csv [--chargers FILE] [--moved-at TIME]` | Clear an overload only one conductor sees: how many chargers to move, with the register which ones or which to measure first, with the time of the move whether it helped. `--format markdown` for the measure documentation, `sheet` for the crew. Exit 1 while something is left to do. [Rotate the phases](@/docs/phase-rotation.md) |
| `fms sr-id ID` | Validate an SR-ID, or complete ten characters with the check digit. |
| `fms bench accuracy --seeds 3` | Measure the grid-state estimate against an AC power flow and the FNN bounds, and in volts beside a sparse field study. Exit 1 when an FNN configuration fails. |
| `fms bench feeder --load F168.csv --meta META.csv --out DIR` | Run limits on a measured FeederBW feeder-head load, with and without control. |
| `fms bench phases --export DIR` | Run a day on the four-wire truth: minutes a phase or the neutral is out of limits while the mean phase is not, which measurement would have seen them, and the planned rotation, carried out on the truth. Exit 1 when it leaves an overload only one conductor sees. |
| `fms bench households FILE --source TEXT` | Estimate measured households no profile has seen: errors in volts against the mean phase, each phase and the customer’s meter. |
| `fms bench faults` | The weakest fault at each branch’s end: does the fuse melt, and would FMS take it for load? Exit 1 when such a fault would trigger a limit. |
| `fms bench envelope --export DIR` | Operating envelopes for an aggregator, one number per connection against the feeder’s limits themselves, and an evening judged by delivery and rebound. Exit 1 on an unsafe point. |
| `fms bench forecast --load F.csv [--weather W.csv] [--open-model F.csv]` | Backtest day-ahead feeder-load forecasts: fms’s against probcast’s baselines and an open model (Chronos-3), by WIS, by the error at the daily peak and by peak-alarm F1. One weather file, as forecast the day before, serves every load. Exit 1 when an open model is given and fms does not beat it. |
| `fms bench baseline` | Run the reference days without control, with a voltage-feedback controller and with FMS. Exit 1 when the baseline wins a day. |

[Reporting inputs and approval](@/docs/evidence.md#review-a-reporting-month) · [Reference days](@/docs/simulator.md) · [Benchmarks](@/docs/benchmark.md)

## Edge service

| Command | Result |
|---|---|
| `fmsd serve --demo feeder-trends --port 0` | Start a local operator desk and print its address. `--bundle FILE` or `--log FILE` opens your own feeder (requires `FMS_REVIEW_TOKEN`). |
| `fmsd example baseline --out NEW.json` | Write a bundled example to a new file. `fmsd example --help` lists them. |
| `fmsd import-cim --model FILE --bindings FILE` | Preview a CGMES 3.0 radial feeder. `--locations GL.xml` places the equipment on the desk’s map, `--out NEW.json` writes the feeder model. |
| `fmsd commission BUNDLE --on YYYY-MM-DD` | Validate the feeder inventory and show each target floor for a Berlin civil date. |
| `fmsd monitor --model FILE --map FILE --station ADDR --recording DIR` | Receive IEC 104 measurements, decide and record, for as long as it runs; continue the recording after a restart. [Recording](@/docs/telemetry.md#recording). `--tls-dir DIR` for IEC 62351-3, `--msb FILE` to send limits to a commissioned MSB. [Send to an MSB](@/docs/telemetry.md#send-limits-to-a-commissioned-msb) |
| `fmsd monitor … --cluster FILE` | Share one journal with two or more other nodes, so the loss of one costs seconds. `--form-cluster` founds the group, once, on one node; `--recording` is not needed. [Failover](@/docs/failover.md) |
| `fmsd replay-input BUNDLE --evidence NEW.jsonl` | Reproduce the decisions of an export or a recording directory and print a JSON report. `--since INSTANT` begins a recording there. |
| `fmsd compare BASELINE CANDIDATE --json` | Find the first changed decision or observation. Exit 0 means equal, 1 a material difference, 2 invalid or incomparable inputs. |
| `fmsd shadow LOG` | Verify a log and print its dispatch records as JSON Lines. |
| `fmsd reconcile-ingress LOG TRANSCRIPT --json` | Match orders to receiver admissions. Exit 0 means reconciled, 1 a discrepancy, 2 invalid inputs. |
| `fmsd market --register FILE --parties FILE --tls-dir DIR --listen ADDR --inbox FILE` | Serve the register to pinned certificates and take the aggregators’ signed offers and prognoses into the inbox. [Market service](@/docs/flexibility-market.md#run-the-market-service) |
| `fmsd flex request BUNDLE --forecast FILE --expiration TIME` | Assess a day-ahead congestion forecast and print the `flex-request@1` event, or nothing to ask. |
| `fmsd flex order BUNDLE --forecast FILE --expiration TIME --inbox FILE` | Order offers from the inbox (or `--offer FILE`, repeated) from the cheapest up until the need is covered; print the `flex-order@1` events, the shortfall and the skipped offers. |
| `fmsd flex settle --order FILE --inbox FILE --actual FILE` | Settle a D-Prognosis order against the received `flex-prognosis@1` events (or `--prognosis EVENT`, repeated) and print the `flex-settlement@1` event. `--d-prognosis FILE` replaces the events in the lab. |
| `fmsd erasure EVENT --export FILE --evidence FILE` | Answer an `erasure@1` event. Exit 0 with the final confirmation, 3 with a `pending` one while an export still holds the premises. [Answer an erasure](@/docs/operator.md#answer-an-erasure) |
| `fmsd probe [ADDR]` | Exit 0 when the ops listener at ADDR (default `127.0.0.1:9464`) is ready: a container healthcheck. |

| Option or variable | Effect |
|---|---|
| `--actor ID` | Required on `flex` and `erasure`: who runs the command, recorded as each event’s `authid`. Or set `FMS_ACTOR`. |
| `--identity-header NAME` | On `serve` and `monitor`: require the authenticating proxy’s header naming the person, show them in the desk and log each API request. [Name the operator](@/docs/operator.md#name-the-operator) |
| `--ops-listen ADDR` | On `serve`, `monitor` and `market`: serve `/livez`, `/readyz` and `/metrics` for an orchestrator. [Probes and metrics](@/docs/operator.md#probes-and-metrics) |
| `--bind-all` | On `serve --demo` with a fixed `--port`: listen on every interface of a container; the desk still answers only to `127.0.0.1:PORT`. |
| `FMS_REVIEW_TOKEN_FILE`, `FMS_WEBHOOK_SECRET_FILE` | Read the secret from a mounted file instead of the variable; setting both is refused. |

[Feeder import](@/docs/feeder-import.md) · [Commissioning and replay](@/docs/feeder-replay.md) · [Live telemetry](@/docs/telemetry.md) · [Flexibility market](@/docs/flexibility-market.md)

## Development lab

`fms-lab` provides an IEC 104 outstation, a Control Measures controller and receiver, local TLS identities and an OpenADR site-cap rehearsal. `fms-lab --help` lists the subcommands. [Protocol lab walkthroughs](@/docs/protocol-lab.md)
