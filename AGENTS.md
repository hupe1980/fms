# AGENTS.md

FMS is a Flexibilitätsmanagementsystem for distribution grids (§ 14a EnWG, BK6-22-300): a deterministic decision core that limits controllable devices only when the grid needs it, and proves why. In the Open Utility Stack it fills the DSO role (specialist platform).

## Layout

| Path | What |
|---|---|
| `crates/fms-core` | The published decision core. Pure: no socket, database or clock (constitution I). No stack profiles, URNs or `contracts/` here. |
| `crates/fms` | The published `fms` CLI on fms-core. |
| `crates/fms-events` | Published: fms's own event types, classifications and JSON Schemas (the crate owns them; the site serves copies), CloudEvents envelopes on cloudevents-kit. `no_std` without features. |
| `crates/fms-service` | Published: secrets, Standard Webhooks, ops, inbox, access gate, clock, problems. No fms domain type, no stack name. |
| `crates/fms-adapters` | Published protocol adapters: CIM import, IEC 104 telemetry (IEC 62351-3), Control Measures, OpenADR. No stack contract |
| `services/fmsd` | The edge service, with the stack's documents in `src/profiles/` (`flex-*@1` and the market loop, `flex-register@1`, `erasure@1`): operator desk, the monitor's recording (`recording.rs`), REST (`openapi.json`), MCP, signed webhooks, probes and metrics (`ops.rs`), the one event catalogue, offline commands (`erasure`, `import-cim`, …). Image: `deploy/Dockerfile` |
| `web/desk/` | The operator desk (React, TypeScript, biome, Playwright) |
| `tools/fms-lab` | Protocol rehearsals against real peer crates |
| `specs/` | Spec Kit features; `.specify/memory/constitution.md` holds principles I–IX |
| `site/` | Zola docs; event schemas are served from `site/static/schemas/events/v1/`, copies of `crates/fms-events/schemas/v1/` (a test keeps them equal) |

## Build and test

```sh
just ci                 # everything CI runs
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
just desk-check         # desk lint, build and Playwright
just site-check         # site data is current, Zola builds
```

The `flex` tests run the umbrella's `contracts/check.py` when `../open-utility-stack` (or `FMS_UMBRELLA`) and `uv` are present. Otherwise they skip with a message.

## Rules that bind an agent here

- **D3: no AI on the control path.** Limits, floors, Control Measures orders, OpenADR caps, IEC 104 commands, and the flexibility market's requests, orders and settlements (`fms_core::congestion`, `flex::market`) are computed deterministically only. An agent may read and explain them (AUT-5), never produce one.
- **AUT-1 to AUT-4.** Every MCP tool is declared in `services/fmsd/openapi.json` as `x-mcp {tool, level}`. A tool without a level is not exposed. fms tools are `read` or `propose`, never `act` (AUT-3: they would limit a customer's supply). `tests/review_service.py` enforces this.
- **G2, CE-3.** Inbound events are selected by `dataschema` only, never by sender or `type`.
- **G7, CE-6.** Every emitted event declares its schema and classification in one table, `services/fmsd/src/review/events.rs`, which builds every envelope and checks every inbound one. `fms-adapters` returns documents only. Anything about one connection in a home is `confidential` / `GDPR` / `standard`. An unknown inbound classification is refused.
- **G8.** Webhooks are signed with Standard Webhooks (`whsec_` secrets); never log or commit a secret.
- **G9.** Depend on standalone and standards crates, never on another platform's crate. The one exception is `energy-api` (mako's), until mako publishes it standalone.
- **D-018.** No published crate knows the stack: only fmsd (its `profiles` module and event catalogue) and the unpublished `fms-lab` speak its contracts. `published_crates_know_no_stack_contract` fails on a URN or profile name in any published crate (`fms-core`, `fms`, `fms-adapters`, `fms-events`, `fms-service`).

## Never touch without a human

- **The IEC 104 command direction** (anything that sends to a device). `crates/fms-adapters/src/iec104.rs` receives telemetry only, in plain text on loopback or over IEC 62351-3 mutual TLS; adding a command is a decision for people (constitution VI, IX).
- **The evidence log** (`crates/fms-core/src/evidence.rs`, the hash chain, any `evidence.jsonl`). Never rewrite, truncate or "fix" records. Reports derive from it (constitution VIII).
- **Dated rule sets** (`crates/fms-core/src/rules.rs`). They are legal data with validity dates (constitution IV). A new edition is a new value, never an edit to a published one.
- **Commits, tags and releases.** Prepare them; a person lands them.
