#!/usr/bin/env python3
"""Cut the FeederBW excerpt that `fms bench feeder` is tested on.

FeederBW (Treutlein et al., Sci Data 13, 1283, 2026; Zenodo record 19550073; CC BY 4.0) holds
two years of 1-minute feeder-head measurements of 200 Netze BW feeders. This reads only the
needed parquet members of the test-split archive with HTTP range requests (no 1.7 GB download)
and writes, per feeder, `F<n>.csv` with `timestamp_utc,p_kw`, plus the feeders' metadata rows.

    uv run --with pyarrow python -I scripts/feederbw-excerpt.py crates/fms/tests/data/feederbw

With `--quarter-hours`, it writes `F<n>-15min.csv` instead: nine winter weeks of 15-minute means
(the ISP), what `fms bench forecast` backtests on (28 days of window, a week of lag, four weeks
scored). A quarter hour with fewer than 15 minutes is left out.

`--feeders=161,175` picks other test-split feeders (161–200) than the three the tests use, e.g.
to check the forecast on feeders it was not tuned on.

With `--weather`, it writes `F<n>-weather.csv` for the same nine weeks: FeederBW's hourly DWD
DWD ICON weather per feeder, `timestamp_utc,temperature_c,radiation_w_m2` (direct plus diffuse).
The dataset's weather is a 1–3 h forecast (Kaas et al., arXiv 2607.01966, Sec. 4.1), close to
what happened: for a day-ahead model it is an upper bound on what a real forecast gives.
"""

import csv
import io
import sys
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

import pyarrow.compute as pc
import pyarrow.parquet as pq

RECORD = "https://zenodo.org/api/records/19550073/files"
ARCHIVE = f"{RECORD}/feeder_measurement_data_161-200.zip/content"
METADATA = f"{RECORD}/feeder_metadata.csv/content"
WEATHER = f"{RECORD}/weather_data.parquet/content"
FEEDERS = (168, 184, 190)  # the test-split feeders with the most heat-pump and charging capacity
FIRST, LAST = "2025-01-12 23:00:00", "2025-01-19 22:59:00"  # a winter week, Berlin 13–19 January
# Nine winter weeks, Berlin 18 November 2024 – 19 January 2025.
QH_FIRST, QH_LAST = "2024-11-17 23:00:00", "2025-01-19 22:59:00"


def fetch(request, timeout: int):
    """Read a request, retrying Zenodo's transient gateway errors with backoff."""
    for attempt in range(6):
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return response.url, response.headers, response.read()
        except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError) as e:
            if attempt == 5 or (isinstance(e, urllib.error.HTTPError) and e.code < 500 and e.code != 429):
                raise
            time.sleep(2**attempt)


class Remote(io.RawIOBase):
    """A seekable view of a remote file, read with HTTP range requests."""

    def __init__(self, url: str):
        url, headers, _ = fetch(urllib.request.Request(url, method="HEAD"), 60)
        self.url, self.size, self.pos = url, int(headers["Content-Length"]), 0

    def seekable(self):
        return True

    def readable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, offset, whence=0):
        self.pos = {0: offset, 1: self.pos + offset, 2: self.size + offset}[whence]
        return self.pos

    def readinto(self, buffer):
        if self.pos >= self.size:
            return 0
        end = min(self.pos + len(buffer), self.size) - 1
        request = urllib.request.Request(self.url, headers={"Range": f"bytes={self.pos}-{end}"})
        _, _, data = fetch(request, 120)
        buffer[: len(data)] = data
        self.pos += len(data)
        return len(data)


def main(out: Path, quarter_hours: bool) -> None:
    out.mkdir(parents=True, exist_ok=True)
    rows = list(csv.DictReader(io.StringIO(fetch(METADATA, 60)[2].decode("utf-8"))))
    with (out / "metadata.csv").open("w", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(r for r in rows if int(r["feeder"]) in FEEDERS)
    archive = zipfile.ZipFile(io.BufferedReader(Remote(ARCHIVE), buffer_size=1 << 22))
    for feeder in FEEDERS:
        member = next(n for n in archive.namelist() if n.endswith(f"/feeder_{feeder}.parquet"))
        table = pq.read_table(io.BytesIO(archive.read(member)), columns=["timestamp_UTC", "active_power_kW"])
        ts = table["timestamp_UTC"]
        if quarter_hours:
            write_quarter_hours(out / f"F{feeder}-15min.csv", table)
            continue
        table = table.filter(pc.and_(pc.greater_equal(ts, FIRST), pc.less_equal(ts, LAST))).sort_by("timestamp_UTC")
        with (out / f"F{feeder}.csv").open("w", newline="", encoding="utf-8") as f:
            f.write("timestamp_utc,p_kw\n")
            for t, p in zip(table["timestamp_UTC"].to_pylist(), table["active_power_kW"].to_pylist()):
                if p is not None:
                    f.write(f"{t.replace(' ', 'T')}Z,{p:.3f}\n")
        print(f"F{feeder}: {table.num_rows} minutes", file=sys.stderr)


def write_weather(out: Path) -> None:
    columns = ["feeder", "timestamp_UTC", "air_temperature_C", "direct_radiation_W/m2", "diffuse_radiation_W/m2"]
    table = pq.read_table(io.BufferedReader(Remote(WEATHER), buffer_size=1 << 22), columns=columns)
    for feeder in FEEDERS:
        ts = table["timestamp_UTC"]
        mine = table.filter(
            pc.and_(pc.equal(table["feeder"], feeder), pc.and_(pc.greater_equal(ts, QH_FIRST), pc.less_equal(ts, QH_LAST)))
        ).sort_by("timestamp_UTC")
        path = out / f"F{feeder}-weather.csv"
        with path.open("w", newline="", encoding="utf-8") as f:
            f.write("timestamp_utc,temperature_c,radiation_w_m2\n")
            for t, temp, direct, diffuse in zip(*(mine[c].to_pylist() for c in columns[1:])):
                if None not in (temp, direct, diffuse):
                    f.write(f"{t.replace(' ', 'T')}Z,{temp:.2f},{direct + diffuse:.1f}\n")
        print(f"{path.name}: {mine.num_rows} hours", file=sys.stderr)


def write_quarter_hours(path: Path, table) -> None:
    ts = table["timestamp_UTC"]
    table = table.filter(pc.and_(pc.greater_equal(ts, QH_FIRST), pc.less_equal(ts, QH_LAST))).sort_by("timestamp_UTC")
    sums: dict[str, list[float]] = {}
    for t, p in zip(table["timestamp_UTC"].to_pylist(), table["active_power_kW"].to_pylist()):
        if p is None:
            continue
        # "YYYY-MM-DD hh:mm:ss" → the quarter hour's start, "YYYY-MM-DDThh:mm:00".
        minute = int(t[14:16])
        start = f"{t[:10]}T{t[11:14]}{minute - minute % 15:02d}:00"
        sums.setdefault(start, []).append(p)
    kept = 0
    with path.open("w", newline="", encoding="utf-8") as f:
        f.write("timestamp_utc,p_kw\n")
        for start, values in sorted(sums.items()):
            if len(values) == 15:
                f.write(f"{start}Z,{sum(values) / 15:.3f}\n")
                kept += 1
    print(f"{path.name}: {kept} quarter hours", file=sys.stderr)


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    for a in sys.argv[1:]:
        if a.startswith("--feeders="):
            FEEDERS = tuple(int(n) for n in a.removeprefix("--feeders=").split(","))
            if not all(161 <= n <= 200 for n in FEEDERS):
                sys.exit("--feeders: the test split holds feeders 161 to 200")
    if "--weather" in sys.argv[1:]:
        write_weather(Path(args[0]))
    else:
        main(Path(args[0]), "--quarter-hours" in sys.argv[1:])
