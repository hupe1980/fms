+++
title = "Commission and replay a feeder"
description = "Check direct and EMS assignments, replay a feeder export offline, compare two exports and trace each proposed limit to its meter readings."
weight = 12

[extra]
seo_title = "Commission a low-voltage feeder and replay § 14a limits"
group = "operate"
+++

A feeder export holds one feeder's topology, its premises with their devices and control targets, and the timestamped meter readings and decision ticks of a review window. `fmsd` replays it offline through the same decision engine, so commissioning data, a disputed limit or a corrected export can be checked before anything is dispatched. Every dispatch record in a replay is a proposal.

## Rehearse a handoff with the installed service

From a new directory, write the two synthetic exports built into the service and compare them:

```sh
fmsd example baseline --out baseline.json
fmsd example corrected --out corrected.json
fmsd compare baseline.json corrected.json
```

Each writer prints the SHA-256 of the file it created and refuses to overwrite an existing one. The corrected export changes both arrivals of the same premises reading: of its 25 kW, the controllable devices draw 21 and the household 4. `compare` exits 1 and points to `bay-1` at `cycle-1`, where the proposed limit changes from 6.065 kW to 4.2 kW: what the household draws cannot be limited, so the devices give more. Exit 0 means decisions and coverage agree; exit 2 means the inputs are invalid or cannot be compared.

Set `FMS_REVIEW_TOKEN` and open either file with `fmsd serve --bundle baseline.json --expect-sha256 DIGEST`, using the digest printed for that file. Search for **bay-1**, open its first limit and select **Original evidence**. **Copy link** captures that record, its evidence page, the evidence head and the exact export identity. Reopening the link requires the same desk address and replay.

If a colleague has since loaded a corrected or extended replay, the desk reports the mismatch. Restore the original input at that address and choose **Recheck snapshot** to reopen the record, or choose **Open current incident register** to start afresh. Control-room notification links keep tracking their incident in the current register. A copied link contains no search text, file path or credential.

## Review a feeder log

```sh
fms sim cold-snap --out run
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
fmsd serve --log run/evidence.jsonl --feeder "North feeder"
```

Sign in as `operator` with the token as the password. To check against an independently recorded chain head, add `--expect-head HASH`. The service verifies the complete file before serving any data. A hash chain that is internally consistent proves neither its origin nor that it was not cut short at a valid record; that is what the independent head is for. The view stays at the last recorded event until you restart with another file. Times in the browser are Berlin time with their UTC offset.

## Reproduce a decision from meter inputs

From the checkout root, replay the synthetic export, keep the JSON report and open the same input in the desk:

```sh
bundle=services/fmsd/fixtures/feeder-export.json
cargo run -p fmsd -- replay-input "$bundle" --evidence proposed.jsonl > run-report.json
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run -p fmsd -- serve --bundle "$bundle"
```

In **Incidents**, search for **H1**, open its power limit and expand **Source readings**. The 11 kW reading in row `m-001` leads to a proposed 8.55 kW limit; the reading arrives twice and counts once. The next tick, six minutes after the measurement, finds no fresh observation and raises an incident. The engine also records a retry of the unconfirmed limit.

For a repeat review, pass `--expect-sha256 HEX` to either command with the digest recorded independently at intake. The report ties the exact input bytes to the executable digest, the configuration revisions and the output chain head. Reformatting the JSON, or changing configuration bytes under the same revision label, changes the input digest. A matching digest proves identity with the retained copy; the grid operator vouches separately for the export's origin and authorisation.

### Review observation coverage

Expand **Observation coverage** above the incident register, also on a quiet replay. Each row is one physical premises; each evaluated decision tick counts in exactly one column.

| Column | What the estimator used at that tick |
|---|---|
| Direct meter | A fresh, accepted measurement at the premises |
| Upstream estimate | An accepted reading of an upstream asset that constrains the premises estimate |
| Unobserved | The prior estimate alone |

The first unobserved tick shows its ordinal and timestamp. A single gap at two premises counts once in the feeder summary, and duplicate input rows count once. Ticks under an inactive rule set are listed separately. The counts describe the decision ticks present in the export; the report's `clock_gaps` lists long intervals between ticks.

In the mixed-feeder fixture, H1 has two direct-meter ticks and one unobserved tick, and its two control targets share that one meter. **Source readings** on a power limit show the simultaneous 25 kW readings for premises H1 and grid asset T1, both from `smgw-H1`, rows `m-001` and `t-001`; the CLI lists both under `proposed_limits[].input_rows`. At the last tick, **Rejected observation** shows the later transformer spike in row `t-spike` with its measured value and the reason it was rejected. In the report, `rejections[].source_row` names the measurement and `trigger_row` the arrival or tick that rejected it. To print the coverage from the checkout:

```sh
cargo run -p fmsd -- replay-input crates/fms-adapters/fixtures/mixed-feeder.json | jq .coverage
```

An authenticated client reads the same object from `GET /api/v1/replay/coverage` or the read-only MCP tool `get_replay_coverage`; the input digest identifies the export. An evidence log alone, and the bundled incident demo, hold too little input to compute coverage.

### Feeder export v2

Start from the checked-in example, `crates/fms-adapters/fixtures/mixed-feeder.json`. Declare one feeder, topology revision, assignment revision, power unit (`kW`) and rule set (`bk6-22-300/netzorientiert/2026-12`). Give the nominal grid voltage in kV and line resistances in ohms. Each electrical connection maps to one node and declares its devices and control targets. A market resource identifier, if given, must be unique. One export holds up to 128 connections, 256 lines and 10,000 rows in at most 8 MiB.

Each row carries a stable ID, the feeder and an arrival timestamp with UTC offset. A measurement adds its source, measurement time and a connection or asset reading. Source, measurement instant and target together identify one reading; one gateway can report several connections and grid assets at the same instant. A second row ID claiming the same source, instant and target makes the export ambiguous, and the import fails. A tick runs one decision cycle at its arrival time. Keep rows in nondecreasing arrival order; file order breaks ties, so place a reading before the tick that should use it. For an identical retransmission the first arrival wins; reusing an ID with different content rejects the export.

Include ticks during expected observation gaps and up to the end of the review window. The report lists intervals between ticks longer than the five-minute freshness window, readings already stale on arrival, engine rejections and stale/restored transitions, all for the supplied interval only. The replay stops at the last row, and the evidence file is written only for a valid run.

## Commission direct and EMS targets

From the checkout root, inspect the same feeder before and after a decision:

```sh
bundle=crates/fms-adapters/fixtures/mixed-feeder.json
cargo run -p fmsd -- commission "$bundle" --on 2026-01-15
cargo run -p fmsd -- replay-input "$bundle"
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run -p fmsd -- serve --bundle "$bundle"
```

| Meter | Target | Devices | Protected floor |
|---|---|---|---:|
| H1 | bay-1 · direct | One 11 kW wallbox | 4.20 kW |
| H1 | ems-1 · EMS | Two 7 kW wallboxes | 7.56 kW |

Search **H1** in the desk to find both target histories. Open **ems-1** to see its devices, the floor calculation and the source reading. Both proposals use the same household measurement. With aggregate metering, the allocator attributes to a target only the demand left after allowing its sibling targets their full installed capacity. Acknowledgements are matched by target and message ID.

For commissioning alone, the export may omit `rows`; replay needs at least one decision tick. `commission` lists, for the given Berlin date, the effective membership, the device evidence references and the Annex 1 floor calculation of each target. A member that becomes eligible later can appear in the declared membership before it counts towards the floor. A valid mapping prints `status: "ready"` and exits 0. An invalid one prints `status: "needs-review"` with a diagnostic and exits nonzero; correct the inventory and rerun before reviewing any proposed order.

### Participation and routing

Each device declares its operator, commissioning date and participation basis. Each evidence field holds a local reference to the grid operator's source record. FMS checks the declarations and their dates; the commissioning engineer checks the referenced records.

| `participation.basis` | Required information |
|---|---|
| `standard` | A qualifying new device commissioned from 1 January 2024 |
| `legacy` | Commissioning before 2024, `reduced_charge` and `evidence`. An agreed early transfer adds `transfer.on` and `transfer.evidence`. A qualifying device with reduced grid charges transfers by 1 January 2029. Legacy night storage heating keeps its separate regime. |
| `technical-exception` | Both `cannot_control_evidence` and `unreasonable_retrofit_evidence`, with commissioning by 31 December 2026 |
| `special-rights` / `non-space-thermal` | An `evidence` reference and a matching charging-point or thermal device category |

Declare each target's feeder-wide `id`, `mode` and `members` (device IDs local to the premises). Heat pumps and cooling equipment are grouped per connection and operator before the 4.2 kW threshold and the assignment checks. A direct target covers one legal unit; an EMS target can cover several. Every qualifying member, including one that participates only later, needs exactly one route. Keep permanently exempt and below-threshold devices in the inventory without a route. A target may carry its assigned market `resource` (SR-ID); replay uses local IDs, so check the SR-ID against the operator's assignment before dispatch. [Annex 1 §§ 2.4, 4.4–4.5 and 10](https://www.bundesnetzagentur.de/DE/Beschlusskammern/1_GZ/BK6-GZ/2022/BK6-22-300/Beschluss/BK6-22-300_Beschluss_Anlage1.pdf?__blob=publicationFile&v=1) · [Bundesnetzagentur guidance](https://www.bundesnetzagentur.de/DE/Vportal/Energie/SteuerbareVBE/artikel.html)

## Compare a corrected feeder export

From the checkout root, make a quiet feeder and remove one meter observation, both copies in a temporary directory:

```sh
work=$(mktemp -d)
jq '.grid.transformer.rating = 200' crates/fms-adapters/fixtures/mixed-feeder.json > "$work/baseline.json"
jq '.rows |= map(select(.id != "m-001"))' "$work/baseline.json" > "$work/corrected.json"
cargo run -p fmsd -- compare "$work/baseline.json" "$work/corrected.json"
```

At `cycle-1`, H1 changes from measured to reconciled: the transformer reading still supports an estimate. No target action changes, but the observation does, so the command exits 1. Comparing a file with itself exits 0. A different feeder, changed target membership or a mismatched decision clock exits 2; so does invalid input, with a hint to inspect it privately with `replay-input`.

`--json` prints a deterministic, versioned report. Read `same_input`, `same_evidence` and `outcome` separately: a reformat changes the input digest but not the decisions. Counts cover every aligned tick. The first difference lists all tied entities, both tick row IDs and, for each available action, its evidence sequence number and source rows.

Open each original with `fmsd serve --bundle FILE --expect-sha256 DIGEST`, using its own `input_sha256`. For a quiet tick, find its row in the retained input and inspect **Observation coverage**; for a proposed action, open its evidence record and source readings. Both runs stay offline.
