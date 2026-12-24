"""Rehearse an installed fmsd from an empty workspace using only the standard library."""

import hashlib
import json
import os
import socket
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit

from review_service import fetch, mcp_client, serving


def rehearse(binary, directory):
    def run(*args, expected=0):
        p = subprocess.run([binary, *args], cwd=directory, capture_output=True, text=True, encoding="utf-8", timeout=30)
        assert p.returncode == expected, (args, p.returncode, p.stdout, p.stderr)
        return p.stdout

    help_text = run("--help")
    for name in ("msb-peer", "msb-identities", "dispatch-demo", "mock-msb"):
        assert name not in help_text
        run(name, "--help", expected=2)

    exports = {}
    for variant in ("baseline", "corrected"):
        name = f"{variant}.json"
        output = run("example", variant, "--out", name)
        data = (directory / name).read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        assert digest in output and "Synthetic" in output
        assert digest in run("example", variant, "--out", f"repeat-{name}")
        exports[variant] = json.loads(data)
        replay = json.loads(run("replay-input", name, "--expect-sha256", digest))
        assert replay["input_sha256"] == digest
        assert json.loads(run("commission", name, "--on", "2026-01-15"))["status"] == "ready"

    protected = directory / "existing.json"
    protected.write_bytes(b"existing operator data")
    run("example", "baseline", "--out", protected.name, expected=1)
    assert protected.read_bytes() == b"existing operator data"

    # One physical observation has two arrivals. All other input facts are identical.
    original = exports["baseline"]
    arrivals = [r for r in original["rows"] if r["id"] == "m-001"]
    assert len(arrivals) == 2
    for row in arrivals:
        reading = row["event"]["reading"]
        assert reading["steuve"] == reading["total"] == 25
        reading.update(steuve=21, total=21)
    assert original == exports["corrected"]

    review = json.loads(run("compare", "baseline.json", "corrected.json", "--json", expected=1))
    first = review["first_difference"]
    assert first["baseline_row"] == first["candidate_row"] == "cycle-1"
    change, = first["changes"]
    assert change["id"] == "bay-1" and change["changed_fields"] == ["limit_kw"]
    assert change["baseline"][0]["decision"]["limit_kw"] == 6.065
    assert change["candidate"][0]["decision"]["limit_kw"] == 4.2


def partial_delivery_demo(binary, directory):
    env = {k: v for k, v in os.environ.items() if k not in ("FMS_REVIEW_TOKEN", "FMS_MSB_DEMO_TOKEN")}
    for flags, diagnostic in [
        (["--demo", "unknown"], "invalid value"),
        (["--demo", "feeder-trends", "--feeder", "Other"], "feeder ID Riverside"),
        (["--demo", "partial-delivery", "--log", "private.jsonl"], "cannot be used with"),
        (["--demo", "partial-delivery", "--bundle", "private.json"], "cannot be used with"),
        (["--log", "private.jsonl"], "FMS_REVIEW_TOKEN"),
        (["--bundle", "private.json"], "FMS_REVIEW_TOKEN"),
        (["--demo", "partial-delivery", "--public-origin", "https://desk.example"], "FMS_REVIEW_TOKEN"),
        (["--demo", "partial-delivery", "--stations", "private.json"], "FMS_REVIEW_TOKEN"),
        (["--bind-all"], "--demo"),
        (["--demo", "partial-delivery", "--bind-all"], "fixed --port"),
        (["--demo", "partial-delivery", "--bind-all", "--public-origin", "https://desk.example"], "cannot be used with"),
    ]:
        result = subprocess.run(
            [binary, "serve", "--port", "0", *flags], cwd=directory, env=env,
            capture_output=True, text=True, encoding="utf-8", timeout=5,
        )
        assert result.returncode and diagnostic in result.stderr, (flags, result.stderr)

    # In a container the demo listens on every interface but answers only to 127.0.0.1:PORT.
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    container = subprocess.Popen(
        [binary, "serve", "--demo", "partial-delivery", "--port", str(port), "--bind-all"],
        cwd=directory, env=env, stderr=subprocess.PIPE, text=True, encoding="utf-8",
    )
    try:
        assert container.stderr.readline().strip() == f"FMS operator workspace at http://127.0.0.1:{port}/"
        assert fetch(f"http://127.0.0.1:{port}/api/v1/feeder", headers={})[0].get_content_type() == "application/json"
        try:
            fetch(f"http://127.0.0.1:{port}/api/v1/feeder", headers={"Host": f"evil.example:{port}"})
            raise AssertionError("a foreign Host reached the demo desk")
        except HTTPError as e:
            assert e.code == 403
    finally:
        container.terminate()
        container.wait(timeout=5)

    server = subprocess.Popen(
        [binary, "serve", "--demo", "partial-delivery", "--port", "0"],
        cwd=directory, env=env, stderr=subprocess.PIPE, text=True, encoding="utf-8",
    )
    try:
        base = server.stderr.readline().strip().removeprefix("FMS operator workspace at ").rstrip("/")
        handoff = server.stderr.readline().strip().removeprefix("Investigate partial delivery at ")
        assert base.startswith("http://127.0.0.1:") and urlsplit(handoff).netloc == urlsplit(base).netloc

        def read(path):
            return json.loads(fetch(base + path, headers={})[1])

        feeder = read("/api/v1/feeder")
        source, model = feeder["source"], feeder["model"]
        assert source["source_mode"] == "Recorded demo · synthetic partial delivery"
        assert source["integrity"] == "Bundled evidence head and feeder model verified"
        assert handoff == f'{base}/incidents/{feeder["featured_incident"]}?head={source["head"]}&input=log'
        assert fetch(handoff, headers={})[0].get_content_type() == "text/html"
        assert model["grid"]["transformer"]["rating"] == 26
        assert (model["premises_count"], model["device_count"]) == (2, 3)
        assert model["configuration"]["max_switch_share"] == 1 and model["configuration"]["max_data_age_seconds"] == 1
        sites = read("/api/v1/premises")["page"]["items"]
        owners = {t["id"]: t["resource"] for site in sites for t in site["targets"]}
        assert owners == {"ems-1": "C1137355923", "ems-2": "C1137355949"}
        rpc = mcp_client(base, auth={})

        def call(name, args):
            return rpc("tools/call", {"name": name, "arguments": args})["structuredContent"]

        assert call("get_feeder", {}) == feeder
        opening = read("/api/v1/incidents/" + feeder["featured_incident"])
        assert opening == call("get_incident", {"id": feeder["featured_incident"]})
        assert opening["incident"]["outcome"] == "Refused" and opening["command"]["target"] == "ems-1"
        ticks = opening["feeder_response"]["ticks"]
        assert [p["total_kw"] for p in ticks] == [35, 30.2]
        assert ticks[0]["targets"][0]["incident"] == feeder["featured_incident"]
        orders = set()
        for target, stage in zip(ticks[0]["targets"], ["reported-failure", "reported-success"], strict=True):
            receipt = target["peer_receipt"]
            page = read(f'/api/v1/incidents/{receipt["incident"]}?offset={receipt["offset"]}')
            event, = [r["event"] for r in page["records"] if r["seq"] == receipt["seq"]]
            assert event["stage"] == stage and event["resource"] == owners[target["connection"]]
            assert event["order_reference"] == page["development_receipts"][0]["order_reference"]
            if stage == "reported-failure":
                assert event["refusal_reason"] == "unable"
            orders.add(event["order_reference"])
        assert len(orders) == 2
        assert not list(directory.iterdir())
    finally:
        server.terminate()
        server.wait(timeout=10)
        server.stderr.close()


def feeder_trends_demo(binary, directory):
    export = directory / "riverside.json"
    subprocess.run([binary, "example", "feeder-trends", "--out", export], check=True, capture_output=True)
    with serving("--demo", "feeder-trends") as demo, serving("--bundle", str(export)) as replay:
        def compare(path):
            series = json.loads(fetch(demo + path)[1])
            assert series == json.loads(fetch(replay + path)[1])
            return series

        assert json.loads(fetch(demo + "/api/v1/feeder")[1])["source"]["has_plant_reviews"]
        assert not json.loads(fetch(replay + "/api/v1/feeder")[1])["source"]["has_plant_reviews"]
        assert {p["id"] for p in json.loads(fetch(demo + "/api/v1/plants")[1])["plants"]} == {"PV-17", "BESS-04"}
        for path in ("/plant-check", "/api/v1/plants", "/api/v1/plant-check"):
            try:
                fetch(replay + path)
            except HTTPError as err:
                assert err.code == 404
            else:
                raise AssertionError(f"private feeder exposed {path}")
        directory_view = compare("/api/v1/trends")
        assert directory_view["feeder"] == "Riverside"
        assert directory_view["input_sha256"] == hashlib.sha256(export.read_bytes()).hexdigest()
        site = compare("/api/v1/trends/series?source=premises-meter&kind=connection&target=H1")
        station = compare("/api/v1/trends/series?source=station-meter&kind=asset&target=T1")
        assert (site["total"], station["total"]) == (21, 24)
        rows = {row["id"]: row for row in json.loads(export.read_bytes())["rows"]}
        for trace in (site, station):
            for sample in trace["samples"]:
                row = rows[sample["row_id"]]
                assert sample["arrived_at"] == row["arrived_at"]
                if row["event"]["kind"] == "measurement":
                    assert sample["value"] == row["event"]["reading"]["total"]
                    assert sample["at"] == row["event"]["at"] and sample["status"] == "observed"
                else:
                    assert sample["value"] is None and sample["status"] == "withdrawn"
        site_values = [sample["value"] for sample in site["samples"]]
        assert site_values[3] == 0 and min(v for v in site_values if v is not None) == -11
        assert site_values[9:11] == [None, 2]


def rejected(base, path, expected, **kwargs):
    try:
        fetch(base + path, **kwargs)
    except HTTPError as err:
        assert err.code == expected, (path, err.code, expected)
    else:
        raise AssertionError(f"{path} expected HTTP {expected}")


def plant_check_demo(binary, directory):
    def refuse(flags, diagnostic, token):
        env = {**os.environ, "FMS_REVIEW_TOKEN": token}
        result = subprocess.run([binary, "serve", "--port", "0", *flags], cwd=directory, env=env,
                                capture_output=True, text=True, encoding="utf-8", timeout=8)
        assert result.returncode != 0 and diagnostic in result.stderr, (flags, result.stderr)

    instruction = None
    for demo, outcome, retrieval in [
        ("plant-response", "measured_response", "retrieved"),
        ("plant-no-response", "no_measured_response", "retrieved"),
        ("plant-missing", "incomplete", "unavailable"),
    ]:
        case = directory / f"{demo}.json"
        result = subprocess.run([binary, "example", demo, "--out", case], check=True, capture_output=True, text=True, encoding="utf-8")
        raw = case.read_bytes()
        digest = hashlib.sha256(raw).hexdigest()
        assert digest in result.stdout and "plant-check" in result.stdout
        with serving("--demo", demo) as builtin, serving("--plant-check", str(case), "--expect-sha256", digest) as local:
            headers, body = fetch(local + "/api/v1/plant-check")
            assert headers.get_content_type() == "application/json" and headers.get("Cache-Control") == "no-store"
            check = json.loads(body)
            demo_headers, demo_body = fetch(builtin + "/api/v1/plant-check")
            assert body == demo_body and parse_qs(urlsplit(headers["Content-Location"]).query) == {
                "plant": ["PV-17"], "attempt": [check["evidence"]["id"]],
            }
            canonical = f"/api/v1/plant-check?plant=PV-17&demo={demo.removeprefix('plant-')}"
            assert demo_headers["Content-Location"] == canonical
            assert fetch(builtin + canonical)[1] == body
            rejected(local, canonical, 404)
            rejected(builtin, "/api/v1/plant-check?demo=undefined", 400)
            assert check["input_sha256"] == digest and check["evidence"] == json.loads(raw)
            assert (check["response"], check["retrieval_status"]) == (outcome, retrieval)
            same = check["evidence"]["instruction"]
            if instruction is not None:
                assert same == instruction
            instruction = same
            assert b"/assets/desk.js" in fetch(local + "/")[1]
            assert "/api/v1/plant-check" in json.loads(fetch(local + "/openapi.json")[1])["paths"]
            for path in ("/", "/plant-check", "/api/v1/plant-check", "/api/v1/plants", "/openapi.json", "/assets/desk.js"):
                rejected(local, path, 401, headers={})
            rejected(local, "/api/v1/plant-check", 405, data=b"{}")
            for path in ("/mcp", "/api/v1/incidents", "/api/v1/feeder"):
                rejected(local, path, 404)
        assert case.read_bytes() == raw

    battery = directory / "battery.json"
    subprocess.run([binary, "example", "plant-battery", "--out", battery], check=True, capture_output=True)
    solar = directory / "plant-response.json"
    with serving("--demo", "plant-battery") as demo, serving("--plant-check", str(battery), "--plant-check", str(solar)) as local:
        catalog = json.loads(fetch(local + "/api/v1/plants")[1])["plants"]
        assert {p["id"]: p["kind"] for p in catalog} == {"PV-17": "generation", "BESS-04": "storage"}
        assert all(set(p) == {"id", "name", "kind", "demos"} and not p["demos"] for p in catalog)
        summary = {p["id"]: p for p in json.loads(fetch(demo + "/api/v1/plants")[1])["plants"]}
        assert set(summary["PV-17"]["demos"]) == {"response", "no-response", "missing"}
        assert summary["BESS-04"]["demos"] == ["response"]
        for base in (local, demo):
            default = json.loads(fetch(base + "/api/v1/plant-check")[1])
            assert default["evidence"]["plant"]["id"] == "BESS-04"
            assert default["evidence"]["instruction"]["target_kw"] == -80 and default["response"] == "measured_response"
            assert default["input_sha256"] == hashlib.sha256(battery.read_bytes()).hexdigest()
            explicit = json.loads(fetch(base + "/api/v1/plant-check?plant=PV-17")[1])
            assert explicit["input_sha256"] == hashlib.sha256(solar.read_bytes()).hexdigest()
            rejected(base, "/api/v1/plant-check?plant=not-loaded", 404)
            rejected(base, "/api/v1/plant-check?plant=BESS-04&demo=missing", 404)
        rejected(local, "/api/v1/plants", 401, headers={})
        rejected(local, "/api/v1/plant-check?plant=BESS-04", 401, headers={})

    # Registry IDs can contain URL delimiters and Unicode. Names alone need not be unique.
    alternate = json.loads(battery.read_bytes())
    alt_id = "Speicher / Süd & +04"
    alternate["plant"]["id"] = alternate["instruction"]["plant_id"] = alt_id
    alternate["plant"]["name"] = "Linden solar park"
    extra = directory / "alternate.json"
    extra.write_text(json.dumps(alternate), encoding="utf-8")
    with serving("--plant-check", str(solar), str(extra)) as local:
        summaries = json.loads(fetch(local + "/api/v1/plants")[1])["plants"]
        assert len(summaries) == 2 and {p["name"] for p in summaries} == {"Linden solar park"}
        headers, body = fetch(local + "/api/v1/plant-check?" + urlencode({"plant": alt_id}))
        assert parse_qs(urlsplit(headers["Content-Location"]).query) == {"plant": [alt_id], "attempt": [alternate["id"]]}
        assert json.loads(body)["evidence"]["plant"]["id"] == alt_id
        assert fetch(local + headers["Content-Location"])[1] == body
    # Exercise directory admission in CI; the separate scale rehearsal runs the same API at 10,000.
    fleet = directory / "fleet"
    fleet.mkdir()
    small = json.loads(solar.read_bytes())
    for n in range(56):
        site_id = f"REG-{n:04d}"
        small["id"] = f"check-{site_id}"
        region = "South" if n % 2 == 0 else "North"
        small["plant"].update(id=site_id, name=f"{region} asset {55 - n:04d}")
        small["instruction"]["plant_id"] = site_id
        (fleet / f"{site_id}.json").write_text(json.dumps(small), encoding="utf-8")
    nested = fleet / "nested"
    nested.mkdir()
    (nested / "ignored.json").write_text("outside scope", encoding="utf-8")
    (fleet / "ignored.txt").write_text("outside scope", encoding="utf-8")
    (fleet / "unadmitted.json").symlink_to(battery)
    expected = (fleet / "REG-0055.json").read_bytes()
    with serving("--plant-check-dir", str(fleet)) as local:
        def page(**params):
            return json.loads(fetch(local + "/api/v1/plants?" + urlencode(params))[1])

        first, second, last = (page(offset=n) for n in (0, 25, 50))
        assert (first["total"], first["matched"], first["offset"], first["next_offset"]) == (56, 56, 0, 25)
        assert second["next_offset"] == 50 and last["next_offset"] is None
        rows = first["plants"] + second["plants"] + last["plants"]
        assert len(rows) == len({p["id"] for p in rows}) == 56
        assert rows == sorted(rows, key=lambda p: (p["name"].lower(), p["id"]))
        match = page(q="NORTH generation")
        assert match["matched"] == 28 and len(match["plants"]) == 25
        assert page(q="NORTH generation", offset=25)["matched"] == 28
        assert page(q="missing-id")["plants"] == []
        assert page(q="reg-0055")["plants"][0]["id"] == "REG-0055"
        assert page(offset=900)["plants"] == []
        rejected(local, "/api/v1/plants?q=north&offset=25", 401, headers={})
        rejected(local, "/api/v1/plant-check", 400)
        rejected(local, "/plants", 401, headers={})
        rejected(local, "/api/v1/plant-check?plant=BESS-04", 404)
        (fleet / "REG-0055.json").unlink()
        selected = json.loads(fetch(local + "/api/v1/plant-check?plant=REG-0055")[1])
        assert selected["input_sha256"] == hashlib.sha256(expected).hexdigest()
        assert selected["evidence"]["plant"]["name"] == "North asset 0000"
    refuse(["--plant-check-dir", str(fleet)], "FMS_REVIEW_TOKEN", "")
    refuse(["--plant-check-dir", str(fleet), "--plant-check", str(battery)], "cannot be used with", "test")
    (fleet / "invalid.json").write_text("incomplete input", encoding="utf-8")
    refuse(["--plant-check-dir", str(fleet)], "invalid.json", "test")
    refuse(["--plant-check", str(solar)] * 129, "128", "test")
    refuse(["--plant-check", str(solar), "--plant-check", str(case)], "PV-17", "test")
    refuse(["--plant-check", str(solar), "--plant-check", str(battery), "--expect-sha256", digest], "--expect-sha256", "test")
    malformed = directory / "malformed.json"
    malformed.write_bytes(b"invalid JSON")
    refuse(["--plant-check", str(malformed)], str(malformed), "test")
    refuse(["--plant-check", str(case), "--bundle", str(case)], "cannot be used with", "test")
    refuse(["--plant-check", str(case)], "FMS_REVIEW_TOKEN", "")
    refuse(["--plant-check", str(case), "--expect-sha256", "0" * 64], "anchor mismatch", "test")
    refuse(["--demo", "plant-response", "--feeder", "Unrelated feeder"], "require a feeder workspace", "")
    bad = directory / "large.json"
    bad.write_bytes(b" " * (1024 * 1024 + 1))
    refuse(["--plant-check", str(bad)], "1 MiB", "test")


def plant_retest_demo(binary, directory):
    fleet = directory / "attempts"
    fleet.mkdir()
    files = {"linden-no-response": fleet / "z-first.json", "linden-retest": fleet / "a-second.json"}
    for attempt, example in (("linden-no-response", "plant-no-response"), ("linden-retest", "plant-retest")):
        result = subprocess.run([binary, "example", example, "--out", files[attempt]], capture_output=True,
                                check=True, text=True, encoding="utf-8")
        assert hashlib.sha256(files[attempt].read_bytes()).hexdigest() in result.stdout
    originals = {attempt: path.read_bytes() for attempt, path in files.items()}
    history_url = "/api/v1/plant-attempts?plant=PV-17"
    with serving("--plant-check-dir", str(fleet)) as local:
        rejected(local, history_url, 401, headers={})
        plants = json.loads(fetch(local + "/api/v1/plants")[1])
        assert plants["total"] == 1 and plants["plants"][0]["attempt_count"] == 2
        by_order = json.loads(fetch(local + "/api/v1/plants?" + urlencode({"q": "wo-2026-017 generation"}))[1])
        assert by_order["matched"] == 1 and [p["id"] for p in by_order["plants"]] == ["PV-17"]
        rejected(local, "/api/v1/plants?q=WO-2026-017", 401, headers={})
        headers, body = fetch(local + history_url)
        assert headers["Cache-Control"] == "no-store"
        history = json.loads(body)
        assert history["plant"] == {"id": "PV-17", "name": "Linden solar park", "kind": "generation"}
        attempts = history["attempts"]
        assert [a["id"] for a in attempts] == ["linden-retest", "linden-no-response"]
        assert [a["purpose"] for a in attempts] == ["retest", "annual_check"]
        assert [a["response"] for a in attempts] == ["measured_response", "no_measured_response"]
        assert all(a["retrieval_status"] == "retrieved" and a["work_order"] == "WO-2026-017" for a in attempts)
        assert attempts[0]["dispatched_at"] > attempts[1]["dispatched_at"]
        rejected(local, "/api/v1/plant-check?plant=PV-17", 409)
        for a in attempts:
            raw = originals[a["id"]]
            url = "/api/v1/plant-check?" + urlencode({"plant": "PV-17", "attempt": a["id"]})
            headers, body = fetch(local + url)
            assert headers["FMS-Attempt-Count"] == "2" and headers["Content-Location"] == url
            review = json.loads(body)
            assert review["input_sha256"] == a["input_sha256"] == hashlib.sha256(raw).hexdigest()
            assert review["evidence"] == json.loads(raw)
    # A colleague can reopen the exact earlier attempt after a restart, even if the retest leaves the intake.
    files["linden-retest"].unlink()
    with serving("--plant-check-dir", str(fleet)) as local:
        first = json.loads(fetch(local + "/api/v1/plant-check?plant=PV-17&attempt=linden-no-response")[1])
        assert first["input_sha256"] == hashlib.sha256(originals["linden-no-response"]).hexdigest()
        rejected(local, "/api/v1/plant-check?plant=PV-17&attempt=linden-retest", 404)


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        rehearse(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    with TemporaryDirectory() as tmp:
        partial_delivery_demo(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    with TemporaryDirectory() as tmp:
        feeder_trends_demo(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    with TemporaryDirectory() as tmp:
        plant_check_demo(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    with TemporaryDirectory() as tmp:
        plant_retest_demo(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    print("Installed plant checks and retests, feeder trends, partial delivery, examples, no-clobber, commissioning and paired replay checks passed")
