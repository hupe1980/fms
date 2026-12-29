+++
title = "Getting started"
description = "Run the FMS operator desk in a container or from source, simulate a § 14a reference day and verify its hash-chained evidence."
weight = 1

[extra]
seo_title = "Run a § 14a EnWG flexibility management system locally"
group = "start"
+++

## Run the demo in a container

```sh
just demo        # or: docker compose -f deploy/compose.yaml up --wait
```

Open <http://127.0.0.1:8787/>. The container serves a synthetic feeder recording, needs no token and answers only on your machine’s loopback; metrics are at <http://127.0.0.1:9464/metrics>. `just demo-down` stops it, `just demo build` builds the image from source and `just doctor` lists any tool you are missing.

## Build from source

With Rust 1.96 or newer, run from the workspace root:

```sh
cargo install --locked --path crates/fms
cargo install --locked --path services/fmsd
fmsd serve --demo partial-delivery --port 0
```

The desk opens a synthetic feeder with two recorded EMS responses. Open the printed investigation URL, select each target’s reply, then inspect the next transformer reading. Ctrl-C stops the service. [Partial-delivery walkthrough](@/docs/operator.md#inspect-a-recorded-partial-delivery)

## Run a day

```sh
fms days
fms sim cold-snap
```

The report compares transformer loading, congested minutes and voltage with and without FMS, and counts any limit below the protected minimum power. `fms sim all` runs all ten reference days; `--seed` draws another simulated feeder. [Simulator inputs and scenarios](@/docs/simulator.md)

## Keep the evidence

```sh
fms sim cold-snap --out day/
fms verify day/evidence.jsonl
fms explain day/evidence.jsonl H101c
fms publish review --manifest day/reporting-month.json
```

`verify` checks the hash chain. `explain` lists one connection’s limits with their reasons and acknowledgements. The reporting review reports the month as blocked, because the simulation covers one day of it. [Reporting review and export](@/docs/evidence.md#review-a-reporting-month)

## Try a corrected feeder

```sh
fmsd example baseline --out baseline.json
fmsd example corrected --out corrected.json
fmsd compare baseline.json corrected.json
```

`compare` shows the first changed decision and exits 1, because less of the corrected premises reading is controllable, which lowers the limits. [Open the changed decision in the desk](@/docs/feeder-replay.md#rehearse-a-handoff-with-the-installed-service)
