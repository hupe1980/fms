+++
title = "Import a feeder model"
description = "Review a radial CIM equipment extract, apply the grid operator’s commissioned ratings and trace the feeder on the desk."
weight = 14
+++

A grid engineer can bring one radial feeder from the operator’s network model into FMS. Start with an equipment extract and the operator’s approved ratings. The resulting bundle opens directly in the desk. Telemetry, customer registrations and permission to control equipment come from their respective commissioning processes.

## Try the Elm feeder

Run these commands with the installed service in a fresh directory. The example has two outgoing cables on a 0.4 kV bus.

```sh
fmsd example cim-feeder --out elm.xml
fmsd example cim-bindings --out bindings.json
fmsd import-cim --model elm.xml --bindings bindings.json
```

Inspect the review on stdout. Check that the selected root is **Elm LV bus**, the transformer has a **250 kW** operating rating, and the two cable ratings are **90 kW** and **120 kW**. The report identifies the exact XML and bindings by SHA-256. A successful dry run creates no bundle.

```sh
fmsd import-cim --model elm.xml --bindings bindings.json --out elm.json
fmsd commission elm.json --on 2026-11-26
export FMS_REVIEW_TOKEN="$(openssl rand -hex 24)"
fmsd serve --bundle elm.json --port 0
```

Use the printed address and sign in as `operator` with the value of `FMS_REVIEW_TOKEN`. On **Network overview**, enter **Orchard cable** in **Find a line or node** and press Enter. **Orchard junction** shows its incoming 90 kW line, the original line and node identifiers and its supply path to the transformer. Search also accepts an original mRID. If a name matches several branches, inspect the IDs and select the intended result. **Master data** shows zero premises. **Configuration** identifies the imported revision.

![Orchard junction selected on the imported Elm feeder. The open supply path links the transformer to Orchard cable, with the 90 kW rating and both original equipment identifiers in the details.](../../images/cim-feeder.png)

## Add where the equipment lies

The operator’s GIS exports equipment geography as CGMES 3.0 GeographicalLocation-EU. Give that document with `--locations` and the desk draws the feeder as a map, north up with a scale bar, beside the schematic. Try it with the Elm feeder:

```sh
fmsd example cim-locations --out elm-gl.xml
fmsd import-cim --model elm.xml --locations elm-gl.xml --bindings bindings.json --out elm-map.json
```

The report adds `"placed": 3` and the document’s `locations_sha256`. In the desk, the **Selected node** panel opens on **Map**; **Schematic** switches back. The selected node’s supply path is highlighted on both.

| Rule | Why |
|---|---|
| One `Location` per equipment, naming the transformer or a line section in `Location.PowerSystemResources` | Only this feeder’s equipment is drawn |
| `CoordinateSystem.crsUrn` is `urn:ogc:def:crs:EPSG::4326`; `xPosition` is longitude, `yPosition` latitude | WGS 84 is the CGMES GL convention. Re-export a projected CRS (UTM, Gauß-Krüger) as WGS 84 |
| One point for the transformer, 2–256 for a line, ordered by `sequenceNumber` | A line’s route may run either way; the import turns it to start at the supplying end |
| Every asset placed, or no `--locations` | A partial map would hide equipment |

The geography document may hold `Location`, `PositionPoint` and `CoordinateSystem` only, and declare `Model.DependentOn` the equipment model. Findings use the codes `locations-profile`, `location-crs`, `location-coordinate`, `location-equipment`, `location-missing`, `location-points` and `location-sequence`, besides the XML codes above. A hand-written feeder model may carry the same `locations` object (asset ID to `[longitude, latitude]` points); `fmsd commission` checks it the same way.

The map is drawn from the model alone. The desk loads no map tiles and makes no request outside fmsd, so neither a tile provider nor anyone else learns where the feeder lies. Premises are never placed: the map shows equipment, and households stay counts per node.

## Prepare your own extract

The FMS import profile is `cgmes3-eq-radial-v1`. Supply one self-contained UTF-8 CIM/XML extract declaring the CGMES 3.0 Core Equipment profile. The accepted network contains one transformer with two terminals, connectivity nodes and 1–256 two-terminal AC line segments forming a connected tree on the selected side. Use a persistent UUID for each object. The explicit LV root and terminal connections determine which way each branch is drawn. Equipment names can change while these identities stay stable.

| Input | What the grid engineer supplies |
|---|---|
| Equipment XML | Transformer, connectivity nodes, terminals and AC line segments. Each line needs its total series resistance in ohms. |
| Feeder and revision | `feeder` identifies this feeder to FMS. `topology_revision` records the operator’s reviewed model revision. |
| Electrical boundary | In `grid`, set `transformer_mrid`, `root_node_mrid` and `nominal_kv` (line to line, greater than zero and at most 1 kV). The other transformer connection is the upstream boundary. |
| Effective ratings | In `grid.ratings_kw`, give the transformer and every line one positive `kw` value keyed by `equipment_mrid`. Establish these operating ratings through the operator’s engineering process. A source rating in amps or MVA needs an explicit engineering decision before entry here. |

Use regular local files, with up to 8 MiB of XML and 128 KiB of JSON bindings. The reader accepts the four listed equipment classes. In addition to the line resistance and terminal links, the extract can carry name, mRID, description, terminal sequence number and balanced ABC or ABCN phases. Other object properties produce a review finding. The profile expects an already extracted radial model. A switch, mesh or unresolved terminal requires the engineer to review the source topology. Omitting equipment that changes connectivity would change the meaning of the model. The IEC distribution profiles also cover unbalanced networks and additional distribution equipment. [ENTSO-E CGMES library](https://www.entsoe.eu/data/cim/cim-for-grid-models-exchange/) · [IEC 61968-13](https://webstore.iec.ch/en/publication/34213)

## Resolve a finding

A refused import prints `"status": "needs-review"` and one `diagnostic`: a stable `code`, the correction in `message`, the source `object` when one is involved and, for a finding in the XML, its one-based `position`. Open the model at that line and column.

```json
{
  "code": "unsupported-class",
  "message": "Breaker falls outside the four-class radial extract; review its connectivity before preparing the extract",
  "object": "f3e5e407-da87-429a-b673-000000000006",
  "position": { "line": 23, "column": 3 }
}
```

`truncated` means the file ended before the document did, typically an interrupted copy. Transfer or export it again rather than editing it. Binding findings such as `missing-rating` name the `equipment_mrid` and carry no position.

For a shift handoff, keep the dry-run report with the source files. Pass its `export_sha256` value to `fmsd serve --bundle elm.json --expect-sha256 DIGEST` when opening the reviewed export. A changed bundle fails that check before the desk opens.

To rehearse a correction, remove the 90 kW Orchard entry from a copy of the bindings and run the import again. The command exits unsuccessfully and identifies the missing equipment rating. Locate that mRID in the register, restore the approved rating and repeat the dry run. Write to a fresh output path so the previous review remains available. For the next commissioning step, pair the feeder and revision with an independently approved point map. [Live telemetry walkthrough](@/docs/telemetry.md)
