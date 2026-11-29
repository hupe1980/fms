+++
title = "Steuerbarkeitscheck for generation and storage"
description = "Review a synthetic individual plant test from its setpoint, meter readings and actual feed-in retrieval."
weight = 12
+++

## Choose a plant

From a bundled feeder desk, open **Plant reviews**. Search by name, plant ID or type. Each result shows the ID alongside the name so two plants with the same name can be distinguished. Selecting one opens its own instruction, meter readings and retrieval.

| Try this plant | What to look for |
|---|---|
| **Linden solar park** · `PV-17` | Generation. Compare the three recordings of a 60 kW injection instruction. |
| **Hafen battery** · `BESS-04` | Storage. The instruction changes a +20 kW feed-in baseline to −80 kW charging. Compare the settled meter readings of −79.5 and −80.2 kW with the retrieved value. |

Run `just desk` from a checkout, or start directly at a plant with an installed service. Open the printed local address.

```sh
fmsd serve --demo plant-battery --port 0
```

## Read the Linden solar park test

At 10:03 UTC the operator asks Linden solar park to reduce feed-in from a measured 120 kW to 60 kW. The plant acknowledges the instruction three seconds later. The synthetic profile allows two minutes to settle and a tolerance of ±3 kW. Inspect the 10:05 and 10:07 readings at the plant’s point of injection, then the separate request for the 10:07 actual value. Positive kW denotes feed-in for this profile.

![Plant chooser and operator review for the selected installation.](../../images/plant-check.png)

| Open with `fmsd serve --demo` | What the meter establishes | Actual feed-in retrieval |
|---|---|---|
| `plant-response` | 60.5 and 59.8 kW fall inside the requested band. | The reply references the 59.8 kW reading. |
| `plant-no-response` | The plant acknowledges the same instruction. Settled readings of 119.5 and 120.4 kW stay near baseline. | The reply references the 120.4 kW reading. |
| `plant-missing` | The baseline and subsequent recovery are recorded. The interval needed to judge the response has no usable readings. | The request has no recorded reply. |

Choose **Compare demo cases** to switch scenarios in the running desk. The browser’s Back button returns to the previous case. Open the original record identifiers and read the recorded operator determination beside the meter evidence. The three cases use the same plant, instruction, response window and sign convention. Their window and tolerance are assumptions of this synthetic exercise. The applicable operator procedure supplies those values for a field case. [2026 ÜNB guidelines, sections 6.1–6.4](https://www.netztransparenz.de/xspproxy/api/staticfiles/ntp-relaunch/dokumente/systemdienstleistungen/betriebsf%C3%BChrung/leitlinien%20steuerbarkeitscheck/leitlinien_steuerbarkeitscheck_2026.pdf)

## Open a private plant directory

Export both sample records into a fresh directory. With `FMS_REVIEW_TOKEN` set in the environment, start one authenticated desk for the two plants.

```sh
fmsd example plant-response --out linden.json
fmsd example plant-battery --out hafen.json
fmsd serve --plant-check linden.json --plant-check hafen.json --port 0
```

Use `--plant-check FILE...` for up to 128 explicit files. The first file selects the starting plant. When that plant has several attempts the desk opens the plant directory. **Copy case link** shares a plant, attempt and digest with another reviewer who has access to the same service.

For a larger prepared collection, use `fmsd serve --plant-check-dir ./checks --port 0`. The desk opens the searchable plant directory at `/plants`. The service reads regular, top-level `.json` files at startup and skips subdirectories and symbolic links. Each file describes one attempt. The directory accepts up to 10,000 files, 64 attempts per plant and 1 GiB of prepared reviews. Changes take effect on restart.

For an integration, `GET /api/v1/plants?q=storage&offset=0` returns up to 25 plant summaries alongside the catalog size (`total`), filtered count (`matched`) and `next_offset`. Follow that offset with the same query for the next page. Search accepts a plant ID, name, kind or work-order reference. A shared work order can return several plants. Each plant appears once. Several search terms can match its identity and a single attempt’s work-order reference. Read a private plant’s dated attempts with `GET /api/v1/plant-attempts?plant=PV-17`. Open one using `GET /api/v1/plant-check?plant=PV-17&attempt=linden-retest`. A plant-only request for a multi-attempt plant returns HTTP 409. URL-encode IDs. All three endpoints require the credentials for the private workspace.

## Reopen a case independently

`fmsd example plant-response --out linden.json` creates a portable synthetic input and prints its SHA-256. Set `FMS_REVIEW_TOKEN` in the service environment and run `fmsd serve --plant-check linden.json --port 0`. Add `--expect-sha256 DIGEST` to require a digest obtained independently. Sign in as `operator` with the token as password. The startup digest check applies to a single input file.

For an integration, read `GET /api/v1/plant-check` with the same credentials. The response contains the evidence, the SHA-256 of the original bytes, the meter-based finding and the independent retrieval status. The case file contains the recorded reviewer, time and reasoning. The desk opens it read-only.

### Evidence rules for this rehearsal

Each plant recording accepts up to 1 MiB of JSON and 512 signed meter rows. The baseline window can cover up to 15 minutes before dispatch and the call up to 60 minutes. The last baseline reading and at least two settled readings from the commissioned plant meter support the comparison. A partial change, a missing settled reading or an output already in the requested band leaves the physical finding incomplete.

The on-request retrieval must reference a usable reading from the same meter, sampled during this case at or after the request and available by the reply. A measured adjustment and a missing retrieval can therefore coexist. These rules describe the installed synthetic profile. The 2026 guidance allows operators to assess actual-value retrieval according to the solution in use. [ÜNB guidance, sections 5–6](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## Why a grid operator needs this

The first national reporting cycle covered approximately 120,000 generation and storage assets rated at least 100 kW. At that scale a reviewer needs to find cases with missing evidence and reopen the original observations for individual decisions. [Bundesnetzagentur’s summary of the 2025 results](https://www.bundesnetzagentur.de/DE/Fachthemen/ElektrizitaetundGas/Versorgungssicherheit/SteuerbarkeitAnlagen/artikel.html)

## Two decisions an operator needs to distinguish

| Decision | Scope |
|---|---|
| Annual *Steuerbarkeitscheck* | Section 12(2a–b) EnWG covers grid-connected generation and storage rated at least 100 kW, plus assets that a network operator can control remotely at any time. The latter category below 100 kW entered the annual test scope on 1 January 2026. The operator tests power adjustment and retrieval of actual feed-in. DSOs submit results upstream for plausibility checking. |
| First successful *Ansteuerbarkeit* test | Section 9(2) EEG ties equipment-specific transitional obligations to the first successful test through the newly installed intelligent metering and control equipment. It connects that test’s timing to the next applicable annual check. An older test through another channel cannot establish that the new path worked. |

The annual population includes storage and generation beyond EEG installations. Keep its annual review status separate from the first successful test of a particular installation and control path. [§ 12 EnWG](https://www.gesetze-im-internet.de/enwg_2005/__12.html) · [§ 9 EEG](https://www.gesetze-im-internet.de/eeg_2014/__9.html)

A PV site can acknowledge a lower setpoint within seconds. A whole-site meter can also fall because consumption rose. Judging a particular plant’s response requires its commissioned measurement boundary, an identifiable instruction and usable readings in the response window. The operator makes the statutory determination. The installed examples rehearse the individual annual active-power case. Assessment of the first successful test through new equipment requires evidence of that installation and control path. [2026 ÜNB guidelines](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## When the plant needs a retest

SWM Infrastruktur describes repeating a check after controllability is restored or when a plant had no feed-in during the first test. The private desk keeps a dated history for each plant. An optional `work_order` is a plain-text reference supplied by the source system. Staff can use it to find the associated job in their work-order system. [SWM Infrastruktur’s operator guidance](https://www.swm-infrastruktur.de/einspeisung/pflichten-sanktionen/steuerbarkeitscheck)

Set `FMS_REVIEW_TOKEN` in the service environment and start with a fresh directory.

```sh
mkdir linden-checks
fmsd example plant-no-response --out linden-checks/annual.json
fmsd example plant-retest --out linden-checks/retest.json
fmsd serve --plant-check-dir linden-checks --port 0
```

1. Paste **WO-2026-017** into **Find a plant**. Select **PV-17 · Linden solar park** and check the reference on both dated attempts. Selecting a plant opens its full history, including any attempts associated with other work orders.
2. Open the **16 July** annual check. The plant acknowledged the instruction, its settled readings stayed near their prior level and actual feed-in retrieval succeeded.
3. Return to the attempts and open the **23 July** retest. Its settled readings were **60.5 kW** and **59.8 kW** for a **60 kW** setpoint. The retrieval identifies `retest-meter-5` at **59.8 kW**.
4. Copy the July 16 case link and reopen it in a second authenticated browser. It should still show the original no-response finding even though a later attempt succeeded.

![Linden solar park history for WO-2026-017 showing no measured response on 16 July, a measured response on 23 July, and successful feed-in retrieval on both dates.](../../images/plant-attempts.png)

The history shows the newest dispatch first and uses the attempt ID to break timestamp ties. Each attempt uses its own instruction, metering boundary, observations and SHA-256. Keep both input files to retain both attempts across restarts. Reusing an attempt ID on the same plant, or submitting conflicting recordings of the same instruction at the same dispatch time, fails admission. The bundled comparison scenarios illustrate different possible outcomes of a single call. Use the dated retest file for the follow-up rehearsal.

## From one case to an annual return

The desk reviews an individual synthetic case. For an annual return, use the reporting year’s ÜNB guidance and survey form. They specify the asset population, exclusions and evidence required for individual or group tests. A group reading can establish a group response while leaving an individual plant’s response unknown. [ÜNB guidance and survey form](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)
