+++
title = "Evidence"
description = "Verify a recorded decision, document each measure for BK6-22-300 and review a reporting month."
weight = 6
+++

## The log

Every output of the engine is a record: commands, restores, releases, alarms, refused
measurements, state changes and ignored acknowledgements. Each record carries its sequence
number, its time, the SHA-256 of the record before it, and its own hash.

```console
$ fms verify evidence.jsonl
✓ 1351 records, chain intact
$ fms verify evidence.jsonl --expect-head 9f3a…
✗ the anchored head is not in this log — records were removed from its end, or it is another log
```

Verification reports the first broken link. To identify a truncated or rewritten log, retain its final hash independently and pass it to `--expect-head`.

For voltage-driven reductions, `reason.voltage_node` names the node selected at decision time. The estimate and its threshold use per unit. The recipient, ceiling and floor refer to active power control in kW. A recorded log can omit the node when it predates this field. Keep that log with its original head. Replaying the source measurements with a newer engine can produce enriched records and a different head. [Voltage example](@/docs/telemetry.md#locate-a-voltage-drop)

Read `reason.needed` in the constraint's unit. Thermal relief is in kW. Voltage relief is the required change in per-unit voltage. If all eligible reductions still leave the node below its hard voltage floor, the `voltage-shortfall` alarm records the remaining gap as `missing_pu`.

## Documentation for one connection

```console
$ fms explain evidence.jsonl H101c
H101c — 3 reductions

  15.01. 17:35–18:20  ≤ 6.10 kW  floor 4.20 kW  relieve · netzorientiert  on T1 · 31 measurements  acknowledged 17:35:00
```

If a capture ends at the instant of a limit, `fms explain` can still show the original command, ceiling, floor and constraint location. The log establishes no duration for that limit. To try it, replay the West example with `fmsd replay-input west.json --evidence west.jsonl` and run `fms explain west.jsonl ems-west`.

For each reduction it shows:

- when it started and ended;
- the limit and the floor it respected;
- why, and under which regime;
- the measurements behind it;
- when the simulated Steuerbox acknowledged it. In field use, the DSO must establish what the partner response attests.

Nothing about other connections appears.

## Document each measure

BK6-22-300 Anlage 1 Ziff. 7.1 asks the DSO to document every measure: what triggered it, whom it
addressed and how deeply, and to keep that for two years after it ended (Ziff. 7.3).
`fms publish document` writes that documentation for one reporting month, from the same
manifest, evidence log and register as the review:

```sh
fms publish document --manifest day/reporting-month.json --out day/measures.md
```

```text
### M001 · 14.10.2026 18:10 – 14.10.2026 22:45 · netzorientiert · Auslastung von L4-01

Anlass: Schätzwert 177,8 kW (σ 1,8) gegen Grenze 171,0 kW; benötigte Entlastung 15,4 kW.
Regelwerk bk6-22-300/netzorientiert; 9 Messwerte; Nachweis #1.

| Steuerbare Ressource | SR-ID | tiefste Grenze | Mindestleistung | installiert | Intensität | von | bis | Dauer |
| H401a | – | 7,6 kW | 7,6 kW | 19,0 kW | 60,2 % | 14.10.2026 18:10 | 14.10.2026 22:45 | 4,58 h |
…
```

- **A measure** is one constraint's episode: every limit on the same asset, node or operator
  instruction, under one regime, whose intervals overlap, is one measure. Its trigger is the
  first limit's reason, with the evidence sequence to reopen it.
- **Addressees** are the controlled resources with their SR-ID, deepest limit, floor, installed
  power, intensity (the share of installed power above the floor that was withheld) and hours.
- **Retention**: each measure states the date it may be erased, two German calendar years after
  its end; the erasure confirmation uses the same date.
- **Präventiv** limits are checked per Netzbereich against Ziff. 10.5: within 24 months of the
  area's first präventiv use and not after 31.12.2028, at most two hours a day. A breach, or an
  addressee missing from the register, is a finding, and the command exits 1.

The document is German Markdown, the same bytes for the same inputs; `--json` gives the same
content for a machine. `--out` never overwrites a file and writes it readable by its owner only,
because it names connections.

## Review a reporting month

```sh
fms sim wallbox-evening --selection downstream --seed 1 --out day
fms publish review --manifest day/reporting-month.json
fms publish review --manifest day/reporting-month.json --json
```

The CLI accepts evidence logs up to 1 GiB and a manifest and register up to 16 MiB each. Use `sources.contributing_commands` in the private JSON to trace reductions to original order sequences and their execution dispositions.

The example has 91 registered regulatory units at peak and 43 reduced at the same time. Review also counts the distinct units controlled at any point. Field 4 uses the maximum registered population under the May guide. Duration counts overlapping restrictions once per area. Intensity weights the unavailable share of the area's registered kW by the elapsed interval. Both are rounded to two decimal places after aggregation. [BDEW format §§2.4–2.6](https://www.bdew.de/media/original_images/2025/02/03/3000-bdew_14a-format_veroffentlichungspflichten.pdf) · [BDEW application guide §§2.4–2.6](https://www.bdew.de/media/documents/1000_Anwendungshilfe_Ver%C3%B6ffentlichungspflicht_14a.pdf)

### Prepare the private inputs

Use the generated `reporting-month.json` and `register.json` as examples. Each manifest covers one DSO, area and Europe/Berlin calendar month. Keep these inputs and the private review in the DSO workspace.

| Version 1 manifest field | Meaning |
|---|---|
| `schema_version`, `dso`, `area`, `month` | Version 1, DSO identity, assigned NeBe-ID and `YYYY-MM`. Export validates the NeBe-ID type and check digit. |
| `origin` | `synthetic`, `shadow` or `field`. Only a qualified field month can reach handoff. |
| `evidence`, `expected_head`, `register` | Paths relative to the workspace and the expected chain head. Retain the head independently during intake. |
| `register_complete`, `coverage` | DSO declaration of complete registration and list of evidence intervals with `from` and `until` timestamps. Cover the full local month, including quiet periods. |
| `plan` | DSO's area measure and completion. For example, `{"measure":"netzausbau","completion":"H2 2027"}` or `{"measure":"keine-massnahme","completion":null}`. An unresolved plan blocks export. |
| `count_policy`, `execution_profile` | Use `bdew-2025-05-registered-peak` for the population. Name the DSO-approved execution profile for field evidence. |
| `executions` | For each original order overlapping the month, record its evidence sequence, unique private reference and disposition under the profile. |

Register one already-grouped regulatory unit per effective interval, with `unit`, `target`, `area`, five-digit `postcode`, `installed_kw`, `from` and `until`. Keep IDs stable across register changes. Start is inclusive, end exclusive. Store postcodes as strings to preserve leading zeros. Link the commissioned control target to its dated units.

A private execution entry takes one of these forms. The executed period must fit within the original order's effective interval. Retries retain their original order. An unaccounted order blocks handoff.

```json
[
  {"command_seq":12,"reference":"receipt-A","outcome":{"status":"executed","from":"2026-04-01T08:00:00+02:00","until":"2026-04-01T09:00:00+02:00"}},
  {"command_seq":15,"reference":"receipt-B","outcome":{"status":"not-executed"}}
]
```

### Export a reconciled field month

The reporting owner checks the values against an independent authorised month and records the result. Configure `FMS_REPORT_APPROVAL_DIR` in the deployment environment. Place it outside the input directory tree, restrict writes to the reporting owner, and give the exporter read access. The host account, environment and directory permissions establish reviewer authority. The CLI verifies the supplied record and digest. Partner receipts and the worksheet require independent review.

Save a reviewer record under a plain filename in that directory. Copy `review_sha256` from the review of the exact inputs.

```json
{"reviewer":"DSO reporting owner","reference_month_check":"internal worksheet reference","review_sha256":"<64-hex review digest>"}
```

```sh
fms publish export --manifest reporting-month.json --approval april.json --out april.csv
```

Success creates a new local file and prints its SHA-256. It contains the eight aggregate fields in BDEW order, with decimal commas and quoted multi-postcode values. A complete quiet month produces just the header. Changes to the evidence, register or manifest require a new review. The reporting owner submits the approved aggregate through the DSO's portal process.

Each limit records `decided_at` from the original engine decision. A retry keeps this time. A development MSB receipt records `issue_checked_at` once the controller reaches the outbound check. The `withheld` stage records the local reason and means zero HTTP requests for that order. The receipt record time and callback transaction identify later observations separately.
