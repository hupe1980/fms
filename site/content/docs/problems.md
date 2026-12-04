+++
title = "Problems"
description = "What each problem document from fmsd market means and what to do about it."
weight = 18
+++

`fmsd market` answers an error with an [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) problem document, `application/problem+json`. Its `type` links to a section below; its `detail` names the field or header at fault and never a secret.

```json
{"type": "https://hupe1980.github.io/fms/docs/problems/#unauthenticated", "title": "Not authenticated", "status": 401,
 "detail": "webhook-timestamp is 412 s from fms's clock; at most 300 s are accepted"}
```

## unauthenticated

**401.** The delivery has no `webhook-id`, `webhook-timestamp` or `webhook-signature`, its timestamp is more than 300 s from fms's clock, or no provider's secret verifies the signature over `id.timestamp.body`. Check that the sender signs the exact bytes it sends, that its clock is synchronised, and that the grid operator holds the secret you were given. Nothing was stored; deliver again once fixed.

## invalid-event

**422.** The signature verified, but fms will not keep the event: it is not one JSON object or a CloudEvent 1.0, it has no `source`, `time` or `dataclassification`, its classification is unknown, its `data` does not read as `flex-offer@1` or `flex-prognosis@1` or breaks UFTP's rules, or its `data.market.sender` is not the UFTP domain the register gives you. `detail` names the field. Fix the event; delivering the same bytes again gives the same answer.

## conflict

**409.** You delivered another event earlier under the same `source` and `id`. fms keeps the first: an offer the planner may already rely on does not change under it. Send a changed offer as a new event with a new `id`.

## too-large

**413.** The body is over 1 MiB. An offer or prognosis for one congestion point and day is a few kilobytes.

## unsupported-media-type

**415.** Send one structured CloudEvent as `application/cloudevents+json` (or `application/json`). Batched and binary-mode CloudEvents are not accepted.

## inbox-unavailable

**503.** fms could not write the event to its inbox, typically because the disk is full. Nothing was kept; deliver again. The grid operator sees `fms_market_deliveries_total{outcome="unavailable"}` and the cause on stderr.

## certificate-required

**401.** `GET /api/v1/flex/register` was called without a client certificate. Present the certificate the grid operator issued to you.

## certificate-not-pinned

**403.** The certificate chains to the grid operator's issuer but is not pinned to a party, or the register no longer lists that party. Ask the grid operator to pin its SHA-256 fingerprint.
