+++
title = "Getting started"
description = "Run the operator desk, simulate a feeder day and verify the evidence."
weight = 1
+++

## Run the demo in a container

```sh
just demo        # or: docker compose -f deploy/compose.yaml up --wait
```

Open <http://127.0.0.1:8787/>. The container serves a synthetic feeder replay, needs no token and answers only on your machine's loopback. `just demo-down` stops it; `just demo build` builds the image from source. `just doctor` lists any tool you are missing.

## Build from source

With Rust 1.96 or newer, run these commands from the workspace root. The desk includes a synthetic feeder and two recorded EMS responses.

```sh
cargo install --locked --path crates/fms
cargo install --locked --path services/fmsd
fmsd serve --demo partial-delivery --port 0
```

Open the printed investigation URL. Select each target’s reply, then inspect the next transformer reading. Press Ctrl-C to stop the service. [Partial-delivery walkthrough](@/docs/operator.md#inspect-a-recorded-partial-delivery)

## Run a day

```sh
fms days
fms sim cold-snap
```

Compare the transformer loading and congestion minutes with and without control. The floor checks count limits below the guaranteed minimum. Use `fms sim all` for all seven reference days or `--seed` to try another simulated feeder. [Simulator inputs and scenarios](@/docs/simulator.md)

## Keep the evidence

```sh
fms sim cold-snap --out day/
fms verify day/evidence.jsonl
fms explain day/evidence.jsonl H101c
fms publish review --manifest day/reporting-month.json
```

`verify` checks the recorded chain. `explain` shows one connection’s decisions. The reporting review identifies missing coverage because the simulation supplies one day of the month. [Reporting review and export](@/docs/evidence.md#review-a-reporting-month)

## Try a corrected feeder

Write the bundled exports with `fmsd example baseline --out baseline.json` and `fmsd example corrected --out corrected.json`. Run `fmsd compare baseline.json corrected.json` to find the first changed decision. This example returns exit code 1. [Open the changed decision in the desk](@/docs/feeder-replay.md#rehearse-a-handoff-with-the-installed-service)
