"""AC power flow with LF Energy's Power Grid Model for the fms oracle test.

The same contract as pandapower_flow.py: a feeder and its loads as JSON on stdin; line flows
(kW, sending end), bus voltages (p.u.), the transformer's import and the losses as JSON on
stdout. Balanced three-phase, unity power factor, slack at 1.0 p.u.
"""
import json
import sys

import numpy as np
from power_grid_model import CalculationMethod, ComponentType, DatasetType, LoadGenType, PowerGridModel, initialize_array

spec = json.load(sys.stdin)
u_rated = spec["v_nom_kv"] * 1000.0
names = [spec["transformer"]["node"]] + [line["to"] for line in spec["lines"]]
ids = {name: i + 1 for i, name in enumerate(names)}
next_id = len(names) + 1

node = initialize_array(DatasetType.input, ComponentType.node, len(names))
node["id"] = [ids[n] for n in names]
node["u_rated"] = u_rated

line = initialize_array(DatasetType.input, ComponentType.line, len(spec["lines"]))
line_ids = {}
for i, l in enumerate(spec["lines"]):
    line_ids[l["id"]] = next_id + i
line["id"] = [line_ids[l["id"]] for l in spec["lines"]]
line["from_node"] = [ids[l["from"]] for l in spec["lines"]]
line["to_node"] = [ids[l["to"]] for l in spec["lines"]]
line["from_status"] = 1
line["to_status"] = 1
line["r1"] = [l["r_ohm"] for l in spec["lines"]]
line["x1"] = 1e-6
line["c1"] = 0.0
line["tan1"] = 0.0
next_id += len(spec["lines"])

source = initialize_array(DatasetType.input, ComponentType.source, 1)
source["id"] = next_id
source["node"] = ids[spec["transformer"]["node"]]
source["status"] = 1
source["u_ref"] = 1.0
next_id += 1

loads = list(spec["loads"].items())
load = initialize_array(DatasetType.input, ComponentType.sym_load, len(loads))
load["id"] = np.arange(next_id, next_id + len(loads))
load["node"] = [ids[n] for n, _ in loads]
load["status"] = 1
load["type"] = LoadGenType.const_power
load["p_specified"] = [kw * 1000.0 for _, kw in loads]
load["q_specified"] = 0.0

model = PowerGridModel({ComponentType.node: node, ComponentType.line: line, ComponentType.source: source, ComponentType.sym_load: load})
result = model.calculate_power_flow(calculation_method=CalculationMethod.newton_raphson, error_tolerance=1e-10)

flows = {l["id"]: float(p / 1000.0) for l, p in zip(spec["lines"], result[ComponentType.line]["p_from"])}
voltages = {name: float(u) for name, u in zip(names, result[ComponentType.node]["u_pu"])}
transformer = float(result[ComponentType.source]["p"][0] / 1000.0)
total_load = sum(kw for _, kw in loads)
json.dump({"lines": flows, "voltages": voltages, "transformer": transformer, "losses": transformer - total_load, "load": total_load}, sys.stdout)
