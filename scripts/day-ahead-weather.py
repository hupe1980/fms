#!/usr/bin/env python3
"""Write the weather an issuer knew at 10:00 the day before, for `fms bench forecast --weather`.

FeederBW's own weather is a 1-3 h forecast: nobody has it at a day-ahead gate. This takes DWD's
ICON-EU from Open-Meteo's archive of past forecast runs and keeps, for each hour, only a run that
was published before the gate of its Berlin delivery day:

- the run about 24 h before the hour, for hours up to 03:00 UTC (that run started by 03:00 UTC the
  day before, and is out by 09:00 at the latest);
- the run about 48 h before it, for every later hour.

FeederBW withholds where its feeders are, and this does not try to find out: every feeder gets the
mean of five places across Baden-Wuerttemberg, as a grid operator's regional forecast would be.

    python3 -I scripts/day-ahead-weather.py 2025-01-19 2025-03-24 \
        crates/fms/tests/data/feederbw/weather-day-ahead.csv

Output: `timestamp_utc,available_at,temperature_c,radiation_w_m2`, hourly. `available_at` is the gate
the value is offered at; the bench refuses to read a value before it.

Data: Deutscher Wetterdienst (ICON-EU) through Open-Meteo.com, CC BY 4.0.
"""

import json
import sys
import urllib.parse
import urllib.request
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

ARCHIVE = "https://previous-runs-api.open-meteo.com/v1/forecast"
PLACES = ((48.78, 9.18), (49.01, 8.40), (49.14, 9.22), (48.10, 9.79), (47.99, 7.85))
VARIABLES = ("temperature_2m", "shortwave_radiation")
BERLIN = ZoneInfo("Europe/Berlin")
FRESH_UNTIL = 3  # the last UTC hour whose 24-hour-old run is out before the gate


def main(first: str, last: str, out: Path) -> None:
    query = {
        "latitude": ",".join(str(lat) for lat, _ in PLACES),
        "longitude": ",".join(str(lon) for _, lon in PLACES),
        "hourly": ",".join(f"{v}_previous_day{d}" for v in VARIABLES for d in (1, 2)),
        "models": "icon_eu",
        "start_date": date.fromisoformat(first).isoformat(),
        "end_date": date.fromisoformat(last).isoformat(),
        "timezone": "UTC",
    }
    with urllib.request.urlopen(f"{ARCHIVE}?{urllib.parse.urlencode(query)}", timeout=120) as response:
        places = [p["hourly"] for p in json.load(response)]
    with out.open("w", newline="", encoding="utf-8") as f:
        f.write("timestamp_utc,available_at,temperature_c,radiation_w_m2\n")
        for i, stamp in enumerate(places[0]["time"]):
            t = datetime.fromisoformat(stamp).replace(tzinfo=timezone.utc)
            run = 1 if t.hour <= FRESH_UNTIL else 2
            values = [[p[f"{v}_previous_day{run}"][i] for p in places] for v in VARIABLES]
            if any(x is None for row in values for x in row):
                sys.exit(f"{stamp}: the archive has no run for this hour")
            delivery = t.astimezone(BERLIN).date()
            before = delivery - timedelta(days=1)
            gate = datetime(before.year, before.month, before.day, 10, tzinfo=BERLIN).astimezone(timezone.utc)
            temperature, radiation = (sum(row) / len(row) for row in values)
            f.write(f"{t:%Y-%m-%dT%H:%M:%SZ},{gate:%Y-%m-%dT%H:%M:%SZ},{temperature:.2f},{radiation:.1f}\n")
    print(f"{out.name}: {len(places[0]['time'])} hours", file=sys.stderr)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], Path(sys.argv[3]))
