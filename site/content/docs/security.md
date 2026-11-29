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

The development MSB runs on loopback with `fms-lab msb-peer`. The lab owns credential generation and the synthetic controller. The edge desk verifies the recorded evidence and model. The two-process rehearsal supports local mutual TLS. An operator commissioning a field installation would establish its own trust profile and manage its credentials.

The library forbids `unsafe` and denies `unwrap`, `expect`, `panic` and indexing. To report a
vulnerability, see the
[security policy](https://github.com/hupe1980/fms/blob/main/SECURITY.md).

## Development MSB credential and evidence

The local TLS profile uses distinct controller and MSB leaf certificates. Both receivers require TLS 1.3 client authentication and pin the expected leaf. Each sender also validates the server name, its CA chain and its exact leaf. A new handshake is required for each outbound request. Generated private keys stay in the corresponding role directory. Choose an OS account-private parent, especially on Windows where file access follows the directory ACL. The HTTP-only profile uses a bearer credential in `FMS_MSB_DEMO_TOKEN`. Both roles bind IPv4 loopback, contact a fixed loopback port, and disable redirects and HTTP proxies. Review access uses its own `FMS_REVIEW_TOKEN`. Retain the printed final head independently to check the exact exchange later. For field qualification, agree peer authentication and callback semantics with the DSO and MSB and obtain independent execution evidence. [Local exchange](@/docs/protocol-lab.md#run-a-controller-and-a-development-msb)

The Control Measures schema points implementers to BDEW’s separate API, transport and directory-service guidelines for rules effective from 6 June 2025. Record the applicable editions when qualifying a partner connection. [Control Measures v1](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml) · [BDEW document directory](https://www.bdew-mako.de/documents)
