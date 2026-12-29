+++
title = "Ask the flexibility market"
description = "Turn a day-ahead congestion forecast into a UFTP flexibility request, order the cheapest aggregator offers and settle what was delivered."
weight = 17

[extra]
seo_title = "Congestion requests to aggregators over UFTP"
group = "operate"
+++

§ 14a control limits devices when the grid is already overloaded. A day ahead, the grid operator can ask aggregators for flexibility first: name the quarter hours (ISPs) in which an asset will be congested, order offers from the cheapest up until the need is covered, and settle what was delivered. FMS computes each step deterministically: the same forecast and offers give the same request and orders, and no agent decides. It writes the Open Utility Stack's `flex-request@1`, `flex-order@1` and `flex-settlement@1` documents as CloudEvents, each naming the person who ran the command. Your UFTP gateway signs and sends them; FMS sends nothing. Such procurement falls under § 14c EnWG, whose duty is suspended until the Bundesnetzagentur first approves or sets specifications (§ 118 Abs. 28). Aggregators deliver their offers and prognoses to [`fmsd market`](#run-the-market-service), which keeps them in an inbox the planner orders from.

```text
planner ── flex request ──▶ your UFTP gateway ──▶ aggregators
                                                     │ signed flex-offer@1, flex-prognosis@1
planner ◀── flex order --inbox ◀── inbox.jsonl ◀── fmsd market
```

## Try the Elm transformer

Run these commands with the installed service in a fresh directory. The baseline feeder's 18 kW transformer feeds premises H1, forecast at 16 ± 2 kW from 17:00 to 19:00 on 1 December. Every command that writes an event records who ran it in the events' `authid` (`--actor`, or `FMS_ACTOR`):

```sh
export FMS_ACTOR=jana.schulz
fmsd example baseline --out feeder.json
fmsd example flex-forecast --out forecast.json
fmsd flex request feeder.json --forecast forecast.json --expiration 2026-11-30T12:00:00Z --at 2026-11-30T08:00:00Z
```

The report's `congested` list names the congested span and why:

```json
{"start": 69, "duration": 8, "expected_kw": 16.0, "sigma_kw": 2.0, "limit_kw": 16.2, "excess_kw": 3.09}
```

FMS plans with the one-sided 95 % band, expected flow + 1.645 σ: 16 + 1.645 × 2 = 19.29 kW exceeds the limit of 16.2 kW by 3.09 kW. The limit is where § 14a control would act: 90 % of the 18 kW rating under the current rule set. The report's `request` field holds the `de.fms.flex.request.sent` event. Its request marks ISPs 69–76 `requested` with the band −16.2 kW to −3.09 kW (at least 3.09 kW less consumption) and the rest of the day `available` within ±16.2 kW.

The aggregator answers with two options: heat pumps, −1 kW for 3.00 EUR, and wallboxes, −2.2 kW for 10.00 EUR. Order from it:

```sh
fmsd example flex-offer --out offer.json
fmsd flex order feeder.json --forecast forecast.json --expiration 2026-11-30T12:00:00Z --at 2026-11-30T11:00:00Z --offer offer.json > orders.json
```

In production the offers come from the [inbox](#run-the-market-service) instead: `--inbox inbox.jsonl` considers every offer in it, and the output is the same byte for byte. The heat pumps cost less per watt-ISP and are ordered in full. The wallboxes cover the remaining 2,090 W at activation factor 0.95, which is 2,090 W. `orders.json` holds one `de.fms.flex.order.sent` event for each, caused by the offer, with `shortfall: []`. Each order carries the option's power and price unscaled, as on the UFTP wire; the factor applies once, at settlement.

After the day, settle the heat-pump order against the metered power and the aggregator's D-Prognosis, a `flex-prognosis@1` event. Pass every one received:

```sh
fmsd example flex-prognosis --out prognosis.json
fmsd example flex-actual --out actual.json
jq '.orders[0]' orders.json > order.json
fmsd flex settle --order order.json --prognosis prognosis.json --actual actual.json
```

ISP 71 measured 15.1 kW against a 16 kW prognosis, so it delivered −900 of the ordered −1000 W, a 100 W deficiency. The `de.fms.flex.settlement.sent` event carries the UFTP § 2.6 settlement with its `settlement_digest`. `--penalty` sets the contract's penalty for a deficiency (default `0.00`).

## The forecast

The forecast comes from your forecasting service; FMS does not forecast. One file names one congestion point and the asset it stands for (the transformer or a line), the day and its time zone, the ISP length and the UFTP domains of the request. Per ISP it gives each premises' expected kW and its standard deviation:

```json
{
  "schema_version": 1,
  "congestion_point": "ea1.2026-11.dso.example:cp-elm",
  "asset": "T1",
  "date": "2026-12-01", "zone": "Europe/Berlin", "isp_duration": "PT15M",
  "sender": "dso.example", "recipient": "agr.example",
  "isps": [{"isp": 69, "demand": {"H1": {"kw": 16.0, "sigma": 2.0}}}]
}
```

The asset's flow comes from the same branch-flow model the estimator uses, losses included. Its spread is the root sum of squares of the downstream premises' spreads. What moves every home at once, such as the weather, does not average out: name that part as `"shared"` beside `sigma`, and it adds up in full. A negative value is feed-in; a feed-in band below −limit is congestion too, and the request then asks for more consumption. FMS refuses a premises or asset the export does not hold, an ISP outside the day, a negative spread and a value that is not finite.

## How offers are chosen

| Rule | Why |
|---|---|
| Only offers answering this request count: its message id, congestion point and day, from the aggregator it went to, in `--currency` (default `EUR`), not expired | An offer for something else is listed under `skipped` with the reason |
| Cheapest price per watt-ISP first; ties by offer id, then option | Compares options of different size; the order is reproducible |
| The smallest activation factor, in hundredths, that covers what is still needed, and at least the option's minimum | Rounding up overshoots by at most 1 % of an option rather than leave a need uncovered |
| An option that pushes power the wrong way in a congested ISP is not ordered | It would worsen what it is paid to relieve |
| What no option covers is listed under `shortfall` per ISP | § 14a control still covers it, and the planner sees that it will |

Pass `--at` for byte-identical output; message ids and order references are UUIDv5 over the inputs. Without `--at` the current time stamps the documents, and the ids stay the same.

## Which prognosis settles an order

| Order baseline | Prognosis used |
|---|---|
| `d_prognosis` names one | that one |
| method `dprognosis@1` | the highest `revision` whose event `time` is before the order's |
| any other method | none: refused rather than settled against the wrong baseline |

Only prognoses for the order's congestion point, day and ISP length, from the aggregator the order went to, count. Two different documents for the same choice are refused. stderr names the prognosis used. `--inbox inbox.jsonl` counts every prognosis in the inbox as received. For the lab, `--d-prognosis FILE` takes the order's ISPs as `{"start", "watts"}` instead.

## Run the market service

`fmsd market` is the one listener for your market partners, TLS 1.3 only. Aggregators deliver their signed offers and prognoses to `POST /api/v1/events`; providers read the register of providers and units, `flex-register@1`, from `GET /api/v1/flex/register`.

```sh
export FMS_WHSEC_AGR="whsec_$(openssl rand -base64 32)"   # share it with the aggregator once
fmsd market --register register.json --parties parties.json --tls-dir tls \
  --listen 0.0.0.0:8443 --inbox inbox.jsonl --ops-listen 0.0.0.0:9464
```

Without `--inbox`, `POST /api/v1/events` is not served. `--ops-listen` serves `/livez`, `/readyz` and `/metrics`. `parties.json` names who may do what. A provider id must be in the register; `operator` is you.

```json
{"parties": [
  {"id": "9912345000007", "certificates": ["3b1f…", "c07e…"], "webhook_secret_env": "FMS_WHSEC_AGR"},
  {"id": "operator", "certificates": ["a90c…"]}
]}
```

| Key | Meaning |
|---|---|
| `certificates` | SHA-256 of the DER of each client certificate you issued to the party. List two while you rotate one. |
| `webhook_secret_env` | The environment variable holding the provider's Standard Webhooks secrets: one to four `whsec_` keys separated by spaces, so a rotation lists the new and the old. The file never holds a secret. |

`tls/` holds the issuer of the client certificates (`ca.pem`) and the service's certificate chain (`cert.pem`) and key (`key.pem`). Key exchange prefers the post-quantum hybrid X25519MLKEM768 and falls back to X25519 for a peer without it. `fmsd market` refuses to start on a party the register does not list, a party listed twice, a fingerprint pinned twice, a secret variable that is unset or malformed, or a provider with a secret but no `--inbox`. To revoke a party, remove it and restart.

### Deliveries

Point the aggregator's webhook at `https://<your host>:8443/api/v1/events` with the shared secret. With flexpool that is one entry each in `flex.markets` and `flex.market_secrets`, keyed by your UFTP domain. Each delivery is one structured CloudEvent of at most 1 MiB, signed within 300 s of the service's clock.

| Delivery | Answer |
|---|---|
| A new `flex-offer@1` or `flex-prognosis@1` from the signing provider's UFTP domain | `202 {"outcome": "accepted", "kept": true}`, written to disk before the answer |
| The same event again | `200 {"outcome": "duplicate", "kept": true}` |
| Another event under the same `source` and `id` | `409`; the first stays |
| Any other `dataschema`, such as an erasure confirmation | `202 {"outcome": "ignored", "kept": false}`, so a sender that fans out its events stops retrying |
| Unsigned, a wrong secret, or a timestamp more than 300 s off | `401` |
| Not `application/cloudevents+json` (or `application/json`); more than 1 MiB | `415`; `413` |
| A document that does not read as its profile, breaks UFTP's rules, has an unknown classification, or names another sender's UFTP domain | `422` |
| The inbox cannot be written | `503`; deliver again |

Errors are [problem documents](@/docs/problems.md) naming the cause; none names a secret. The provider whose secret verifies is the sender: it cannot deliver an offer in another provider's name. An arriving event never triggers an order; ordering stays the planner's command.

The inbox is one append-only JSON Lines file, `{"received", "sender", "event"}` per line, and the key of an event is (sender, `source`, `id`). One `fmsd market` holds it at a time. If the host stops in the middle of a write, the next start names the cut-short line; remove it and the sender delivers again.

### The register

A provider sees its own entry and units, the operator all of it. Without a client certificate the answer is 401, with one you issued but did not pin 403, and a certificate from another issuer fails the handshake. The register is personal data and is served with `Cache-Control: no-store`. A register with duplicate ids, a unit of an unlisted provider or a qualification that ends before it starts is refused at start.

## How the documents map

Requests, orders and settlements are UFTP 3.1 messages mapped onto the Open Utility Stack's `flex-request@1`, `flex-order@1` and `flex-settlement@1`. An offer arrives as `flex-offer@1` and becomes a UFTP FlexOffer that has passed UFTP's rules; a D-Prognosis arrives as `flex-prognosis@1` covering the day from ISP 1 without a gap. `market.conversation_id` names the conversation an answer belongs to. Profiles are read leniently: a field a newer minor version adds is skipped, neither refused nor kept. The mapping refuses what a profile cannot express rather than guess: a request ISP without a disposition, a baseline named twice, a `BaselineReference` that is not a method id such as `mbma@1`, a power beyond ±2^53 W, an ISP outside 1–1500, a price whose `scale` does not match its digits. A settlement's `power_deficiency` is a magnitude. Every event names its profile URN as `dataschema`; a request is classified `internal`, an order or settlement `confidential`, and the request, its orders and their settlements share one W3C trace (`traceparent`).
