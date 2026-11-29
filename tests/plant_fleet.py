"""Rehearse an authenticated plant lookup, paging and evidence handoff at a chosen fleet size."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from math import ceil
import os
from pathlib import Path
import secrets
import selectors
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from urllib.parse import urlencode
from urllib.request import Request, urlopen


def prepare(binary, work, count, retests=False):
    """Write distinct physical plant IDs, boundaries and meter sources from two installed examples."""
    templates = []
    cases = ("plant-no-response", "plant-retest") if retests else ("plant-response", "plant-battery")
    for case in cases:
        path = work / f"{case}.json"
        subprocess.run([binary, "example", case, "--out", path], capture_output=True, check=True)
        templates.append(json.loads(path.read_bytes()))
    inputs = work / "plants"
    inputs.mkdir()
    size = 0
    for i in range(count):
        plant_id = f"REG-{i:05d}"
        attempts = templates if retests else [templates[i % 2]]
        for doc in attempts:
            plant = doc["plant"]
            plant.update(id=plant_id, name=f"District {i % 40:02d} plant {i:05d}",
                         boundary=plant_id + "-POI", meter_source=plant_id + "-M", control_path=plant_id + "-RTU")
            doc["id"] = plant_id + ("-retest" if doc["purpose"] == "retest" else "-annual")
            if retests:
                doc["work_order"] = f"WO-{i:05d}"
            doc["instruction"].update(plant_id=plant_id, control_path=plant["control_path"])
            for row in doc["readings"]:
                row.update(source=plant["meter_source"], boundary=plant["boundary"])
            raw = json.dumps(doc, separators=(",", ":")).encode()
            (inputs / (doc["id"] + ".json")).write_bytes(raw)
            size += len(raw)
    return inputs, size


def percentile(samples, fraction):
    ordered = sorted(samples)
    return round(ordered[ceil(len(ordered) * fraction) - 1], 2)


def exercise(binary, count, clients, requests, retests=False):
    with TemporaryDirectory(prefix="fms-fleet-") as folder:
        inputs, size = prepare(binary, Path(folder), count, retests)
        token = secrets.token_urlsafe(24)
        start = perf_counter()
        with subprocess.Popen([binary, "serve", "--plant-check-dir", inputs, "--port", "0"],
                              env={**os.environ, "FMS_REVIEW_TOKEN": token}, stderr=subprocess.PIPE) as server:
            try:
                with selectors.DefaultSelector() as selector:
                    selector.register(server.stderr, selectors.EVENT_READ)
                    if not selector.select(120):
                        raise RuntimeError("Plant desk did not announce a URL within 120 seconds")
                banner = server.stderr.readline().decode().strip()
                if not banner.startswith("FMS operator workspace at http://127.0.0.1:"):
                    raise RuntimeError(f"Failed to start the plant desk: {banner}")
                base = banner.split()[-1].rstrip("/")
                startup = perf_counter() - start

                def read(path, **params):
                    url = base + path + "?" + urlencode(params)
                    req = Request(url, headers={"Authorization": f"Bearer {token}"})
                    with urlopen(req, timeout=15) as res:
                        body = res.read()
                    return json.loads(body), len(body)

                first, first_bytes = read("/api/v1/plants")
                assert first["total"] == first["matched"] == count
                assert len(first["plants"]) == min(count, 25)
                last_offset = (count - 1) // 25 * 25
                last, _ = read("/api/v1/plants", offset=last_offset)
                assert last["offset"] == last_offset and len(last["plants"]) == count - last_offset
                assert last["next_offset"] is None
                if last_offset:
                    first_ids = {plant["id"] for plant in first["plants"]}
                    assert first_ids.isdisjoint(plant["id"] for plant in last["plants"])

                def lookup(i):
                    index = (i * 7919) % count
                    plant_id = f"REG-{index:05d}"
                    original = plant_id + "-annual"
                    wanted = sha256((inputs / (original + ".json")).read_bytes()).hexdigest()
                    query = f"WO-{index:05d}" if retests else plant_id
                    started = perf_counter()
                    hits, _ = read("/api/v1/plants", q=query)
                    assert hits["matched"] == len(hits["plants"]) == 1 and hits["plants"][0]["id"] == plant_id
                    selection = {"plant": plant_id}
                    if retests:
                        history, _ = read("/api/v1/plant-attempts", plant=plant_id)
                        assert history["plant"]["id"] == plant_id and hits["plants"][0]["attempt_count"] == 2
                        newest, earlier = history["attempts"]
                        assert newest["purpose"] == "retest" and newest["response"] == "measured_response"
                        assert earlier["id"] == original and earlier["response"] == "no_measured_response"
                        assert earlier["input_sha256"] == wanted and newest["work_order"] == earlier["work_order"] == query
                        selection["attempt"] = earlier["id"]
                    review, _ = read("/api/v1/plant-check", **selection)
                    assert review["input_sha256"] == wanted and review["evidence"]["plant"]["id"] == plant_id
                    return (perf_counter() - started) * 1000

                with ThreadPoolExecutor(max_workers=clients) as pool:
                    timings = list(pool.map(lookup, range(requests)))
                result = dict(plants=count, recordings=count * (2 if retests else 1), input_bytes=size, clients=clients, lookups=len(timings),
                              startup_seconds=round(startup, 3), first_page_bytes=first_bytes,
                              search_and_open_p50_ms=percentile(timings, .5),
                              search_and_open_p95_ms=percentile(timings, .95))
                if sys.platform.startswith(("linux", "darwin")) and shutil.which("ps"):
                    rss = subprocess.check_output(["ps", "-o", "rss=", "-p", str(server.pid)])
                    result["sampled_server_rss_mib"] = round(int(rss) / 1024, 1)
                return result
            finally:
                server.terminate()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--plants", type=int)
    parser.add_argument("--retests", action="store_true", help="Find a work order and reopen the original of two dated attempts")
    parser.add_argument("--clients", type=int, default=8)
    parser.add_argument("--lookups", type=int, default=400)
    args = parser.parse_args()
    maximum = 5000 if args.retests else 10_000
    count = maximum if args.plants is None else args.plants
    if not (1 <= count <= maximum and 1 <= args.clients <= 64 and args.lookups > 0):
        parser.error(f"Use 1–{maximum:,} plants, 1–64 clients and a positive lookup count")
    print(json.dumps(exercise(args.binary.resolve(strict=True), count, args.clients, args.lookups, args.retests), indent=2))
