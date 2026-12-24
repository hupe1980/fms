+++
title = "fms"
description = "Open-source flexibility management for distribution grid operators: FMS limits heat pumps, wallboxes and storage under § 14a EnWG only when the low-voltage grid needs it, sends each limit within five minutes, and proves why."
template = "index.html"

[extra]
badge = "Experimental · pre-1.0 · shadow mode"
h1 = "§ 14a flexibility management for <em>low-voltage grids</em>"
lede = "FMS helps distribution grid operators see congestion coming, ask the flexibility market first, and limit controllable devices only when the grid needs it: never below the guaranteed minimum, within the five minutes the rules allow, and with each decision traced to its meter readings."
cta_primary = "Run a reference day"
cta_secondary = "Explore the operator desk"
install = "brew install hupe1980/tap/fms && fms sim cold-snap"
chart_sub = "Transformer loading, {households} households, seed {seed}: the same day with and without FMS"
chart_aria = "Simulated transformer loading across 24 hours, relative to its rating"
legend = ["without FMS", "with FMS", "estimated loading", "rating"]
replay = "Replay this feeder in Chronix →"
stats = ["congested minutes", "peak asset loading", "limits below a floor", "estimator error at {share} % metering"]
how_title = "How a limit comes about"
how = [
  { t = "Measure", d = "Station RTU over IEC 104, smart meter gateways, profiles for the rest." },
  { t = "Estimate", d = "Each feeder's loading and voltage with its uncertainty, or “not determinable”." },
  { t = "Ask the market", d = "A day-ahead congestion becomes a UFTP request to aggregators." },
  { t = "Limit", d = "Only the reduction the grid needs, never below the Mindestleistung." },
  { t = "Prove", d = "Every input and command in a signed evidence log; one record provable on its own." },
]
features_title = "Work with a feeder"
features = [
  { title = "Commission the model", page = "@/docs/feeder-import.md", d = "Import a radial CGMES feeder with its geography, check its ratings and trace each branch to its source equipment." },
  { title = "Inspect a proposed limit", page = "@/docs/telemetry.md", d = "Follow an IEC 104 reading, over IEC 62351-3, from the station to the decision, the protected floor and the expiry." },
  { title = "Ask the market first", page = "@/docs/flexibility-market.md", d = "Turn a day-ahead congestion forecast into a UFTP request, order the cheapest offers that cover it and settle what was delivered." },
  { title = "Stay silent when blind", page = "@/docs/grid-state.md", anchor = "determined-or-not", d = "Below the meter share VDE FNN requires, FMS limits nobody and says why." },
  { title = "Send within five minutes", page = "@/docs/telemetry.md", anchor = "send-limits-to-a-commissioned-msb", d = "Signed Control Measures orders over mutual TLS to the metering point operator, timed from grid result to answer." },
  { title = "Document each measure", page = "@/docs/evidence.md", anchor = "document-each-measure", d = "Trigger, addressees and intensity for BK6-22-300, kept two years, with the präventiv window per area." },
]
days_title = "{n} reference days"
days_lede = "Each row runs the same synthetic day with and without control, against an AC power flow of the feeder. `fms sim all` prints this table; `fms bench` checks the estimate against the FNN accuracy bounds."
days_head = ["Day", "What happens", "Congested min", "Peak %", "Households reduced", "Below floor"]
build_title = "Run it, or build your own"
build = "`fmsd` is the reference service: the operator desk, REST, MCP, signed webhooks and the market in one binary. Its parts are crates: `fms-core` decides, `fms-adapters` speaks CGMES, IEC 104, Control Measures and OpenADR, `fms-events` names the events with their schemas, and `fms-service` brings secrets, Standard Webhooks, probes and an inbox."
build_link = "Build a service"
faq_title = "Questions"
keywords = "§ 14a EnWG, BK6-22-300, steuerbare Verbrauchseinrichtungen, SteuVE, Mindestleistung, Netzzustandsermittlung, distribution grid operator, low-voltage grid, flexibility management, congestion management, Control Measures, UFTP, OpenADR, evidence log, RFC 9162, load forecast"
day_titles = {}
faq = [
  { q = "What is FMS?", a = "FMS (Flexibilitätsmanagementsystem) is open-source software for distribution grid operators. It estimates the state of a low-voltage feeder, asks the flexibility market first, and limits controllable devices under § 14a EnWG only when the grid needs it, recording every decision in a hash-chained evidence log." },
  { q = "What does § 14a EnWG require of a grid operator?", a = "Since 2024 a grid operator may reduce controllable consumption devices (heat pumps, wallboxes, storage, cooling above 4.2 kW) only when the grid state shows a threat to the grid, only as far as needed, and never below the Mindestleistung of 4.2 kW per device (BNetzA ruling BK6-22-300). Each measure must be documented." },
  { q = "How does FMS decide whether to limit?", a = "Every cycle it estimates each transformer's and line's loading and each node's voltage with an uncertainty, from station measurements, smart meter gateways and profiles. It limits only when the estimate crosses the rule set's trigger, shares the reduction over the Netzbereich, and never sends a limit below a device's floor." },
  { q = "What happens when the grid state cannot be determined?", a = "Below the meter share VDE FNN's Hinweis Netzzustandsermittlung requires (70 % without station measurement, 30 % with the transformer, 15 % with every feeder), FMS limits nobody and raises one alarm." },
  { q = "How does a limit reach a device?", a = "As a Control Measures order to the metering point operator, over mutual TLS with a TR-03116-3 content signature, within five minutes of the grid result. A limit that would arrive later is withheld and recorded. OpenADR 3.1 and EEBUS paths exist for the lab." },
  { q = "What if single-phase chargers overload one phase?", a = "A car on one phase draws 3.7 kW, less than the 4.2 kW § 14a guarantees, so no limit reaches it. fms rotation reads the station's currents per phase, names the chargers to move to another phase or the ones to measure first, prints the crew's work sheet and checks afterwards whether it helped." },
  { q = "How can a customer check a limit without seeing anyone else's?", a = "With fms prove the grid operator hands over that one record and an RFC 9162 inclusion proof against a signed C2SP checkpoint. fms check-proof checks it offline with the operator's published key; no other record is disclosed." },
  { q = "How good is FMS's day-ahead load forecast?", a = "On 37 FeederBW feeders it was not tuned on, its 80 % interval covers 80 % of the quarter hours. With the same day-ahead weather the foundation model Chronos-3 is 13 % better on WIS and level at the daily peak. fms bench forecast reproduces the comparison on three of the feeders." },
  { q = "Is FMS used in the field?", a = "Not yet. FMS is pre-1.0 and runs in shadow mode: it computes and records limits on synthetic feeders and lab peers. Sending to a real metering point operator is a commissioning decision for people." },
  { q = "Does AI decide the limits?", a = "No. Limits, floors, orders and market requests are computed deterministically. An AI agent may read and explain them over MCP, never produce one." },
  { q = "Which licence and language?", a = "MIT or Apache-2.0. FMS is written in Rust; the decision core fms-core has no socket, database or clock and is published on crates.io." },
]
+++
