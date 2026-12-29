+++
title = "Pilot the operator desk"
description = "Rehearse a shift handover on the FMS operator desk and measure plant-fleet lookup performance on your own hardware."
weight = 24

[extra]
seo_title = "Pilot a grid operator desk: handover and lookup times"
group = "rehearse"
+++

## Run an observed shift handover

Use two authenticated browser sessions. Give the first reviewer a task and ask the second to reopen the evidence without guidance. Record the time to the correct source row, wrong selections and any difference between their conclusions.

| Task | Check |
|---|---|
| Find a feeder | Search by station, open a feeder and confirm its ID. Browser Back restores the directory page and selected row. [Station directory](@/docs/operator.md#choose-a-station-and-feeder) |
| Investigate a refusal | Open the partial-delivery incident, follow the refused order and inspect its premises. Copy the incident link. The second reviewer should identify the same feeder, refusal and next transformer reading. [Partial delivery](@/docs/operator.md#inspect-a-recorded-partial-delivery) |
| Inspect a measurement gap | Locate the last usable reading, the withdrawal and the next observation. Switch views and return to the same recorded event. [Measurement trends](@/docs/operator.md#inspect-a-measurement-trend) |
| Review a retest | Find work order `WO-2026-017`, open the earlier failed check and share its link. Verify that the second reviewer sees that attempt and its original meter reading. [Dated attempts](@/docs/steuerbarkeitscheck.md#when-the-plant-needs-a-retest) |

## Large-operator deployment boundaries

| Source | Supported scope |
|---|---|
| Station directory | Up to 256 stations and 1,024 feeders. The browser reads the full manifest; each destination authenticates on its own. |
| Feeder bundle | Up to 256 radial line sections and 128 premises. A commissioning-only model can have zero premises. |
| Measurement trend | Latest 120 events per channel. Gaps and withdrawn readings keep their status. |
| Plant review | Up to 10,000 synthetic recordings in one directory, up to 64 attempts per plant. Keep each source file for the attempts reviewers need to reopen. |

One service process has one review credential. Plant rehearsals use synthetic recordings only. Evaluate a shift workflow on your control room’s real screen sizes, keyboards, network and access gateway.

## Reproduce the fleet measurement

From the workspace root:

```sh
just fleet-check         # 10,000 plants, one recording each
just fleet-retest-check  # 5,000 plants, two recordings each
```

Both build a release `fmsd` and run 400 authenticated lookups from eight concurrent clients, checking the selected identity and digest of each answer. The output gives startup time, response size, median and p95 lookup time and, where available, sampled server memory. These timings cover local HTTP requests and JSON decoding; measure staff task time separately.
