+++
title = "CLI reference"
description = "Choose an FMS command for simulation, commissioning, replay or protocol development."
weight = 8
+++

## Decision engine and evidence

| Command | Result |
|---|---|
| `fms days` | List the eight reference days. |
| `fms sim cold-snap --seed 1 --out run` | Run one day with and without control and save its evidence, register and telemetry. |
| `fms floor --mode ems heat-pump:9 wallbox:11` | Calculate the protected minimum import power for a connection. |
| `fms verify LOG --expect-head HASH` | Verify the chain against an independently recorded head. |
| `fms explain LOG CONNECTION` | Inspect a connection’s recorded limits, reasons and acknowledgements. |
| `fms publish review --manifest FILE --json` | Review one reporting month. Check the returned status and blockers before export. |
| `fms publish export --manifest FILE --approval NAME --out NEW.csv` | Export an approved, reconciled field month. |
| `fms publish document --manifest FILE --out NEW.md` | Write the month's documentation of each measure (Ziff. 7.1), its retention date and the präventiv window per area. Exit 1 with findings. |
| `fms timing LOG` | Time each limit from grid result to first issue and to the MSB's answer. Exit 1 past five minutes. |
| `fms sr-id ID` | Validate or complete a market resource identifier. |
| `fms bench accuracy --seeds 3` | Measure the grid-state estimate against an AC power flow and the FNN bounds. Exit 1 when one fails. |
| `fms bench feeder --load F168.csv --meta META.csv --out DIR` | Run limits on a measured FeederBW feeder-head load, with and without control. |
| `fms bench baseline` | Run the reference days without control, with a voltage-feedback controller and with fms. Exit 1 when the baseline wins a day. |

[Reporting inputs and approval](@/docs/evidence.md#review-a-reporting-month) · [Reference days](@/docs/simulator.md) · [Benchmarks](@/docs/benchmark.md)

## Edge service

| Command | Result |
|---|---|
| `fmsd serve --demo feeder-trends --port 0` | Start a local operator desk and print its address. |
| `fmsd example baseline --out NEW.json` | Write a bundled example to a new file. Use `fmsd example --help` to list examples. |
| `fmsd import-cim --model FILE --bindings FILE` | Preview a radial equipment extract. Add `--locations GL.xml` to place the equipment on the desk's map, `--out NEW.json` to write the feeder. |
| `fmsd commission BUNDLE --on YYYY-MM-DD` | Validate feeder inventory and show the target floors for a Berlin civil date. |
| `fmsd monitor --help` | Show inputs for receiving IEC 104 measurements and capturing shadow decisions. Add `--msb FILE` to send limits to a commissioned MSB. [Send to an MSB](@/docs/telemetry.md#send-limits-to-a-commissioned-msb) |
| `fmsd replay-input BUNDLE --evidence NEW.jsonl` | Reproduce decisions and write a JSON report to stdout. |
| `fmsd compare BASELINE CANDIDATE --json` | Compare decisions and coverage. Exit 0 means equal, 1 means a material difference and 2 means invalid or incomparable inputs. |
| `fmsd shadow LOG` | Select commands and releases from a verified log. |
| `fmsd reconcile-ingress LOG TRANSCRIPT --json` | Match orders to receiver admissions. Exit 0 means reconciled, 1 means a discrepancy and 2 means invalid inputs. |
| `fmsd market --register FILE --parties FILE --tls-dir DIR --listen ADDR --inbox FILE` | Serve the register to pinned certificates and take the aggregators' signed offers and prognoses into the inbox. [Market service](@/docs/flexibility-market.md#run-the-market-service) |
| `fmsd flex request BUNDLE --forecast FILE --expiration TIME` | Assess a day-ahead congestion forecast and print the `flex-request@1` event, or nothing to ask. |
| `fmsd flex order BUNDLE --forecast FILE --expiration TIME --inbox FILE` | Order the cheapest offers in the inbox (or `--offer FILE…`) that cover the need; print the `flex-order@1` events, the shortfall and the skipped offers. |
| `fmsd flex settle --order FILE --inbox FILE --actual FILE` | Settle a D-Prognosis order against the received `flex-prognosis@1` events (or `--prognosis EVENT…`) and print the `flex-settlement@1` event. `--d-prognosis FILE` replaces the events in the lab. |
| `fmsd erasure EVENT --export FILE --evidence FILE` | Answer an `erasure@1` event. Exit 0 with the final confirmation, 3 with a `pending` one when an export still holds the premises. |
| `--actor ID` | On `flex` and `erasure`, required: who runs the command, recorded as each event's `authid` (CE-10). Or set `FMS_ACTOR`. |
| `--identity-header NAME` | On `serve` and `monitor`: require the authenticating proxy's header naming the person, show them in the desk and log each API request. [Name the operator](@/docs/operator.md#name-the-operator) |
| `--ops-listen ADDR` | On `serve`, `monitor` and `market`: serve `/livez`, `/readyz` and `/metrics` for an orchestrator. [Probes and metrics](@/docs/operator.md#probes-and-metrics) |
| `fmsd probe [ADDR]` | Exit 0 when the ops listener at ADDR (default 127.0.0.1:9464) is ready: a container healthcheck. |
| `--bind-all` | On `serve --demo` with a fixed `--port`: listen on every interface of a container; the desk still answers only to `127.0.0.1:PORT`. |
| `FMS_REVIEW_TOKEN_FILE`, `FMS_WEBHOOK_SECRET_FILE` | Read the secret from a mounted file instead of the variable; both set is refused. |

[Feeder import](@/docs/feeder-import.md) · [Commissioning and replay](@/docs/feeder-replay.md) · [Live telemetry](@/docs/telemetry.md) · [Flexibility market](@/docs/flexibility-market.md)

## Development lab

`fms-lab` provides an IEC 104 outstation, Control Measures controller and receiver, local TLS identities, and an OpenADR site-cap rehearsal. Use `fms-lab --help` for the subcommands. [Protocol lab walkthroughs](@/docs/protocol-lab.md)
