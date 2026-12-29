+++
title = "Evidence"
description = "Verify the hash-chained evidence log, explain one connection's limits, document each measure for BK6-22-300 and review a reporting month."
weight = 16

[extra]
seo_title = "Evidence log and measure documentation for § 14a EnWG"
group = "operate"
+++

Every limit FMS sets must be justifiable afterwards: to the customer, to the regulator and in the
monthly publication. All of that is derived from one append-only, hash-chained evidence log.

## The log

Every output of the engine is a record: commands (relieve, renew, restore), releases, alarms,
refused measurements, state transitions, ignored acknowledgements and dispatch receipts. Each
record carries its sequence number, its time, the SHA-256 of the record before it, and its own
hash.

```console
$ fms verify evidence.jsonl
✓ 1274 records, chain intact
  head       70f414fc7db6b2ba6b657a5a382de951332880c649d629a268da3ecafcef7b9d
  tree head  1274:31b06253ffb9ef5c1dcaa6e884e7b978a351e743fd73d2d8a4362d3b25a79609
$ fms verify evidence.jsonl --expect-head 9f3a…
✗ the anchored head is not in this log — records were removed from its end, or it is another log
```

Verification reports the first broken link. A chain proves its prefix, not its end: to detect a
truncated or replaced log, keep its head hash somewhere else and pass it to `--expect-head`.

Each limit records `decided_at`, the time of the original engine decision; a retry keeps it.
A dispatch receipt records when the outbound check ran; a `withheld` stage means no HTTP request
was sent for that order, with the local reason.

For voltage-driven reductions, `reason.voltage_node` names the node selected at decision time.
The estimate and its threshold are in per unit; the recipient's ceiling and floor are active
power in kW. A log recorded without this field must be kept with its original head: replaying
its inputs with a newer engine can produce enriched records and a different head.
[Voltage example](@/docs/telemetry.md#locate-a-voltage-drop)

Read `reason.needed` in the constraint's unit: kW for thermal relief, the required change in
per-unit voltage for voltage relief. If all eligible reductions still leave a node below its
hard voltage floor, a `voltage-shortfall` alarm records the remaining gap as `missing_pu`.

An alarm about the grid or a measurement has a second one that ends it, such as `feed-in` and
`feed-in-cleared`, so the log also tells how long it lasted. `voltage-band` carries the estimate, node
and phase behind it; it comes from the busbar reading and no limit refers to it. `limit-not-kept`
names the connection, the limit and the reading above it, and `limit-kept` ends it.

## Prove one record

A customer asking about their limit, or the regulator asking about one measure, needs that one
record, not the log: the log names every other connection. Over the same lines, unchanged, FMS
keeps an [RFC 9162](https://www.rfc-editor.org/rfc/rfc9162#section-2.1) Merkle tree, the one
Certificate Transparency uses. `fms verify` prints its **tree head**, `SIZE:ROOT`. Publish or
anchor that the way you keep the head.

```console
$ fms prove evidence.jsonl --record 1 > limit.json
$ fms check-proof limit.json --head 1274:31b06253…
✓ record 1 is in the log of 1274 records with root 31b06253…
  command 2026-01-15T17:00:00Z  connection=H405c  floor=10.5  limit=10.5  regime=netzorientiert  valid_until=2026-01-15T18:00:00Z
```

The proof holds the record's line and about log₂(n) hashes, eleven for this log. The recipient
needs no other record and no FMS installation beyond `fms check-proof`. It checks against the head
they got from you through another channel. A changed line, another record or another head fails
with exit 1.

To show that the log only grew since an anchored head, without handing over the log:

```console
$ fms prove evidence.jsonl --extends 100 > grew.json
$ fms check-proof grew.json --old 100:ea88… --head 1274:31b06253…
✓ the log of 1274 records extends the anchored first 100: none of them changed
$ fms verify evidence.jsonl --anchor 100:ea88…
✓ extends the anchored tree head; 1174 records after it are not covered by the anchor
```

**Disclosure.** A proof discloses no other record, but the proven record is shown whole. A limit's
`reason.inputs` names the meters behind the decision, connection IDs of neighbours included. Pass
on a limit's proof as you would pass on the record itself.

### Sign the tree head

A tree head alone is anchored however you choose: a dated letter, a ticket, a registered email.
A signed checkpoint carries its own proof of origin. It is a
[C2SP checkpoint](https://c2sp.org/tlog-checkpoint), the format of Go's checksum database and
Sigstore, signed through [factlog](https://crates.io/crates/factlog) with ML-DSA-44, which stands
against quantum computers, and with Ed25519:

```console
$ fms keygen --out evidence.key --origin fms.example-dso.de/evidence
✓ signing key   evidence.key  secret; keep it off the log's backups
✓ verifier key  evidence.key.vkey  ML-DSA-44; publish it
  For a verifier that cannot check ML-DSA-44 yet, the Ed25519 key of the same log:
  fms.example-dso.de/evidence+9ac752d9+AbVclUtc…
$ fms checkpoint evidence.jsonl --origin fms.example-dso.de/evidence --key evidence.key --state checkpoints/ > checkpoint.note
✓ signed 1274 records as fms.example-dso.de/evidence (new publisher state)
$ fms prove evidence.jsonl --record 1 --checkpoint checkpoint.note --log-key evidence.key.vkey > limit.proof
$ fms check-proof limit.proof --log-key evidence.key.vkey
✓ record 1 is in fms.example-dso.de/evidence's log of 1274 records, as signed
```

Publish the verifier key once, on your website or in the customer contract. The
recipient needs nothing else. The proof is a standard
[C2SP detached proof](https://c2sp.org/tlog-proof) with the checkpoint inside it.

- **Rollback.** The state directory remembers the last checkpoint. A log that is shorter than it,
  or differs in its first records, is not signed again. Keep the directory and the key off the
  log's backups, so restoring an old log does not restore the memory of it.
- **Witnesses.** Independent [witnesses](https://c2sp.org/tlog-cosignature) cosign a checkpoint
  only if it extends the last one they saw, so two different logs under one key are caught.
  `--witnesses FILE` (one verifier key a line, with `--quorum N`) makes `check-proof` require their
  cosignatures.

## Documentation for one connection

```console
$ fms explain evidence.jsonl H101c
H101c — 5 reductions

  15.01. 18:00–21:05  ≤ 4.200 kW  floor 4.200 kW  relieve · netzorientiert  on T1 · 30 measurements  acknowledged 18:05:00
  15.01. 21:05–21:35  ≤ 7.600 kW  floor 4.200 kW  restore · netzorientiert  on T1 · 30 measurements  acknowledged 21:10:00
  …
```

For each reduction it shows:

- when it started and ended;
- the limit and the floor it respected;
- why, and under which regime;
- the measurements behind it;
- when the Steuerbox acknowledged it. In the simulator that is the simulated Steuerbox; in the
  field, the grid operator must establish what the partner's response attests.

Nothing about other connections appears.

If a capture ends at the instant of a limit, `fms explain` still shows the original command,
ceiling, floor and constraint location, but the log establishes no duration for it. To try it:

```sh
fmsd example voltage-drop --out west.json
fmsd replay-input west.json --evidence west.jsonl
fms explain west.jsonl ems-west
```

## Document each measure

BK6-22-300 Anlage 1 Ziff. 7.1 asks the grid operator to document every measure: what triggered
it, whom it addressed and how deeply, and to keep that for two years after it ended (Ziff. 7.3).
`fms publish document` writes that documentation for one reporting month, from the same
manifest, evidence log and register as the [review](#review-a-reporting-month):

```sh
fms sim wallbox-evening --selection downstream --seed 1 --out day
fms publish document --manifest day/reporting-month.json --out day/measures.md
```

```text
### M001 · 14.10.2026 18:10 – 14.10.2026 22:55 · netzorientiert · Auslastung von L4-01

Anlass: Schätzwert 177,8 kW (σ 1,8) gegen Grenze 171,0 kW; benötigte Entlastung 15,4 kW.
Regelwerk bk6-22-300/netzorientiert/2026-12; 9 Messwerte; Nachweis #1.

| Steuerbare Ressource | SR-ID | tiefste Grenze | Mindestleistung | installiert | Intensität | von | bis | Dauer | Ausgang |
| H401a | – | 7,6 kW | 7,6 kW | 19,0 kW | 60,2 % | 14.10.2026 18:10 | 14.10.2026 22:55 | 4,75 h | bestätigt |
…
```

- **A measure** is one constraint's episode: every limit on the same asset, node or operator
  instruction, under one regime, whose intervals overlap, is one measure. Its trigger is the
  first limit's reason, with the evidence sequence number to reopen it.
- **Addressees** are the controlled resources with their SR-ID, deepest limit, floor, installed
  power, intensity (the share of installed power above the floor that was withheld), hours and outcome.
- **Outcome.** What counts is the instruction, as Ziff. 8.4 asks for the power "zur Kürzung
  angewiesen":

  | Outcome | Meaning | Hours and intensity |
  |---|---|---|
  | bestätigt | accepted by the receiver | counted |
  | ohne Antwort | sent, nothing heard yet | counted |
  | ungeklärt | the receiver may have acted | counted |
  | abgelehnt | refused; the earlier limit went on | listed, not counted |

  An order withheld before it left instructed nobody and does not appear.
- **Retention**: each measure states the last day it must be kept: the Berlin date of its end,
  two years on. Erasure uses the same date.
- **Präventiv** limits are checked per Netzbereich against Ziff. 10.5: within 24 months of the
  area's first präventiv use, not after 31.12.2028, at most two hours a day. A breach, or an
  addressee missing from the register, is a finding, and the command exits 1.

The document is German Markdown, byte-identical for the same inputs; `--json` gives the same
content for a machine. `--out` never overwrites an existing file. The document names
connections: store it like the evidence log.

## Review a reporting month

```sh
fms sim wallbox-evening --selection downstream --seed 1 --out day
fms publish review --manifest day/reporting-month.json
fms publish review --manifest day/reporting-month.json --json
```

The review lists the eight BDEW fields with their sources, what still blocks export, and a review
SHA-256. The CLI reads evidence logs up to 1 GiB and a manifest and register up to 16 MiB each.
In the private JSON, `sources.contributing_commands` traces reductions to the original orders and
their execution dispositions.

The example has 91 registered units at peak and 43 reduced at the same time; the review also
counts the distinct units controlled at any point. The SteuVE count uses the maximum registered
population, as the BDEW application guide of May 2025 asks. Duration counts overlapping
restrictions once per area. Intensity weights the withheld share of the area's registered kW by
the elapsed interval. Both are rounded to two decimal places after aggregation.
[BDEW format §§2.4–2.6](https://www.bdew.de/media/original_images/2025/02/03/3000-bdew_14a-format_veroffentlichungspflichten.pdf) ·
[BDEW application guide §§2.4–2.6](https://www.bdew.de/media/documents/1000_Anwendungshilfe_Ver%C3%B6ffentlichungspflicht_14a.pdf)

### Prepare the private inputs

Use the generated `reporting-month.json` and `register.json` as templates. Each manifest covers
one grid operator, one area and one Europe/Berlin calendar month. Keep these inputs and the
private review in the grid operator's workspace.

| Version 1 manifest field | Meaning |
|---|---|
| `schema_version`, `dso`, `area`, `month` | `1`, the grid operator's identity, the assigned NeBe-ID and `YYYY-MM`. Export checks the NeBe-ID type and check digit. |
| `origin` | `synthetic`, `shadow` or `field`. Only a field month can be exported. |
| `evidence`, `expected_head`, `register` | Paths relative to the workspace, and the expected chain head. Keep the head independently from intake on. |
| `register_complete`, `coverage` | The grid operator's declaration that registration is complete, and the evidence intervals with `from` and `until`. Cover the full local month, quiet periods included. |
| `plan` | The area's measure and completion, e.g. `{"measure":"netzausbau","completion":"H2 2027"}` or `{"measure":"keine-massnahme","completion":null}`. A missing plan blocks export. |
| `count_policy`, `execution_profile` | `bdew-2025-05-registered-peak` for the population. For field evidence, name the approved execution profile (not `issued-preview`). |
| `executions` | For each original order overlapping the month: its evidence sequence, a unique private reference and its disposition under the profile. |

The register holds one regulatory unit per effective interval, with `unit`, `target`, `area`,
five-digit `postcode`, `installed_kw`, `from` and `until`. Keep IDs stable across register
changes. Start is inclusive, end exclusive. Store postcodes as strings to keep leading zeros. Link
each commissioned control target to its dated units.

An execution entry takes one of these forms. The executed period must lie within the original
order's interval; retries keep their original order. An order without an entry blocks export.

```json
[
  {"command_seq":12,"reference":"receipt-A","outcome":{"status":"executed","from":"2026-04-01T08:00:00+02:00","until":"2026-04-01T09:00:00+02:00"}},
  {"command_seq":15,"reference":"receipt-B","outcome":{"status":"not-executed"}}
]
```

### Export a reconciled field month

The reporting owner checks the values against an independent reference for the month and records
the result. Set `FMS_REPORT_APPROVAL_DIR` in the deployment environment, outside the input
directory tree, writable only by the reporting owner and readable by the exporter; the CLI
refuses a group- or world-writable directory or file. The host account and directory permissions
establish who may approve; the CLI checks the record and its digest. Partner receipts and the
worksheet need their own review.

Save a reviewer record under a plain filename in that directory, with `review_sha256` copied from
the review of exactly these inputs:

```json
{"reviewer":"DSO reporting owner","reference_month_check":"internal worksheet reference","review_sha256":"<64-hex review digest>"}
```

```sh
fms publish export --manifest reporting-month.json --approval april.json --out april.csv
```

Success creates a new local file and prints its SHA-256. It holds the eight aggregate fields in
BDEW order, with decimal commas and quoted multi-postcode values; a complete quiet month gives
just the header. Any change to the evidence, register or manifest needs a new review. The
reporting owner submits the approved aggregate through the grid operator's portal process.
