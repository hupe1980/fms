#!/usr/bin/env python3
"""Cut the FeederBW excerpt that `fms bench feeder` is tested on.

FeederBW (Treutlein et al., Sci Data 13, 1283, 2026; Zenodo record 19550073; CC BY 4.0) holds
two years of 1-minute feeder-head measurements of 200 Netze BW feeders. This reads only the
needed parquet members of the test-split archive with HTTP range requests (no 1.7 GB download)
and writes, per feeder, `F<n>.csv` with `timestamp_utc,p_kw`, plus the feeders' metadata rows.

    uv run --with pyarrow python -I scripts/feederbw-excerpt.py crates/fms/tests/data/feederbw
"""

import csv
import io
import sys
import urllib.request
import zipfile
from pathlib import Path

import pyarrow.compute as pc
import pyarrow.parquet as pq

RECORD = "https://zenodo.org/api/records/19550073/files"
ARCHIVE = f"{RECORD}/feeder_measurement_data_161-200.zip/content"
METADATA = f"{RECORD}/feeder_metadata.csv/content"
FEEDERS = (168, 184, 190)  # the test-split feeders with the most heat-pump and charging capacity
FIRST, LAST = "2025-01-12 23:00:00", "2025-01-19 22:59:00"  # a winter week, Berlin 13–19 January


class Remote(io.RawIOBase):
    """A seekable view of a remote file, read with HTTP range requests."""

    def __init__(self, url: str):
        head = urllib.request.urlopen(urllib.request.Request(url, method="HEAD"), timeout=60)
        self.url, self.size, self.pos = head.url, int(head.headers["Content-Length"]), 0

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
        data = urllib.request.urlopen(request, timeout=120).read()
        buffer[: len(data)] = data
        self.pos += len(data)
        return len(data)


def main(out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    rows = list(csv.DictReader(io.TextIOWrapper(urllib.request.urlopen(METADATA, timeout=60), encoding="utf-8")))
    with (out / "metadata.csv").open("w", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(r for r in rows if int(r["feeder"]) in FEEDERS)
    archive = zipfile.ZipFile(io.BufferedReader(Remote(ARCHIVE), buffer_size=1 << 22))
    for feeder in FEEDERS:
        member = next(n for n in archive.namelist() if n.endswith(f"/feeder_{feeder}.parquet"))
        table = pq.read_table(io.BytesIO(archive.read(member)), columns=["timestamp_UTC", "active_power_kW"])
        ts = table["timestamp_UTC"]
        table = table.filter(pc.and_(pc.greater_equal(ts, FIRST), pc.less_equal(ts, LAST))).sort_by("timestamp_UTC")
        with (out / f"F{feeder}.csv").open("w", newline="", encoding="utf-8") as f:
            f.write("timestamp_utc,p_kw\n")
            for t, p in zip(table["timestamp_UTC"].to_pylist(), table["active_power_kW"].to_pylist()):
                if p is not None:
                    f.write(f"{t.replace(' ', 'T')}Z,{p:.3f}\n")
        print(f"F{feeder}: {table.num_rows} minutes", file=sys.stderr)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
