+++
title = "Decision"
description = "How the FMS shares a § 14a reduction under a named curtailment rule, restores demand step by step and reports a remaining shortfall."
weight = 31

[extra]
seo_title = "How a § 14a reduction is shared and released"
group = "engine"
+++

## One depth, for everyone drawn on

When a cable or the transformer is congested, its controller computes one depth α from 0 to 1.
Every SteuVE it draws on may then take

```text
allowed = floor + (1 − α) · (installed − floor)
```

α = 0 is no reduction; α = 1 puts every SteuVE at its Mindestleistung. The formula does not depend
on what a household happens to draw at that moment, which the DSO mostly cannot see. It treats a
heat pump and a wallbox alike, and it measures exactly the "installed − allowed" that the
publication reports.

α is solved each cycle against the *unconstrained* projection: the measured flow plus what every
reduced household would draw back if released. The target is `trigger · rating · (1 − margin)`.
When several controllers want the same household, it takes the deepest.

## The rule, named

The formula above is one curtailment rule, Kalai–Smorodinsky: between a *fallback* the law
guarantees (the Mindestleistung) and a *utopia* each SteuVE would claim if the grid need not be
shared, everyone keeps the same share λ = 1 − α of the gap (Shilov, Matt and Bolognani,
arXiv 2612.08945). Fair curtailment schemes differ only in these two points. § 14a fixes the
fallback; the utopia is the operator's choice, and the bundle names it:

```json
"curtailment": {"utopia": "demand", "version": "2026-12-12"}
```

- **`installed`** (the default): the same share of the installed headroom, whether a household
  draws it or not. A household drawing little is cut only once the share reaches its draw.
- **`demand`**: the same share of what each household actually draws above its floor, as
  estimated. Relief starts with the first step, and no limit is above the household's draw.

Any fallback other than `mindestleistung` is refused when the bundle is loaded. With a rule other
than the default, every limit names it in its reason
(`kalai-smorodinsky/mindestleistung→demand@2026-12-12`), `fmsd commission` states it, and
**Why this limit?** says which rule shared the reduction.

## Back, step by step

α rises at once when the grid needs it. It falls at most once per 15-minute slot, by
`release_step` (default half) of what remains, and only if the asset would stay below
`trigger · rating · (1 − hysteresis)`. The last few per cent are released only with that margin
to spare. Each step is a `restore` command, and the last is a release.

## No mass switching

At most `max_switch_share` of a feeder's resources (default half) change state in one cycle.
Deeper reductions go first, because the grid comes first, then restores, then releases. The rest
waits for the next cycle, and a `Deferred` alarm says how many. A release because a präventiv
budget has run out is a legal obligation and is never deferred.

## When the floors are not enough

If even α = 1 cannot keep an asset within its *rating*, the controller stays at the floors and
reports the remaining thermal shortfall in kW. A voltage shortfall records the affected node and
the remaining deficit in per unit. The simulation's monthly preview proposes *Netzausbau* for an
asset with at least an hour of shortfall; the `beyond-14a` day shows it.

## Operators

An operator's instruction is an input with an author and a note. It is floored like any other
command, held until the operator releases it, and recorded.

## Why, from the record

Every command carries its reason: the trigger, the asset's estimate and threshold, the relief
needed, the inputs behind the estimate, and the floor with its clause. The desk's **Why this
limit?**, `GET /api/v1/incidents/{id}/explanation` and the MCP tool `explain_limit` read it back
in German and English; they never compute it again.
[Read why a limit was set](@/docs/operator.md#read-why-a-limit-was-set)
