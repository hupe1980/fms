+++
title = "Security"
description = "Controls for grid decisions, evidence integrity and local protocol credentials."
weight = 10
+++

| Threat | Control |
|---|---|
| Mass false reduction | Minimum-power checks, estimate quality checks and a cap on simultaneous changes |
| A sensor reporting implausible or inconsistent load | 5 σ innovation test on Ortsnetzstation values, fuse plausibility for meters, the `Inconsistent` alarm |
| An unlawful configuration | `RuleSet::validate` against BK6-22-300 and the FNN Hinweise |
| A synchronised release | stepwise return in 15-minute slots, with hysteresis |
| A stale acknowledgement | Matched to the resource’s current message. A field deployment also needs authenticated partner callbacks. |
| A rewritten log | SHA-256 chain with an independently retained head |
| One customer seeing another | Connection-specific documentation and aggregated publication data |
| Hostile input files | Input-specific size limits and schema validation |
| A forged or replayed offer | Standard Webhooks signature by the provider's secret within 300 s, the document's sender bound to the signing provider, deduplication on (sender, source, id) |
| An offer rewritten after delivery | An append-only inbox: another event under a known key is refused and the first stays |
| An action nobody can be held to | Every request, order, settlement and erasure confirmation names the person (`authid`); behind a proxy the desk logs who opened what |

The development MSB runs on loopback with `fms-lab msb-peer`. The lab owns credential generation and the synthetic controller. The edge desk verifies the recorded evidence and model. The two-process rehearsal supports local mutual TLS. An operator commissioning a field installation would establish its own trust profile and manage its credentials.

The library forbids `unsafe` and denies `unwrap`, `expect`, `panic` and indexing. To report a
vulnerability, see the
[security policy](https://github.com/hupe1980/fms/blob/main/SECURITY.md).

## Market partners and operators

`fmsd market` speaks TLS 1.3 only and prefers the post-quantum hybrid X25519MLKEM768 for key exchange; fmsd's webhook client does the same. A provider authenticates a delivery by its Standard Webhooks signature, a register read by a client certificate pinned to one party; neither credential opens the other route. Secrets live in environment variables the parties file names, and no answer, log line or metric label holds a secret, a signature or a provider id. An authenticated provider can still fill the inbox with distinct events: providers are contracted and registered, `fms_market_deliveries_total` counts every outcome, and removing a provider from the parties file stops it at the next restart.

The feeder map is drawn from the feeder model alone: the desk loads no tiles, and its content security policy (`default-src 'none'`, `connect-src 'self'`) lets it load nothing from elsewhere, so no map provider learns where the network lies or what an operator looks at. Only equipment is placed. A premises has no coordinate anywhere in fms; the map shows how many premises a node supplies, never where they are.

On the desk, `--identity-header` trusts the proxy's header only together with the token on a loopback listener. Names are one printable value of at most 128 bytes, so a header cannot forge an access line. [Name the operator](@/docs/operator.md#name-the-operator)

## Development MSB credential and evidence

The local TLS profile uses distinct controller and MSB leaf certificates. Both receivers require TLS 1.3 client authentication and pin the expected leaf. Each sender also validates the server name, its CA chain and its exact leaf. A new handshake is required for each outbound request. Generated private keys stay in the corresponding role directory. Choose an OS account-private parent, especially on Windows where file access follows the directory ACL. The HTTP-only profile uses a bearer credential in `FMS_MSB_DEMO_TOKEN`. Both roles bind IPv4 loopback, contact a fixed loopback port, and disable redirects and HTTP proxies. Review access uses its own `FMS_REVIEW_TOKEN`. Retain the printed final head independently to check the exact exchange later. For field qualification, agree peer authentication and callback semantics with the DSO and MSB and obtain independent execution evidence. [Local exchange](@/docs/protocol-lab.md#run-a-controller-and-a-development-msb)

The Control Measures schema points implementers to BDEW’s separate API, transport and directory-service guidelines for rules effective from 6 June 2025. Record the applicable editions when qualifying a partner connection. [Control Measures v1](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml) · [BDEW document directory](https://www.bdew-mako.de/documents)
