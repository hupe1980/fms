"""Exercise a reference-day bundle against two fresh, tenant-scoped Chronix stores."""

import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def check(binary, directory, points, expected):
    url = f"http://127.0.0.1:{port()}"
    keys = {tenant: secrets.token_hex(32) for tenant in ("first", "second")}
    config = directory / "server.toml"
    config.write_text("[server]\nmulti_tenancy = true\n" + "".join(
        f'[[auth.api_keys]]\nname = "{name}"\nkey = "$REPLAY_{name}"\nnamespaces = ["{name}"]\n'
        for name in keys
    ))
    keys["setup"] = secrets.token_hex(32)
    with config.open("a") as setup:
        setup.write('[[auth.api_keys]]\nname = "setup"\nkey = "$REPLAY_setup"\n'
                    'admin = true\nnamespaces = ["default", "first", "second"]\n')
    cmd = [binary, "--config", str(config), "--data-dir", str(directory / "data"),
           "--bind", url.removeprefix("http://"), "--grpc-bind", f"127.0.0.1:{port()}",
           "--flight-bind", "127.0.0.1:0"]
    env = {**os.environ, **{f"REPLAY_{name}": key for name, key in keys.items()}}
    with subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL) as server:
        try:
            for _ in range(200):
                if server.poll() is not None:
                    raise RuntimeError("chronixd exited before readiness")
                try:
                    with urlopen(url + "/ready", timeout=1):
                        break
                except URLError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("chronixd readiness timed out")

            def request(path, tenant, body, content_type, namespace=None):
                headers = {"Authorization": "Bearer " + keys[tenant],
                           "X-Namespace": namespace or tenant, "Content-Type": content_type}
                with urlopen(Request(url + path, body, headers), timeout=15) as response:
                    return response.read()

            for tenant in ("first", "second"):
                request("/api/v1/namespaces", "setup", json.dumps({"name": tenant}).encode(),
                        "application/json", namespace="default")
            query = json.dumps({"query": "SELECT count(*), sum(baseline_congested)*5, "
                                "sum(controlled_congested)*5, sum(commands) FROM fms_reference"}).encode()
            for tenant, data in [("first", points), ("second", points.splitlines()[0] + b"\n")]:
                request("/write?precision=ns&backfill=true", tenant, data, "text/plain")
            request("/write?precision=ns&backfill=true", "first", points, "text/plain")
            for tenant, total in [("first", expected), ("second", [1, *first_totals(points)])]:
                result = json.loads(request("/api/v1/chronix/sql", tenant, query, "application/json"))
                if result["rows"] != [total] or result["truncated"]:
                    raise ValueError(f"{tenant}: expected {total}, received {result}")
            fields = ["baseline_loading_pct", "controlled_loading_pct", "baseline_min_pu",
                      "controlled_min_pu", "baseline_congested", "controlled_congested", "commands"]
            chart_query = json.dumps({"query": "SELECT _time, " + ", ".join(fields) +
                                      " FROM fms_reference ORDER BY _time"}).encode()
            chart = json.loads(request("/api/v1/chronix/sql", "first", chart_query, "application/json"))
            rows = []
            for line in points.decode().splitlines():
                _, values, timestamp = line.split()
                sample = dict(pair.split("=") for pair in values.split(","))
                rows.append([int(timestamp), *(float(sample[key].removesuffix("i")) for key in fields)])
            if chart["truncated"] or chart["rows"] != rows:
                raise ValueError(f"Ordered SQL chart differs from export. First returned row: {chart['rows'][:1]}")
            try:
                request("/api/v1/chronix/sql", "second", query, "application/json", namespace="first")
            except HTTPError as exc:
                if exc.code != 403:
                    raise
            else:
                raise RuntimeError("cross-tenant SQL request succeeded")
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()


def first_totals(points):
    fields = dict(pair.split("=") for pair in points.decode().splitlines()[0].split()[1].split(","))
    return [int(fields[key].removesuffix("i")) * factor for key, factor in
            [("baseline_congested", 5), ("controlled_congested", 5), ("commands", 1)]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--chronixd", default="chronixd")
    args = parser.parse_args()
    report = json.loads((args.bundle / "report.json").read_text())
    expected = [288, report["without"]["congested_minutes"], report["with"]["congested_minutes"],
                sum(report["commands"].values()) + report["retries"]]
    points = (args.bundle / "telemetry.lp").read_bytes()
    for _ in range(2):
        with tempfile.TemporaryDirectory(prefix="fms-replay-") as directory:
            check(args.chronixd, Path(directory), points, expected)
    print(f"Rebuilt twice with scoped SQL reads: {expected[0]} points, "
          f"{expected[1]:g} → {expected[2]:g} congested minutes, {expected[3]} commands.")


if __name__ == "__main__":
    try:
        main()
    except HTTPError as error:
        raise SystemExit(f"Chronix HTTP {error.code}: {error.read().decode()}") from error
