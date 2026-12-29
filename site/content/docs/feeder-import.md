+++
title = "Import a feeder model"
description = "Import a radial CGMES 3.0 feeder extract with the grid operator's approved ratings, optionally with GIS locations, and trace it on the desk."
weight = 11

[extra]
seo_title = "Import a CGMES 3.0 low-voltage feeder model"
group = "operate"
+++

FMS decides on a feeder model: its transformer, its line sections and their ratings. A grid
engineer can bring one radial feeder from the operator's network model into FMS as a CGMES 3.0
equipment extract, together with the operator's approved ratings. The resulting bundle opens
directly in the desk. Telemetry, customer registrations and permission to control equipment come
from their own commissioning steps.

## Try the Elm feeder

Run these commands with the installed service in a fresh directory. The example has two outgoing
cables on a 0.4 kV bus.

```sh
fmsd example cim-feeder --out elm.xml
fmsd example cim-bindings --out bindings.json
fmsd import-cim --model elm.xml --bindings bindings.json
```

Without `--out` the import is a dry run: it prints the review on stdout and writes nothing. Check
that the root is **Elm LV bus**, the transformer has a **250 kW** operating rating and the two
cables **90 kW** and **120 kW**. The report identifies the exact XML and bindings by SHA-256.

```sh
fmsd import-cim --model elm.xml --bindings bindings.json --out elm.json
fmsd commission elm.json --on 2026-11-26
export FMS_REVIEW_TOKEN="$(openssl rand -hex 24)"
fmsd serve --bundle elm.json --port 0
```

Open the printed address and sign in as `operator` with the value of `FMS_REVIEW_TOKEN`. On
**Network overview**, enter **Orchard cable** in **Find a line or node** and press Enter.
**Orchard junction** shows its incoming 90 kW line, the original line and node identifiers and its
supply path to the transformer. Search also accepts an original mRID; if a name matches several
branches, check the IDs and select the intended one. **Master data** shows zero premises.
**Configuration** identifies the imported revision.

![Orchard junction selected on the imported Elm feeder. The open supply path links the transformer to Orchard cable, with the 90 kW rating and both original equipment identifiers in the details.](../../images/cim-feeder.png)

## Add where the equipment lies

The operator's GIS exports equipment geography as CGMES 3.0 GeographicalLocation-EU. Pass that
document with `--locations` and the desk draws the feeder as a map, north up with a scale bar,
beside the schematic:

```sh
fmsd example cim-locations --out elm-gl.xml
fmsd import-cim --model elm.xml --locations elm-gl.xml --bindings bindings.json --out elm-map.json
```

The report adds `"placed": 3` and the document's `locations_sha256`. The desk opens the network
overview on **Map**, beside the **Selected node** panel; **Schematic** switches back. The selected node's supply
path is highlighted on both.

| Rule | Why |
|---|---|
| One `Location` per equipment, naming the transformer or a line section in `Location.PowerSystemResources` | Only this feeder's equipment is drawn |
| `CoordinateSystem.crsUrn` is `urn:ogc:def:crs:EPSG::4326`; `xPosition` is longitude, `yPosition` latitude | WGS 84 is the CGMES GL convention. Re-export a projected CRS (UTM, Gauß-Krüger) as WGS 84 |
| One point for the transformer, 2–256 for a line, ordered by `sequenceNumber` | A line's route may run either way; the import turns it to start at the supplying end |
| Every asset placed, or no `--locations` | A partial map would hide equipment |

The geography document may hold only `Location`, `PositionPoint` and `CoordinateSystem`, and
must declare `Model.DependentOn` the equipment model. Its findings use the codes
`locations-profile`, `location-crs`, `location-coordinate`, `location-equipment`,
`location-missing`, `location-points` and `location-sequence`. A hand-written feeder model may
carry the same `locations` object (asset ID to `[longitude, latitude]` points); `fmsd commission`
checks it the same way.

The map is drawn from the model alone. The desk loads no map tiles and makes no request outside
fmsd, so no tile provider learns where the feeder lies. Premises are never placed: the map shows
equipment, and households stay counts per node.

## Prepare your own extract

The import profile is `cgmes3-eq-radial-v1`. Supply one self-contained UTF-8 CIM/XML extract
declaring the CGMES 3.0 Core Equipment profile. It contains one transformer with two terminals,
connectivity nodes, and 1–256 two-terminal AC line segments forming a connected tree on the
selected side. Give each object a persistent UUID: the explicit LV root and the terminal
connections determine which way each branch is drawn, and names may change while identities stay
stable.

| Input | What the grid engineer supplies |
|---|---|
| Equipment XML | Transformer, connectivity nodes, terminals and AC line segments. Each line needs its total series resistance in ohms. |
| Feeder and revision | `feeder` identifies this feeder to FMS. `topology_revision` records the operator's reviewed model revision. |
| Electrical boundary | In `grid`, set `transformer_mrid`, `root_node_mrid` and `nominal_kv` (line to line, greater than zero and at most 1 kV). The other transformer connection is the upstream boundary. |
| Effective ratings | In `grid.ratings_kw`, give the transformer and every line one positive `kw` value keyed by `equipment_mrid`. These are operating ratings from the operator's engineering process; converting a rating in amps or MVA is an explicit engineering decision. |

Use regular local files: up to 8 MiB of XML and 128 KiB of JSON bindings. Besides line resistance
and terminal links, an object may carry name, mRID, description, terminal sequence number and
balanced ABC or ABCN phases; any other property is a finding. The profile expects an already
extracted radial model: a switch, a mesh or an unresolved terminal means the engineer reviews the
source topology, because leaving out equipment that changes connectivity would change what the
model means. Unbalanced networks and further distribution equipment are covered by the IEC
distribution profiles, not by this import.
[ENTSO-E CGMES library](https://www.entsoe.eu/data/cim/cim-for-grid-models-exchange/) ·
[IEC 61968-13](https://webstore.iec.ch/en/publication/34213)

## Resolve a finding

A refused import prints `"status": "needs-review"`, exits 1 and gives one `diagnostic`: a stable
`code`, the correction in `message`, the source `object` when one is involved and, for a finding
in the XML, its one-based `position`. Open the model at that line and column.

```json
{
  "code": "unsupported-class",
  "message": "Breaker falls outside the four-class radial extract; review its connectivity before preparing the extract",
  "object": "f3e5e407-da87-429a-b673-000000000006",
  "position": { "line": 23, "column": 3 }
}
```

`truncated` means the file ended before the document did, typically an interrupted copy: transfer
or export it again rather than editing it. Binding findings such as `missing-rating` name the
`equipment_mrid` and carry no position.

For a shift handoff, keep the dry-run report with the source files. When opening the reviewed
export, pass its `export_sha256` to `fmsd serve --bundle elm.json --expect-sha256 DIGEST`; a
changed bundle fails that check before the desk opens.

To rehearse a correction, remove the 90 kW Orchard entry from a copy of the bindings and run the
import again. It exits 1 with `missing-rating` for that mRID. Restore the approved rating and
repeat the dry run. Write to a fresh output path so the previous review stays available. Next,
pair the feeder and revision with an independently approved point map.
[Live telemetry walkthrough](@/docs/telemetry.md)
