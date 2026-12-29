+++
title = "Documentation"
description = "Run, integrate and check FMS: the operator desk, feeder import, live telemetry, evidence, the flexibility market, benchmarks and the Rust crates."
sort_by = "weight"
+++

[Get started](@/docs/getting-started.md) with the local operator desk and a synthetic feeder day.

## Operate a feeder

- [Operator desk](@/docs/operator.md) — find a feeder, trace an incident or inspect a meter trend.
- [Feeder import](@/docs/feeder-import.md) — prepare a radial CIM extract and its ratings.
- [Commissioning and replay](@/docs/feeder-replay.md) — check assignments and compare two exports.
- [Live telemetry](@/docs/telemetry.md) — follow an IEC 104 reading into a shadow decision.
- [Failover](@/docs/failover.md) — keep deciding when a machine fails, on three nodes.
- [Plant review](@/docs/steuerbarkeitscheck.md) — inspect a plant’s setpoint, response and retests.
- [Evidence and reporting](@/docs/evidence.md) — verify a log and review a reporting month.
- [Flexibility market](@/docs/flexibility-market.md) — ask aggregators before § 14a control has to act.
- [Phase rotation](@/docs/phase-rotation.md) — find the chargers that overload one conductor and move them.

## Run a rehearsal

- [Simulator](@/docs/simulator.md) — run the ten reference days and a mock household.
- [Protocol lab](@/docs/protocol-lab.md) — exercise Control Measures and OpenADR with local peers.
- [Chronix](@/docs/chronix.md) — query the exported time series.
- [Shift handover](@/docs/desk-pilot.md) — rehearse evidence handoff and measure fleet lookup times.
- [Benchmarks](@/docs/benchmark.md) — the estimate against an AC power flow and the FNN bounds, limits on measured load, the forecast against Chronos-3.

## Understand the engine

- [Control cycle](@/docs/how-it-works.md) · [Grid state estimation](@/docs/grid-state.md) · [Control decisions](@/docs/decision.md)
- [Regulatory rules](@/docs/rules.md) · [Floor calculator](@/floor.md) · [Security controls](@/docs/security.md)
- [Command reference](@/docs/cli.md) · [Rust library](@/docs/library.md) · [Build a service](@/docs/build-a-service.md) · [Problem documents](@/docs/problems.md)
