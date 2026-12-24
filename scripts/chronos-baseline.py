#!/usr/bin/env python3
"""Write Chronos-3's day-ahead forecasts of feeder-head loads for `fms bench forecast --open-model`.

Chronos-3 (Amazon, Apache-2.0, December 2026) is the open foundation model AI20 names as the
baseline to beat. For each day the bench scores, this issues a forecast at 10:00 Berlin time the day
before from what is metered by then, as fms's own model does, and keeps the delivery day's deciles.
Its training data ends on 2025-01-15; the bench's data starts after that, so it has not seen it.

    uv run --python 3.12 --with 'chronos-forecasting==3.0.0' python -I scripts/chronos-baseline.py \
        --weather crates/fms/tests/data/feederbw/weather-day-ahead.csv --out crates/fms/tests/data/feederbw \
        crates/fms/tests/data/feederbw/F168-15min.csv ...

Each `F<n>-15min.csv` gives `F<n>-chronos3.csv`, or with `--weather` (`scripts/day-ahead-weather.py`)
`F<n>-chronos3-weather.csv`: temperature and radiation go in as past and future covariates, hourly,
interpolated to the quarter hour. The day before delivery is covered by the same file, whose values
are never newer than its own day's gate.

`--model tiny|base` picks the size (default `base`); each is pinned to a Hugging
Face revision. A free-threaded Python (3.15t) cannot build the tokenizers wheel; hence 3.12.

Output: `issued_at,target_utc,q0.1,…,q0.9`, one row per quarter hour of each scored day.
"""

import argparse
import csv
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

import numpy as np
import torch
from chronos import Chronos3Pipeline

BERLIN = ZoneInfo("Europe/Berlin")
LEVELS = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9]
STEP = timedelta(minutes=15)
# The revisions the recorded forecasts were made with (Hugging Face commits).
REVISIONS = {
    "tiny": "54f1ce6f9b179e4d276c025ba91ccb17c93df235",
    "base": "b65dbfd2bd25406babf520e5da5a13a5e94beca2",
}
BATCH = 28  # days forecast at once
WARMUP_DAYS = 28 + 7  # what `fms bench forecast` needs before it scores a day


def read_weather(path: Path, start: datetime, n: int) -> dict[str, np.ndarray]:
    """Hourly weather on the load's quarter-hour grid, interpolated linearly."""
    rows = list(csv.DictReader(path.open(encoding="utf-8")))
    hours = np.array([(datetime.fromisoformat(r["timestamp_utc"].replace("Z", "+00:00")) - start) / STEP for r in rows])
    grid = np.arange(n, dtype=float)
    return {k: np.interp(grid, hours, [float(r[k]) for r in rows]).astype(np.float32) for k in ("temperature_c", "radiation_w_m2")}


def forecast(pipeline, load: Path, out: Path, weather: Path | None) -> None:
    rows = list(csv.DictReader(load.open(encoding="utf-8")))
    stamps = [datetime.fromisoformat(r["timestamp_utc"].replace("Z", "+00:00")) for r in rows]
    start, end = stamps[0], stamps[-1] + STEP
    n = int((end - start) / STEP)
    values = np.full(n, np.nan, dtype=np.float32)
    for t, r in zip(stamps, rows):
        values[int((t - start) / STEP)] = float(r["p_kw"])
    covariates = read_weather(weather, start, n + 96 * 2) if weather else None

    day = (start.astimezone(BERLIN) + timedelta(days=WARMUP_DAYS)).date()
    last = (end.astimezone(BERLIN) - timedelta(days=1)).date()
    tasks = []
    while day <= last:
        midnight = datetime(day.year, day.month, day.day, tzinfo=BERLIN)
        issued = (midnight - timedelta(days=1)).replace(hour=10).astimezone(timezone.utc)
        ends = (midnight + timedelta(days=1)).astimezone(timezone.utc)
        known, horizon = int((issued - start) / STEP), int((ends - issued) / STEP)
        task = {"target": values[:known]}  # gaps stay NaN
        if covariates:
            task["past_covariates"] = {k: v[:known] for k, v in covariates.items()}
            task["future_covariates"] = {k: v[known : known + horizon] for k, v in covariates.items()}
        tasks.append((issued, int((midnight.astimezone(timezone.utc) - issued) / STEP), horizon, task))
        day += timedelta(days=1)

    with out.open("w", newline="", encoding="utf-8") as f:
        f.write("issued_at,target_utc," + ",".join(f"q{p}" for p in LEVELS) + "\n")
        for i in range(0, len(tasks), BATCH):
            part = tasks[i : i + BATCH]
            longest = max(h for _, _, h, _ in part)
            if any(h != longest for _, _, h, _ in part):
                sys.exit("the scored days hold a clock change: choose a window without one")
            quantiles, _ = pipeline.predict_quantiles([t for *_, t in part], prediction_length=longest, quantile_levels=LEVELS)
            for (issued, skip, horizon, _), q in zip(part, quantiles):
                q = np.maximum.accumulate(q.reshape(horizon, len(LEVELS)).cpu().numpy(), axis=1)
                for k in range(skip, horizon):
                    f.write(f"{issued:%Y-%m-%dT%H:%M:%SZ},{issued + k * STEP:%Y-%m-%dT%H:%M:%SZ}," + ",".join(f"{v:.3f}" for v in q[k]) + "\n")
    print(f"{out.name}: {len(tasks)} days", file=sys.stderr, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("loads", nargs="+", type=Path)
    parser.add_argument("--weather", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--model", choices=sorted(REVISIONS), default="base")
    parser.add_argument("--device", default="cpu", help="cuda or cpu; chronos-forecasting 3.0.0 needs float64, which mps lacks")
    args = parser.parse_args()
    pipeline = Chronos3Pipeline.from_pretrained(
        f"amazon/chronos-3-{args.model}", revision=REVISIONS[args.model], device_map=args.device, torch_dtype=torch.float32
    )
    for load in args.loads:
        suffix = "chronos3" + ("" if args.model == "base" else f"-{args.model}") + ("-weather" if args.weather else "")
        forecast(pipeline, load, args.out / f"{load.stem.removesuffix('-15min')}-{suffix}.csv", args.weather)
