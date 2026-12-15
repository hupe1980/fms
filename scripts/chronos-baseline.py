#!/usr/bin/env python3
"""Write Chronos-2's day-ahead forecasts of a feeder-head load for `fms bench forecast --open-model`.

Chronos-2 (Amazon, Apache-2.0, `amazon/chronos-2` on Hugging Face) is the open foundation model
AI20 names as the baseline to beat. For each day the bench scores, this issues a forecast at
10:00 Berlin time the day before from what is metered by then, as fms's own model does, and
keeps the delivery day's deciles. No weather goes in, as none goes into fms's model.

    uv run --python 3.12 --with 'chronos-forecasting==3.0.0' --with pandas python -I \
        scripts/chronos-baseline.py crates/fms/tests/data/feederbw/F168-15min.csv F168-chronos2.csv \
        [--weather crates/fms/tests/data/feederbw/F168-weather.csv]

The model is pinned to the Hugging Face revision the recorded forecasts were made with (REVISION).
A free-threaded Python (3.15t) cannot build the tokenizers wheel; hence 3.12.

With `--weather F<n>-weather.csv`, Chronos-2 also gets temperature and radiation as past and
future covariates (hourly, interpolated linearly to the quarter hour): the setup of the state of the
art on FeederBW (Kaas et al., arXiv 2607.01966). FeederBW's weather is a 1–3 h forecast, so this is
an upper bound on Chronos-2 with a real day-ahead forecast.

Output: `issued_at,target_utc,q0.1,…,q0.9`, one row per quarter hour of each scored day.
"""

import csv
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

import numpy as np
import torch
from chronos import BaseChronosPipeline

BERLIN = ZoneInfo("Europe/Berlin")
LEVELS = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9]
STEP = timedelta(minutes=15)
# The model revision the recorded forecasts were made with (Hugging Face commit).
REVISION = "29ec3766d36d6f73f0696f85560a422f50e8498c"
WARMUP_DAYS = 28 + 7  # what `fms bench forecast` needs before it scores a day


def read_weather(path: Path, start: datetime, n: int) -> dict[str, np.ndarray]:
    """Hourly weather on the load's quarter-hour grid, interpolated linearly."""
    rows = list(csv.DictReader(path.open(encoding="utf-8")))
    hours = np.array([(datetime.fromisoformat(r["timestamp_utc"].replace("Z", "+00:00")) - start) / STEP for r in rows])
    grid = np.arange(n, dtype=float)
    return {k: np.interp(grid, hours, [float(r[k]) for r in rows]).astype(np.float32) for k in ("temperature_c", "radiation_w_m2")}


def main(load: Path, out: Path, weather: Path | None) -> None:
    rows = list(csv.DictReader(load.open(encoding="utf-8")))
    stamps = [datetime.fromisoformat(r["timestamp_utc"].replace("Z", "+00:00")) for r in rows]
    start, end = stamps[0], stamps[-1] + STEP
    n = int((end - start) / STEP)
    values = np.full(n, np.nan)
    for t, r in zip(stamps, rows):
        values[int((t - start) / STEP)] = float(r["p_kw"])
    covariates = read_weather(weather, start, n + 96 * 2) if weather else None
    pipeline = BaseChronosPipeline.from_pretrained(
        "amazon/chronos-2", revision=REVISION, device_map="cpu", torch_dtype=torch.float32
    )

    first = (start.astimezone(BERLIN) + timedelta(days=WARMUP_DAYS)).date()
    last = (end.astimezone(BERLIN) - timedelta(days=1)).date()
    with out.open("w", newline="", encoding="utf-8") as f:
        f.write("issued_at,target_utc," + ",".join(f"q{p}" for p in LEVELS) + "\n")
        day = first
        while day <= last:
            midnight = datetime(day.year, day.month, day.day, tzinfo=BERLIN).astimezone(timezone.utc)
            next_midnight = (datetime(day.year, day.month, day.day, tzinfo=BERLIN) + timedelta(days=1)).astimezone(timezone.utc)
            issued = (datetime(day.year, day.month, day.day, 10, tzinfo=BERLIN) - timedelta(days=1)).astimezone(timezone.utc)
            known = int((issued - start) / STEP)
            context = values[:known]
            # Chronos-2 takes gaps as NaN; the horizon runs from the issue to the day's end.
            horizon = int((next_midnight - issued) / STEP)
            if covariates is None:
                inputs = torch.tensor(context, dtype=torch.float32).reshape(1, 1, -1)
            else:
                inputs = [
                    {
                        "target": context.astype(np.float32),
                        "past_covariates": {k: v[:known] for k, v in covariates.items()},
                        "future_covariates": {k: v[known : known + horizon] for k, v in covariates.items()},
                    }
                ]
            quantiles, _ = pipeline.predict_quantiles(inputs, prediction_length=horizon, quantile_levels=LEVELS)
            q = quantiles[0].reshape(horizon, len(LEVELS)).numpy()  # (horizon, levels) of the one variate
            skip = int((midnight - issued) / STEP)
            for k in range(skip, horizon):
                t = issued + k * STEP
                row = np.maximum.accumulate(q[k])  # quantiles never cross
                f.write(f"{issued:%Y-%m-%dT%H:%M:%SZ},{t:%Y-%m-%dT%H:%M:%SZ}," + ",".join(f"{v:.3f}" for v in row) + "\n")
            print(f"{day}: issued {issued:%Y-%m-%d %H:%M} UTC", file=sys.stderr)
            day += timedelta(days=1)


if __name__ == "__main__":
    args = sys.argv[1:]
    weather = Path(args[args.index("--weather") + 1]) if "--weather" in args else None
    paths = [a for i, a in enumerate(args) if a != "--weather" and (i == 0 or args[i - 1] != "--weather")]
    main(Path(paths[0]), Path(paths[1]), weather)
