+++
title = "Steuerbarkeitscheck for generation and storage"
description = "Review a synthetic Steuerbarkeitscheck: a plant's setpoint, its meter readings and the actual feed-in retrieval, with dated retests per plant."
weight = 15

[extra]
seo_title = "Steuerbarkeitscheck: review plant setpoints and retests"
group = "operate"
+++

Under § 12 EnWG a grid operator tests every year whether generation and storage plants follow a
setpoint and report their actual feed-in. The desk reviews one such test from the original
records: the instruction, the plant meter's readings and the separate retrieval of the actual value.

## Choose a plant

From a bundled feeder desk, open **Plant reviews** and search by name, plant ID or type. Each
result shows the ID next to the name, so two plants with the same name stay apart. Selecting one
opens its instruction, meter readings and retrieval.

| Try this plant | What to look for |
|---|---|
| **Linden solar park** · `PV-17` | Generation. Compare the three recordings of a 60 kW feed-in instruction. |
| **Hafen battery** · `BESS-04` | Storage. The instruction changes a +20 kW feed-in baseline to −80 kW charging. Compare the settled readings of −79.5 and −80.2 kW with the retrieved value. |

Run `just desk` from a checkout, or start directly at a plant with an installed service and open
the printed local address:

```sh
fmsd serve --demo plant-battery --port 0
```

## Read the Linden solar park test

At 12:03 (Berlin time, as the desk shows it) the operator asks Linden solar park to reduce feed-in from a measured 120 kW to
60 kW. The plant acknowledges three seconds later. The synthetic profile allows two minutes to
settle and a tolerance of ±3 kW. Inspect the 12:05 and 12:07 readings at the plant's point of
injection, then the separate request for the 12:07 actual value. Positive kW is feed-in.

![The list of plants beside the operator review for the selected installation.](../../images/plant-check.png)

| Open with `fmsd serve --demo` | What the meter establishes | Actual feed-in retrieval |
|---|---|---|
| `plant-response` | 60.5 and 59.8 kW fall inside the requested band. | The reply references the 59.8 kW reading. |
| `plant-no-response` | The plant acknowledges the same instruction. Settled readings of 119.5 and 120.4 kW stay near baseline. | The reply references the 120.4 kW reading. |
| `plant-missing` | Baseline and recovery are recorded, but the interval that decides the response has no usable readings. | The request has no recorded reply. |

**Compare demo cases** switches scenarios in the running desk; the browser's Back button returns
to the previous case. Each case shows the original record identifiers and the recorded operator
determination beside the meter evidence. All three use the same plant, instruction, response
window and sign convention. The window and tolerance are assumptions of this synthetic exercise;
for a field case the applicable operator procedure supplies them.
[2026 ÜNB guidelines, sections 6.1–6.4](https://www.netztransparenz.de/xspproxy/api/staticfiles/ntp-relaunch/dokumente/systemdienstleistungen/betriebsf%C3%BChrung/leitlinien%20steuerbarkeitscheck/leitlinien_steuerbarkeitscheck_2026.pdf)

## Open a private plant directory

Export both sample records into a fresh directory and, with `FMS_REVIEW_TOKEN` set, start one
authenticated desk for the two plants:

```sh
fmsd example plant-response --out linden.json
fmsd example plant-battery --out hafen.json
fmsd serve --plant-check linden.json --plant-check hafen.json --port 0
```

`--plant-check FILE...` takes up to 128 files, one attempt each. The first file selects the
starting plant; if that plant has several attempts, the desk opens the plant directory.
**Copy case link** shares a plant, attempt and digest with another reviewer on the same service.

For a larger collection, use `fmsd serve --plant-check-dir ./checks --port 0`. The desk opens the
searchable plant directory at `/plants`. The service reads the regular top-level `.json` files at
startup, one attempt per file, and skips subdirectories and symbolic links. Limits: 10,000 files,
64 attempts per plant, 1 GiB of prepared reviews. Changes take effect on restart.

For an integration, all with the private workspace's credentials:

- `GET /api/v1/plants?q=storage&offset=0` returns up to 25 plant summaries with the catalogue
  size (`total`), the filtered count (`matched`) and `next_offset`; repeat the query with that
  offset for the next page. Search matches plant ID, name, kind or work-order reference. Each
  plant appears once, even when a shared work order matches several of its attempts.
- `GET /api/v1/plant-attempts?plant=PV-17` lists a plant's dated attempts.
- `GET /api/v1/plant-check?plant=PV-17&attempt=linden-retest` opens one attempt. Without
  `attempt`, a plant with several attempts returns HTTP 409.

URL-encode IDs.

## Reopen a case independently

`fmsd example plant-response --out linden.json` writes a portable synthetic input and prints its
SHA-256. With `FMS_REVIEW_TOKEN` set, run `fmsd serve --plant-check linden.json --port 0`; add
`--expect-sha256 DIGEST` to require a digest you obtained independently (one input file only).
Sign in as `operator` with the token as password.

`GET /api/v1/plant-check`, with the same credentials, returns the evidence, the SHA-256 of the
original bytes, the meter-based finding and the independent retrieval status. The case file
holds the recorded reviewer, time and reasoning; the desk opens it read-only.

### Evidence rules for this rehearsal

Each recording accepts up to 1 MiB of JSON and 512 signed meter rows. The baseline window covers
at most 15 minutes before dispatch, the test at most 60 minutes. The last baseline reading and at
least two settled readings from the commissioned plant meter carry the comparison. A partial
change, a missing settled reading or an output already in the requested band leaves the physical
finding incomplete.

The retrieval must reference a usable reading from the same meter, sampled during this case at or
after the request and available by the reply. A measured adjustment and a missing retrieval can
therefore coexist. These rules describe the installed synthetic profile; the 2026 guidance lets
operators assess the actual-value retrieval according to the solution in use.
[ÜNB guidance, sections 5–6](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## Why a grid operator needs this

The first national reporting cycle covered about 120,000 generation and storage plants rated at
least 100 kW. At that scale a reviewer must find the cases with missing evidence and reopen the
original observations for each individual decision.
[Bundesnetzagentur's summary of the 2025 results](https://www.bundesnetzagentur.de/DE/Fachthemen/ElektrizitaetundGas/Versorgungssicherheit/SteuerbarkeitAnlagen/artikel.html)

## Two decisions an operator needs to distinguish

| Decision | Scope |
|---|---|
| Annual *Steuerbarkeitscheck* | § 12(2a–b) EnWG covers grid-connected generation and storage rated at least 100 kW, and, from 1 January 2026, assets below 100 kW that a network operator can control remotely at any time. The operator tests power adjustment and retrieval of actual feed-in. DSOs submit results upstream for plausibility checking. |
| First successful *Ansteuerbarkeit* test | § 9(2) EEG ties equipment-specific transitional obligations to the first successful test through the newly installed intelligent metering and control equipment, and links its timing to the next annual check. An older test through another channel cannot show that the new path works. |

The annual population includes storage and generation beyond EEG plants. Keep a plant's annual
review status separate from the first successful test of a particular installation and control
path. [§ 12 EnWG](https://www.gesetze-im-internet.de/enwg_2005/__12.html) · [§ 9 EEG](https://www.gesetze-im-internet.de/eeg_2014/__9.html)

A PV site can acknowledge a lower setpoint within seconds, and a whole-site meter can also fall
because consumption rose. Judging a plant's response therefore needs its commissioned
measurement boundary, an identifiable instruction and usable readings in the response window.
The operator makes the statutory determination. The bundled examples rehearse the individual
annual active-power case; the first successful test through new equipment needs evidence of that
installation and control path.
[2026 ÜNB guidelines](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## When the plant needs a retest

SWM Infrastruktur repeats a check after controllability is restored, or when a plant had no
feed-in during the first test. The private desk keeps a dated history per plant. An optional
`work_order` is a plain-text reference from the source system that staff use to find the job in
their work-order system.
[SWM Infrastruktur's operator guidance](https://www.swm-infrastruktur.de/einspeisung/pflichten-sanktionen/steuerbarkeitscheck)

With `FMS_REVIEW_TOKEN` set, start with a fresh directory:

```sh
mkdir linden-checks
fmsd example plant-no-response --out linden-checks/annual.json
fmsd example plant-retest --out linden-checks/retest.json
fmsd serve --plant-check-dir linden-checks --port 0
```

1. Paste **WO-2026-017** into **Find a plant**. Select **PV-17 · Linden solar park** and check the
   reference on both dated attempts. A plant opens with its full history, including attempts
   under other work orders.
2. Open the **16 July** annual check. The plant acknowledged the instruction, its settled
   readings stayed near their prior level, and the actual feed-in retrieval succeeded.
3. Return to the attempts and open the **23 July** retest. Its settled readings were **60.5 kW**
   and **59.8 kW** for a **60 kW** setpoint. The retrieval names `retest-meter-5` at **59.8 kW**.
4. Copy the 16 July case link and open it in a second authenticated browser. It still shows the
   original no-response finding, although a later attempt succeeded.

![Linden solar park history for WO-2026-017 showing no measured response on 16 July, a measured response on 23 July, and successful feed-in retrieval on both dates.](../../images/plant-attempts.png)

The history lists the newest dispatch first; the attempt ID breaks timestamp ties. Each attempt
has its own instruction, metering boundary, observations and SHA-256. Keep both input files to
keep both attempts across restarts. Reusing an attempt ID on the same plant, or two conflicting
recordings of the same instruction at the same dispatch time, is refused at startup. The
**Compare demo cases** scenarios are alternative outcomes of one call, not a history; use the
dated retest file to rehearse a follow-up.

## From one case to an annual return

The desk reviews one synthetic case. For an annual return, use the reporting year's ÜNB guidance
and survey form: they set the plant population, the exclusions and the evidence for individual or
group tests. A group reading can show a group response and still leave an individual plant's
response unknown.
[ÜNB guidance and survey form](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)
