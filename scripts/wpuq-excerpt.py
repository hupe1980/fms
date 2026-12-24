#!/usr/bin/env python3
"""Cut the WPuQ excerpt for `fms bench households`.

WPuQ (Schlemminger et al., Scientific Data 9, 56, 2022; Zenodo record 5642902, CC BY 4.0): 38
single-family houses with heat pumps in one village in Lower Saxony, measured per phase, and their
local transformer. The 15-minute file of a year is `2020_15min.hdf5`.

    uv run --with h5py python -I scripts/wpuq-excerpt.py 2020_15min.hdf5 2020-02-10 14 \
        crates/fms/tests/data/wpuq/households.csv

Loads: `timestamp_utc,station_l1,station_l2,station_l3,SFH3_l1,…`: the transformer's phase-to-neutral
voltages in volts, then each house's household meter plus heat pump per phase in watts (a heat pump
recorded only as a total is spread evenly). A house with a missing value in the window is left out.
"""

import argparse
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import h5py
import numpy as np

STEP = 900


def table(f, path: str, column: str, start: int, n: int) -> np.ndarray:
    """Columns `<column>_1..3` of a table on the window's grid, NaN where missing."""
    out = np.full((n, 3), np.nan)
    if path not in f:
        return out
    rows = f[path][:]
    i = (rows["index"] - start) // STEP
    keep = (i >= 0) & (i < n) & (rows["index"] % STEP == 0)
    if f"{column}_1" in rows.dtype.names:
        out[i[keep]] = np.stack([rows[f"{column}_{k}"][keep] for k in (1, 2, 3)], axis=1)
    else:  # a few heat pumps are recorded as a total only: a three-phase machine, spread evenly
        out[i[keep]] = rows[f"{column}_TOT"][keep][:, None] / 3
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("day", help="first day, UTC")
    parser.add_argument("days", type=int)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    first = datetime.fromisoformat(args.day).replace(tzinfo=timezone.utc)
    start, n = int(first.timestamp()), args.days * 86400 // STEP
    with h5py.File(args.source) as f:
        columns, names = [table(f, "MISC/ES1/TRANSFORMER/table", "U", start, n)], ["station"]
        for group in ("NO_PV", "WITH_PV"):
            for house in sorted(f[group], key=lambda s: int(s.removeprefix("SFH"))):
                meter = f"{group}/{house}/HOUSEHOLD/table"
                value = table(f, meter, "P", start, n)
                if f"{group}/{house}/HEATPUMP/table" in f:
                    value = value + table(f, f"{group}/{house}/HEATPUMP/table", "P", start, n)
                if np.isfinite(value).all():
                    columns.append(value)
                    names.append(house)
    if not np.isfinite(columns[0]).all():
        sys.exit("the transformer's voltages have a gap in this window: choose another")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("w", newline="", encoding="utf-8") as out:
        out.write("timestamp_utc," + ",".join(f"{m}_l{k}" for m in names for k in (1, 2, 3)) + "\n")
        for i in range(n):
            t = first + timedelta(seconds=i * STEP)
            cells = [f"{v:.2f}" for v in columns[0][i]]
            cells += [f"{v:.0f}" for c in columns[1:] for v in c[i]]
            out.write(f"{t:%Y-%m-%dT%H:%M:%SZ}," + ",".join(cells) + "\n")
    print(f"{args.out.name}: {n} quarter hours, {len(names) - 1} houses", file=sys.stderr)
