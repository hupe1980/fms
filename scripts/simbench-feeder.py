"""Make an offline desk example from the LV part of SimBench's urban reference network."""

import argparse
import json
import math
from pathlib import Path

import networkx as nx
import simbench

CASE = "1-LV-urban6--0-no_sw"


def urban_example():
    net = simbench.get_simbench_net(CASE)
    transformer, = net.trafo.itertuples()
    root = transformer.lv_bus
    voltage = float(net.bus.at[root, "vn_kv"])
    names = net.bus.name.to_dict()
    tree = nx.Graph()
    for line in net.line.itertuples():
        tree.add_edge(line.from_bus, line.to_bus, line=line)
    if tree.number_of_edges() != len(net.line) or not nx.is_tree(tree):
        raise ValueError(f"{CASE} must supply a radial LV topology")
    lines = []
    for upstream, downstream in nx.bfs_edges(tree, root):
        line = tree[upstream][downstream]["line"]
        lines.append({
            "id": line.name, "from": names[upstream], "to": names[downstream],
            "rating": round(math.sqrt(3) * voltage * line.max_i_ka * line.parallel * line.df * 1000, 3),
            "r_ohm": line.r_ohm_per_km * line.length_km / line.parallel,
        })
    # Loads can share a bus. These browseable sites are illustrative registrations.
    sites = [{"id": f"Site {bus}", "node": names[bus], "area": "Example", "postcode": "00000",
              "fuse": 44, "devices": [], "targets": []} for bus in sorted(set(net.load.bus))]
    feeder = "SimBench urban LV"
    return {
        "schema_version": 2, "feeder": feeder, "topology_revision": CASE, "assignments_revision": "illustrative-sites-v1",
        "power_unit": "kW", "rule_set": "bk6-22-300/netzorientiert",
        "grid": {"v_nom_kv": voltage, "transformer": {"id": transformer.name, "node": names[root],
                 "rating": transformer.sn_mva * 1000}, "lines": lines},
        "connections": sites,
        "rows": [{"id": "example-tick", "feeder": feeder, "arrived_at": "2026-01-15T17:00:00Z", "event": {"kind": "tick"}}],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new feeder export (.json)")
    path = parser.parse_args().output
    bundle = urban_example()
    data = json.dumps(bundle, indent=2, allow_nan=False) + "\n"
    try:
        with path.open("x", encoding="utf-8") as out:
            out.write(data)
    except FileExistsError:
        parser.exit(1, f"Choose a new output path. {path} already exists.\n")
    print(f"{CASE} · {len(bundle['grid']['lines'])} line sections · {len(bundle['connections'])} illustrative sites · {path}")
