"""Black-box release checks for the operator UI, REST, MCP and signed handoff."""
import base64
import copy
from datetime import datetime, timedelta, timezone
import hashlib
from contextlib import contextmanager
import http.server
import json
import os
import signal
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "services/fmsd/examples"))
from leitstelle import Receiver, verify

BIN = Path(sys.argv[1]).resolve()
SERVICE = ROOT / "services/fmsd"
MIXED_FEEDER = ROOT / "crates/fms-adapters/fixtures/mixed-feeder.json"
KEY = os.urandom(32)
ENV = {**os.environ, "FMS_REVIEW_TOKEN": "local-test", "FMS_WEBHOOK_SECRET": "whsec_" + base64.b64encode(KEY).decode()}
AUTH = {"Authorization": "Bearer local-test"}


@contextmanager
def serving(*args):
    proc = subprocess.Popen([BIN, "serve", "--port", "0", *args], env=ENV,
                            stderr=subprocess.PIPE, text=True, encoding="utf-8")
    try:
        line = proc.stderr.readline()
        if "http://" not in line:
            raise RuntimeError(line)
        yield line.split()[-1].rstrip("/")
    finally:
        proc.terminate()
        proc.wait(timeout=10)
        proc.stderr.close()


def fetch(url, headers=None, data=None):
    request = urllib.request.Request(url, headers=AUTH if headers is None else headers, data=data)
    with urllib.request.urlopen(request, timeout=8) as r:
        return r.headers, r.read()


def mcp_client(base, auth=None):
    headers = dict(AUTH if auth is None else auth)
    headers.update({"Accept": "application/json, text/event-stream", "Content-Type": "application/json"})

    def rpc(method, params, notify=False, expect_error=False):
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            msg["id"] = 1
        response, body = fetch(base + "/mcp", headers, json.dumps(msg).encode())
        if response.get("Mcp-Session-Id"):
            headers["Mcp-Session-Id"] = response["Mcp-Session-Id"]
        if notify:
            return
        if response.get_content_type() == "text/event-stream":
            body = next(line[6:] for line in body.splitlines() if line.startswith(b"data: {"))
        return json.loads(body)["error" if expect_error else "result"]

    init = rpc("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                              "clientInfo": {"name": "release-check", "version": "1"}})
    headers["MCP-Protocol-Version"] = init["protocolVersion"]
    rpc("notifications/initialized", {}, True)
    return rpc


def check_reads(base, source=None):
    def get(path):
        return json.loads(fetch(base + path)[1])
    page = get("/api/v1/incidents")
    assert len(page["items"]) == min(25, page["source"]["incident_count"])
    if page["next_offset"] is not None:
        assert page["items"] != get("/api/v1/incidents?offset=25")["items"]
    item = page["items"][0]
    path = "/incidents/" + item["id"]
    assert b"/assets/desk.js" in fetch(base + path)[1]
    if source:
        records = [json.loads(line) for line in source.read_text(encoding="utf-8").splitlines()]
        assert page["source"]["head"] == records[-1]["hash"]
        original = records[item["opened"] - 1]
        assert original["hash"] == item["id"]
        assert original == get("/api/v1" + path)["records"][0]
    assert get("/openapi.json") == json.loads((SERVICE / "openapi.json").read_text(encoding="utf-8"))
    traced, _ = fetch(base + "/api/v1/feeder", {**AUTH, "traceparent": "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"})
    response = traced["traceresponse"].split("-")
    assert response[1] == "4bf92f3577b34da6a3ce929d0e0e4736" and response[2] != "00f067aa0ba902b7", traced["traceresponse"]
    assert "traceresponse" not in fetch(base + "/api/v1/feeder")[0], "no trace, none started"
    # AUT-1: every MCP tool has an operation that declares its autonomy level; D3 keeps fms below `act`.
    levels = {op["x-mcp"]["tool"]: op["x-mcp"]["level"] for ops in get("/openapi.json")["paths"].values() for op in ops.values() if "x-mcp" in op}
    tools = json.loads((SERVICE / "contracts/mcp-tools.json").read_text(encoding="utf-8"))["tools"]
    assert sorted(levels) == sorted(t["name"] for t in tools) and set(levels.values()) <= {"read", "propose"}, levels
    assert all(t["annotations"]["readOnlyHint"] for t in tools if levels[t["name"]] == "read")
    for private in ["/", "/incidents", "/master-data", "/configuration", "/control-profile", "/api/v1/feeder", "/api/v1/premises", path, "/api/v1/incidents", "/mcp", "/api/v1/replay/coverage", "/api/v1/trends", "/api/v1/trends/series", "/openapi.json", "/assets/desk.js", "/assets/desk.css"]:
        try:
            fetch(base + private, {})
        except urllib.error.HTTPError as e:
            assert e.code == 401
        else:
            raise AssertionError("missing access gate for " + private)
    for unavailable in ("/api/v1/replay/coverage", "/api/v1/trends", "/api/v1/trends/series?source=m&kind=asset&target=T1"):
        try:
            get(unavailable)
        except urllib.error.HTTPError as e:
            assert e.code == 404
        else:
            raise AssertionError("observations inferred from output-only evidence")
    for directory_path in ("/stations", "/api/v1/stations"):
        try:
            get(directory_path)
        except urllib.error.HTTPError as err:
            assert err.code == 404
        else:
            raise AssertionError("unexpected directory: " + directory_path)
    rpc = mcp_client(base)
    unavailable = rpc("tools/call", {"name": "list_stations", "arguments": {}}, expect_error=True)
    assert "not configured" in unavailable["message"]
    assert rpc("tools/list", {}) == json.loads((SERVICE / "contracts/mcp-tools.json").read_text(encoding="utf-8"))
    feeder = get("/api/v1/feeder")
    assert feeder["source"]["head"] == page["source"]["head"]
    assert sum(feeder["activity"].values()) == page["source"]["incident_count"]
    assert rpc("tools/call", {"name": "get_feeder", "arguments": {}})["structuredContent"] == feeder
    if source:
        assert feeder["model"] is None
        try:
            get("/api/v1/premises")
        except urllib.error.HTTPError as e:
            assert e.code == 404
        else:
            raise AssertionError("invented master data for an evidence log")
    else:
        model = feeder["model"]
        first = get("/api/v1/premises")["page"]
        assert model["premises_count"] == first["total"] == sum(model["premises_by_node"].values())
        assert len(first["items"]) == first["next_offset"] == 25
        second = get("/api/v1/premises?offset=25")["page"]
        assert not ({s["id"] for s in first["items"]} & {s["id"] for s in second["items"]})
        site = get("/api/v1/premises?q=h405C")
        assert [s["id"] for s in site["page"]["items"]] == ["H405c"]
        assert rpc("tools/call", {"name": "list_premises", "arguments": {"q":"h405C"}})["structuredContent"] == site
        for premises, expected in [("H405c", ["H405c"]), ("H405", []), ("h405c", [])]:
            exact = get("/api/v1/premises?premises=" + premises)
            assert [s["id"] for s in exact["page"]["items"]] == expected
            assert rpc("tools/call", {"name": "list_premises", "arguments": {"premises": premises}})["structuredContent"] == exact
    for tool, args, expected in [("list_incidents", {}, page), ("list_incidents", {"q":"confirmed"}, get("/api/v1/incidents?q=confirmed")), ("get_incident", {"id": item["id"]}, get("/api/v1" + path))]:
        assert rpc("tools/call", {"name": tool, "arguments": args})["structuredContent"] == expected
    check_explanation(base, get, rpc, page)


def check_explanation(base, get, rpc, page):
    """explain_limit is declared read; it and its REST route sit behind the gate and copy the record's numbers."""
    levels = {op["x-mcp"]["tool"]: op["x-mcp"]["level"] for ops in get("/openapi.json")["paths"].values() for op in ops.values() if "x-mcp" in op}
    assert levels["explain_limit"] == "read", levels
    for item in page["items"]:
        explanation = get("/api/v1/incidents/" + item["id"] + "/explanation")
        assert rpc("tools/call", {"name": "explain_limit", "arguments": {"incident": item["id"]}})["structuredContent"] == explanation
        assert explanation["incident"] == item["id"] and explanation["de"] and len(explanation["de"]) == len(explanation["en"])
        command = get("/api/v1/incidents/" + item["id"])["command"]
        assert explanation["explained"] == (command is not None), explanation
        if command:
            assert (explanation["limit_kw"], explanation["floor"]["kw"], explanation["rule_set"], explanation["valid_until"]) == (
                command["limit_kw"], command["floor_kw"], command["rule_set"], command["valid_until"])
            assert (explanation["constraint"]["estimate"], explanation["constraint"]["sd"], explanation["constraint"]["threshold"]) == (
                command["estimate"], command["sd"], command["threshold"])
            assert explanation["floor"]["calculation"] == (command["assignment"] or {}).get("calculation")
    for missing in ("/api/v1/incidents/no-such-incident/explanation",):
        try:
            get(missing)
        except urllib.error.HTTPError as e:
            assert e.code == 404
        else:
            raise AssertionError("explained an unknown incident")
    unknown = rpc("tools/call", {"name": "explain_limit", "arguments": {"incident": "no-such-incident"}}, expect_error=True)
    assert "Unknown incident" in unknown["message"]
    try:
        fetch(base + "/api/v1/incidents/" + page["items"][0]["id"] + "/explanation", {})
    except urllib.error.HTTPError as e:
        assert e.code == 401
    else:
        raise AssertionError("missing access gate for the explanation")


def check_trend_replay(folder):
    """A bounded per-channel query keeps late, missing and invalid data distinct from measured kW."""
    bundle = json.loads(MIXED_FEEDER.read_text(encoding="utf-8"))
    bundle["grid"]["transformer"]["id"] = "H1"  # Same label in two electrical namespaces.
    start = datetime(2026, 1, 1, tzinfo=timezone.utc)

    def stamp(second):
        return (start + timedelta(seconds=second)).strftime("%Y-%m-%dT%H:%M:%SZ")

    def reading(second, kind, kw, source="rtu", clock=None):
        at = stamp(second if clock is None else clock)
        return {"id": f"m-{second}", "feeder": bundle["feeder"], "arrived_at": stamp(second),
                "event": {"kind": "measurement", "source": source, "at": at,
                          "reading": {"kind": kind, kind: "H1", "total": kw}}}

    rows = [reading(i, "connection", 0) for i in range(121)]
    rows += [reading(121, "connection", -4), reading(122, "connection", 100000),
             reading(123, "asset", -4), reading(124, "connection", 7, "other", clock=120)]
    rows += [{"id": "withdraw", "feeder": bundle["feeder"], "arrived_at": stamp(125),
              "event": {"kind": "withdraw", "observation": {"source": "other", "at": stamp(120),
                                                            "target": {"connection": "H1"}}, "reason": "bad quality"}},
             {"id": "tick", "feeder": bundle["feeder"], "arrived_at": stamp(126), "event": {"kind": "tick"}}]
    bundle["rows"] = rows
    export = folder / "trend.json"
    export.write_text(json.dumps(bundle), encoding="utf-8")
    with serving("--bundle", export) as base:
        directory = json.loads(fetch(base + "/api/v1/trends")[1])
        assert directory["input_sha256"] == hashlib.sha256(export.read_bytes()).hexdigest()
        assert len(directory["channels"]) == 3
        route = base + "/api/v1/trends/series?kind=connection&target=H1&source="
        trace = json.loads(fetch(route + "rtu")[1])
        samples = trace["samples"]
        assert trace["evidence_head"] == directory["evidence_head"] and trace["total"] == 123
        assert len(samples) == 120 and samples[0]["row_id"] == "m-3" and samples[0]["value"] == 0
        assert samples[-2]["value"] == -4 and samples[-1]["value"] is None and samples[-1]["status"] == "rejected"
        other = json.loads(fetch(route + "other")[1])["samples"]
        assert other[0]["value"] == 7 and other[0]["at"] == stamp(120) and other[0]["arrived_at"] == stamp(124)
        assert other[1] == {"row_id": "withdraw", "value": None, "status": "withdrawn",
                            "at": stamp(125), "arrived_at": stamp(125)}
        for url, code in [(route + "unknown", 404), (base + "/api/v1/trends/series?target=H1", 400)]:
            try:
                fetch(url)
            except urllib.error.HTTPError as e:
                assert e.code == code
            else:
                raise AssertionError("invalid series selection yielded a result")

    bundle["rows"] = [rows[-1]]  # Model and tick without an observation source.
    export.write_text(json.dumps(bundle), encoding="utf-8")
    with serving("--bundle", export) as base:
        assert json.loads(fetch(base + "/api/v1/trends")[1])["channels"] == []


def check_replay_coverage(folder):
    """FR-004 / SR-002. Compare estimators' tick classifications across the public read interfaces."""
    bundle = json.loads(MIXED_FEEDER.read_text(encoding="utf-8"))
    site = bundle["connections"][0]
    book_only = {**site["devices"][0], "id": "Store-old", "kind":"night-storage", "commissioned":"2001-01-01",
                 "participation":{"basis":"legacy", "reduced_charge":True, "evidence":"private-register-ref"}}
    bundle["connections"].append({**site, "id": "H2", "devices": [book_only], "targets": []})
    bundle["grid"]["transformer"]["rating"] = 1000
    export = folder / "coverage.json"

    def row(id_, clock, reading=None):
        at = "2026-01-15T17:" + clock + "Z"
        event = {"kind": "tick"} if reading is None else {
            "kind": "measurement", "source": "gateway", "at": at, "reading": reading}
        return {"id": id_, "feeder": bundle["feeder"], "arrived_at": at, "event": event}

    def run():
        export.write_text(json.dumps(bundle), encoding="utf-8")
        return json.loads(subprocess.check_output([BIN, "replay-input", export], timeout=30))

    bundle["rows"] = [
        row("meter", "00:00", {"kind": "connection", "connection": "H1", "total": 6}),
        row("transformer", "00:01", {"kind": "asset", "asset": "T1", "total": 8}),
        row("first", "00:02"),
    ]
    quiet = run()
    assert quiet["records"] == 0 and quiet["coverage"]["ticks"] == 1
    assert quiet["coverage"]["evidence_head"] == quiet["evidence_head"]
    assert quiet["coverage"]["premises"]["H1"]["measured"] == 1
    assert quiet["coverage"]["premises"]["H2"]["reconciled"] == 1
    with serving("--bundle", export) as base:
        page = json.loads(fetch(base + "/api/v1/incidents")[1])
        assert page["items"] == [] and page["source"]["last_event"] is None
        catalog = json.loads(fetch(base + "/api/v1/feeder")[1])
        assert catalog["model"]["device_count"] == 4 and catalog["activity"] == {}
        stored = json.loads(fetch(base + "/api/v1/premises?q=Store-old&node=bus")[1])
        h2, = stored["page"]["items"]
        assert h2["id"] == "H2" and not h2["targets"] and h2["devices"][0]["kind"] == "night storage"
        assert "private-register-ref" not in json.dumps(stored)
        assert page["source"]["last_tick_at"] == quiet["coverage"]["last_tick_at"]
        assert json.loads(fetch(base + "/api/v1/replay/coverage")[1]) == quiet["coverage"]
        rpc = mcp_client(base)
        result = rpc("tools/call", {"name": "get_replay_coverage", "arguments": {}})
        assert result["structuredContent"] == quiet["coverage"]
        try:
            fetch(base + "/api/v1/replay/coverage", {})
        except urllib.error.HTTPError as e:
            assert e.code == 401
        else:
            raise AssertionError("anonymous coverage read")

    # A rejected station channel shares a gateway with the accepted household meter.
    # That independent meter remains fresh through exactly five minutes.
    bundle["rows"].extend([
        row("bad-station", "02:00", {"kind": "asset", "asset": "T1", "total": 100000}),
        row("second", "02:01"), row("second", "02:01"), row("third", "05:00"), row("fourth", "05:01"),
    ])
    report = run()
    c = report["coverage"]
    assert report["duplicate_rows"] == 1 and len(report["rejections"]) == 1
    assert c["input_sha256"] == report["input_sha256"]
    assert (c["ticks"], c["inactive_ticks"], c["ticks_with_unobserved"]) == (4, 0, 3)
    assert c["first_tick_at"] == bundle["rows"][2]["arrived_at"] and c["last_tick_at"] == bundle["rows"][-1]["arrived_at"]
    assert c["premises"]["H1"] == {"measured": 3, "reconciled": 0, "unobserved": 1,
                                    "first_unobserved": {"number": 4, "at": c["last_tick_at"]}}
    assert c["premises"]["H2"] == {"measured": 0, "reconciled": 1, "unobserved": 3,
                                    "first_unobserved": {"number": 2, "at": bundle["rows"][4]["arrived_at"]}}
    assert run()["coverage"] == c
    # Two faulty channels on one gateway count as one bad cycle. The same
    # gateway reporting bad data on the next cycle does raise an alarm.
    bundle["grid"]["lines"] = [{"id": "L2", "from": "bus", "to": "far", "rating": 100, "r_ohm": 0.01}]
    bundle["connections"][1]["node"] = "far"
    bundle["rows"] = bundle["rows"][:4] + [
        row("bad-line", "02:01", {"kind": "asset", "asset": "L2", "total": 100000}),
        row("bad-cycle-one", "02:02"),
        row("bad-again", "02:03", {"kind": "asset", "asset": "L2", "total": 100000}),
        row("bad-cycle-two", "02:04"),
    ]
    export.write_text(json.dumps(bundle), encoding="utf-8")
    evidence = folder / "coverage.jsonl"
    subprocess.check_output([BIN, "replay-input", export, "--evidence", evidence], timeout=30)
    alarms = [record for record in map(json.loads, evidence.read_text(encoding="utf-8").splitlines())
              if record["event"].get("alarm") == "inconsistent"]
    assert len(alarms) == 1 and alarms[0]["at"] == bundle["rows"][-1]["arrived_at"]

    bundle["rows"] = [row("inactive", "00:00")]
    bundle["rows"][0]["arrived_at"] = "2023-01-01T00:00:00Z"
    c = run()["coverage"]
    assert (c["ticks"], c["inactive_ticks"], c["ticks_with_unobserved"]) == (1, 1, 0)
    assert all(r == {"measured": 0, "reconciled": 0, "unobserved": 0, "first_unobserved": None}
               for r in c["premises"].values())


def check_simultaneous_channels(folder):
    """An identical time and identifier can name a premises and a transformer on one gateway."""
    bundle = json.loads(MIXED_FEEDER.read_text(encoding="utf-8"))
    bundle["rows"] = [row for row in bundle["rows"] if row["id"] != "t-spike"]
    bundle["grid"]["transformer"]["id"] = "H1"
    meter, station = bundle["rows"][:2]
    station["event"]["reading"]["asset"] = "H1"
    path = folder / "channels.json"
    evidence = folder / "channels.jsonl"

    def replay(*args):
        path.write_text(json.dumps(bundle), encoding="utf-8")
        return subprocess.run([BIN, "replay-input", path, *args], capture_output=True, text=True, encoding="utf-8", timeout=30)

    result = replay("--evidence", evidence)
    assert result.returncode == 0, result.stderr
    report = json.loads(result.stdout)
    proposals = report["proposed_limits"]
    assert {p["attempt"] for p in proposals} == {1, 2}
    assert report["duplicate_rows"] == 1 and all(p["input_rows"] == ["m-001", "t-001"] for p in proposals)
    records = [json.loads(line) for line in evidence.read_text(encoding="utf-8").splitlines()]
    expected = [{"source": "smgw-H1", "at": "2026-01-15T17:00:00Z", "target": {kind: "H1"}}
                for kind in ["connection", "asset"]]
    for proposal in proposals:
        assert records[proposal["seq"] - 1]["event"]["reason"]["inputs"] == expected

    with serving("--bundle", path) as base:
        items = json.loads(fetch(base + "/api/v1/incidents?q=bay-1")[1])["items"]
        incident = next(item["id"] for item in items if item["title"] == "Power limit")
        detail = json.loads(fetch(base + "/api/v1/incidents/" + incident)[1])
        rpc = mcp_client(base)
        assert rpc("tools/call", {"name": "get_incident", "arguments": {"id": incident}})["structuredContent"] == detail
        expected_rows = [
            {"id": row["id"], "arrived_at": row["arrived_at"], "source": row["event"]["source"],
             "at": row["event"]["at"], "reading": row["event"]["reading"]}
            for row in (meter, station)
        ]
        assert detail["command"]["input_rows"] == expected_rows

    station["event"]["reading"]["total"] = 100000
    rejected = json.loads(replay().stdout)
    assert len(rejected["rejections"]) == 1 and rejected["proposed_limits"]
    assert all(p["input_rows"] == ["m-001"] for p in rejected["proposed_limits"])

    rejection, = rejected["rejections"]
    assert (rejection["source_row"], rejection["trigger_row"]) == ("t-001", "cycle-1")
    assert rejection["event"]["input"] == expected[1]
    with serving("--bundle", path) as base:
        items = json.loads(fetch(base + "/api/v1/incidents")[1])["items"]
        incident = next(item["id"] for item in items if item["title"] == "Rejected observation")
        detail = json.loads(fetch(base + "/api/v1/incidents/" + incident)[1])
        assert detail["rejection"]["row"]["id"] == "t-001"
        assert detail["rejection"]["row"]["reading"] == station["event"]["reading"]
        assert "standard deviations" in detail["rejection"]["explanation"]
        rpc = mcp_client(base)
        assert rpc("tools/call", {"name": "get_incident", "arguments": {"id": incident}})["structuredContent"] == detail

    # Immediate plausibility rejection happens on arrival, before a decision tick.
    meter["event"]["reading"]["total"] = 100000
    bundle["rows"] = [r for r in bundle["rows"] if r["id"] != "m-001" or r is meter]
    rejected = json.loads(replay().stdout)
    first = rejected["rejections"][0]
    assert first["source_row"] == first["trigger_row"] == "m-001"
    assert first["event"]["input"] == expected[0] and first["event"]["reason"] == "implausible"

    # A distinct row ID cannot claim a second observation for the same typed channel.
    conflicting = {**station, "id": "competing-station"}
    bundle["rows"].insert(2, conflicting)
    output = folder / "ambiguous.jsonl"
    result = replay("--evidence", output)
    assert result.returncode != 0 and "competing-station" in result.stderr and "t-001" in result.stderr
    assert "source, measurement time and reading target" in result.stderr and not output.exists()


def check_export_bounds(folder):
    """Admission limits apply to the raw export, before replay and deduplication."""
    bundle = json.loads((SERVICE / "fixtures/feeder-export.json").read_text(encoding="utf-8"))
    path = folder / "bounded.json"
    out = folder / "out-of-bounds.jsonl"

    def rejected(diagnostic):
        run = subprocess.run([BIN, "replay-input", path, "--evidence", out], capture_output=True, text=True, encoding="utf-8", timeout=5)
        assert run.returncode != 0 and diagnostic in run.stderr and not out.exists()

    # Whitespace padding leaves this a valid JSON document.
    raw = json.dumps(bundle).encode()
    path.write_bytes(raw.ljust(8 * 1024 * 1024 + 1))
    rejected("8 MiB")
    for key, values in [
        ("connections", [bundle["connections"][0]] * 129),
        ("rows", [bundle["rows"][-1]] * 10001),
    ]:
        path.write_text(json.dumps({**bundle, key: values}), encoding="utf-8")
        rejected("one export supports")
    line = {"id": "L1", "from": "bus", "to": "far", "rating": 100, "r_ohm": 0.01}
    path.write_text(json.dumps({**bundle, "grid": {**bundle["grid"], "lines": [line] * 257}}), encoding="utf-8")
    rejected("one export supports")


def check_shadow_intake(folder):
    """FR-001–003, SR-001: exact export identity, virtual-clock replay and source drill-down."""
    export = SERVICE / "fixtures/feeder-export.json"
    fixture = json.loads(export.read_text(encoding="utf-8"))

    def replay(path, *args):
        return subprocess.run([BIN, "replay-input", path, *args], text=True, encoding="utf-8", capture_output=True, timeout=30)

    first = folder / "shadow.jsonl"
    run = replay(export, "--evidence", first)
    assert run.returncode == 0, run.stderr
    report = json.loads(run.stdout)
    digest = hashlib.sha256(export.read_bytes()).hexdigest()
    assert report["input_sha256"] == digest and report["duplicate_rows"] == 1
    # No fresh measurement: below VDE FNN Table 1 with nothing at the station.
    assert report["coverage_changes"][0]["event"]["alarm"] == "not-determinable"
    assert report["coverage_changes"][0]["event"]["required"] == 0.7
    assert report["clock_gaps"][0]["next_tick"] == "cycle-2"
    assert report["observed_responses"] == []
    assert report["proposed_limits"][0]["input_rows"] == ["m-001"]
    assert report["proposed_limits"][0]["limit_kw"] == 8.55
    repeated = folder / "rerun.jsonl"
    assert json.loads(replay(export, "--expect-sha256", digest, "--evidence", repeated).stdout) == report
    original = first.read_bytes()
    events = [json.loads(line)["event"] for line in original.splitlines()]
    assert all(event.get("to") != "confirmed" for event in events)
    assert original == repeated.read_bytes()
    assert replay(export, "--evidence", first).returncode != 0 and first.read_bytes() == original
    private = subprocess.run([BIN, "serve", "--bundle", export], capture_output=True, text=True, encoding="utf-8",
                             env={**ENV, "FMS_REVIEW_TOKEN": ""}, timeout=5)
    assert private.returncode != 0 and "FMS_REVIEW_TOKEN" in private.stderr
    with serving("--bundle", export, "--expect-sha256", digest) as base:
        page = json.loads(fetch(base + "/api/v1/incidents?q=H1")[1])
        assert page["source"]["input_sha256"] == digest and page["source"]["head"] == report["evidence_head"]
        detail = json.loads(fetch(base + "/api/v1/incidents/" + page["items"][0]["id"])[1])
        assert detail["command"]["confirmation"] is None
        try:
            fetch(base + "/api/v1/incidents/" + page["items"][0]["id"], {})
        except urllib.error.HTTPError as err:
            assert err.code == 401
        else:
            raise AssertionError("private source reading accessible without credentials")
        source, = detail["command"]["input_rows"]
        assert source["id"] == "m-001" and source["reading"]["total"] == 11

    path = folder / "changed.json"
    out = folder / "invalid.jsonl"
    for key, value in [("power_unit", "W"), ("topology_revision", ""), ("rule_set", "unknown")]:
        path.write_text(json.dumps({**fixture, key: value}), encoding="utf-8")
        run = replay(path, "--evidence", out)
        assert run.returncode != 0 and key in run.stderr and not out.exists(), run.stderr

    for mutate, message in [
        (lambda rows: rows[1]["event"]["reading"].update(total=9), "conflicting duplicate"),
        (lambda rows: rows[0].update(feeder="West"), "feeder differs"),
        (lambda rows: rows[0]["event"]["reading"].update(connection="foreign"), "unknown reading target"),
        (lambda rows: rows[0].update(arrived_at="2026-10-25T02:30:00"), "arrived_at"),
        (lambda rows: rows[0]["event"]["reading"].update(unit="W"), "unit"),
        (lambda rows: rows[2]["event"].update(kind="ack"), "ack"),
    ]:
        changed = copy.deepcopy(fixture)
        mutate(changed["rows"])
        path.write_text(json.dumps(changed), encoding="utf-8")
        run = replay(path, "--evidence", out)
        assert run.returncode != 0 and message in run.stderr and not out.exists(), run.stderr

    multiple = copy.deepcopy(fixture)
    multiple["rows"][0]["event"]["reading"]["kind"] = "unknown"
    multiple["rows"][-1]["feeder"] = "another-feeder"
    path.write_text(json.dumps(multiple), encoding="utf-8")
    run = replay(path, "--evidence", out)
    assert run.returncode != 0 and "row 1" in run.stderr and "row 4" in run.stderr and not out.exists()

    late = copy.deepcopy(fixture)
    late["rows"] = [late["rows"][0], late["rows"][-1]]
    late["rows"][0]["arrived_at"] = late["rows"][1]["arrived_at"]
    path.write_text(json.dumps(late), encoding="utf-8")
    late_report = json.loads(replay(path).stdout)
    assert late_report["stale_on_arrival"] == ["m-001"] and late_report["proposed_limits"] == []

    for changed in [copy.deepcopy(fixture), {**fixture, "assignments_revision": "winter-v2"}]:
        if changed["assignments_revision"] == fixture["assignments_revision"]:
            for row in changed["rows"][:2]:
                row["event"]["reading"]["total"] = 10.9
        path.write_text(json.dumps(changed), encoding="utf-8")
        run = replay(path, "--expect-sha256", digest, "--evidence", out)
        assert run.returncode != 0 and "SHA-256" in run.stderr and not out.exists()
        result = json.loads(replay(path).stdout)
        assert result["input_sha256"] != digest
        if changed["assignments_revision"] == "winter-v2":
            assert result["evidence_head"] == report["evidence_head"]


class Peer(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        event = verify(self.headers, body, KEY, time.time())
        try:
            verify(self.headers, body, KEY[::-1], time.time())
        except ValueError:
            pass
        else:
            raise AssertionError("wrong secret accepted")
        # CE-3, CE-5, CE-6: every event names its published closed schema and its classification.
        schema = json.loads((Path(__file__).resolve().parent.parent / "site/static/schemas/events/v1" / (event["type"] + ".json")).read_text(encoding="utf-8"))
        assert event["dataschema"] == schema["$id"] and event["dataclassification"] == "internal", event
        assert event["partitionkey"] == event["subject"] and set(event["data"]) == set(schema["required"]), event
        self.server.events.append(event["id"])
        self.send_response(204 if self.server.available else 503)
        self.end_headers()

        self.server.last_delivery = (dict(self.headers), body)

    def log_message(self, *args):
        pass


def wait_until(check):
    for _ in range(120):
        if check():
            return
        time.sleep(.1)
    raise AssertionError("condition timed out")


def check_station_directory(folder):
    manifest = folder / "stations.json"
    subprocess.run([BIN, "example", "stations", "--out", manifest], check=True, capture_output=True)
    original = json.loads(manifest.read_bytes())
    args = [BIN, "serve", "--demo", "--feeder", "N-01", "--stations", manifest, "--port", "0"]

    def rejected(reason, env=ENV, extra=()):
        proc = subprocess.run([*args, *extra], env=env, capture_output=True, timeout=8, text=True, encoding="utf-8")
        assert proc.returncode != 0 and reason in proc.stderr, proc.stderr

    rejected("FMS_REVIEW_TOKEN", {**ENV, "FMS_REVIEW_TOKEN": ""})
    with serving("--demo", "--feeder", "N-01", "--stations", manifest) as base:
        for path in ("/stations", "/api/v1/stations", "/mcp"):
            try:
                fetch(base + path, {})
            except urllib.error.HTTPError as err:
                assert err.code == 401
            else:
                raise AssertionError("anonymous directory access: " + path)
        headers, body = fetch(base + "/api/v1/stations")
        assert headers["Cache-Control"] == "no-store" and json.loads(body) == original
        assert json.loads(fetch(base + "/api/v1/feeder")[1])["source"]["has_station_directory"]
        assert mcp_client(base)("tools/call", {"name": "list_stations", "arguments": {}})["structuredContent"] == original

    def changed(station=None, feeder=None):
        doc = copy.deepcopy(original)
        if station:
            doc["stations"][1].update(station)
        if feeder:
            doc["stations"][1]["feeders"][0].update(feeder)
        return doc

    cases = [
        ({**original, "version": 2}, "version 1"),
        ({**original, "stations": []}, "1–256"),
        (changed(station={"id": "ST-N"}), "station"),
        (changed(feeder={"id": "N-01"}), "repeated feeder"),
        (changed(feeder={"origin": "/"}), "local feeder"),
        (changed(station={"feeders": []}), "empty station"),
        (changed(feeder={"token": "extra"}), "unknown field"),
    ]
    for bad in ("http://example.org", "https://user@desk.example", "https://desk.example/a/..",
                "https://desk.example?token=x", "https://desk.example/#a", "//desk.example", "ftp://desk.example"):
        cases.append((changed(feeder={"origin": bad}), "bare HTTPS"))
    for data, reason in cases:
        manifest.write_text(json.dumps(data), encoding="utf-8")
        rejected(reason)
    doc = changed(feeder={"origin": "https://south.example"})
    manifest.write_text(json.dumps(doc), encoding="utf-8")
    rejected("use /", extra=("--public-origin", "https://south.example"))
    doc["stations"][0]["feeders"][0]["origin"] = "https://SOUTH.example:443/"
    manifest.write_text(json.dumps(doc), encoding="utf-8")
    rejected("repeated desk origin")
    manifest.write_bytes(b" " * (512 * 1024 + 1))
    rejected("512 KiB")

    # Exercise the maximum directory and both count limits through the public loader.
    stations = [{"id": f"ST-{i}", "name": "Station", "feeders": [
        {"id": f"{i}-{j}", "name": "Outgoing 1", "origin": f"https://desk-{i}-{j}.example"}
        for j in range(4)]} for i in range(256)]
    large = {"version": 1, "stations": stations}
    manifest.write_text(json.dumps(large), encoding="utf-8")
    with serving("--demo", "--stations", manifest) as base:
        assert json.loads(fetch(base + "/api/v1/stations")[1]) == large
    stations[0]["feeders"].append({"id": "extra", "name": "Extra", "origin": "https://extra.example"})
    manifest.write_text(json.dumps(large), encoding="utf-8")
    rejected("1024 feeders")
    stations.append(stations[0])
    manifest.write_text(json.dumps(large), encoding="utf-8")
    rejected("1–256")


def check_ops():
    """--ops-listen: probes, a scrape labelled by route template, nothing else, and SIGTERM drains."""
    proc = subprocess.Popen([BIN, "serve", "--demo", "--port", "0", "--ops-listen", "127.0.0.1:0"], env=ENV,
                            stderr=subprocess.PIPE, text=True, encoding="utf-8")
    try:
        ops = proc.stderr.readline().split()[-1].removesuffix("/metrics")
        desk = proc.stderr.readline().split()[-1].rstrip("/")
        assert fetch(ops + "/livez", {})[1] == b"ok\n"
        wait_until(lambda: fetch(ops + "/readyz", {})[1] == b"ready\n")
        incident = json.loads(fetch(desk + "/api/v1/incidents")[1])["items"][0]["id"]
        fetch(desk + "/api/v1/incidents/" + incident)
        premises = [p["id"] for p in json.loads(fetch(desk + "/api/v1/premises")[1])["page"]["items"]]
        for path in ("/no-such-page", "/api/v1/incidents"):
            try:
                fetch(desk + path, {})
            except urllib.error.HTTPError:
                pass
        headers, body = fetch(ops + "/metrics", {})
        text = body.decode()
        assert headers["Content-Type"].startswith("application/openmetrics-text"), headers["Content-Type"]
        for line in ('fms_build_info{version="', 'fms_http_requests_total{route="/api/v1/incidents/{id}",status="200"} 1',
                     'fms_http_requests_total{route="unmatched",status="', 'fms_http_requests_total{route="/api/v1/incidents",status="401"} 1',
                     "fms_incidents ", "fms_evidence_records ", "fms_http_request_duration_seconds_bucket"):
            assert line in text, (line, text)
        assert premises and not any(i in text for i in [incident, *premises]), "no id reaches a label"
        for path in ("/", "/api/v1/incidents", "/mcp", "/telemetry"):
            try:
                fetch(ops + path, AUTH)
                raise AssertionError(path + " answered on the ops listener")
            except urllib.error.HTTPError as e:
                assert e.code == 404, (path, e.code)
        if os.name == "posix":
            proc.send_signal(signal.SIGTERM)
            assert proc.wait(timeout=10) == 0, "SIGTERM drains and exits 0"
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=10)
        proc.stderr.close()


def check_named_operator():
    """--identity-header: the proxy's header is required besides the token, the session names the
    operator, and stderr gets exactly one logfmt access line per API request (spec 044, SR-007)."""
    proc = subprocess.Popen([BIN, "serve", "--demo", "--port", "0", "--identity-header", "X-Forwarded-User"], env=ENV,
                            stderr=subprocess.PIPE, text=True, encoding="utf-8")
    try:
        desk = proc.stderr.readline().split()[-1].rstrip("/")
        named = {**AUTH, "X-Forwarded-User": "Jana Schulz"}
        for headers, code in ((AUTH, 401), ({**AUTH, "X-Forwarded-User": " "}, 400), ({"X-Forwarded-User": "Jana Schulz"}, 401)):
            try:
                fetch(desk + "/api/v1/incidents", headers)
                raise AssertionError(f"{headers} was answered")
            except urllib.error.HTTPError as e:
                assert e.code == code, (headers, e.code)
        assert json.loads(fetch(desk + "/api/v1/session", named)[1]) == {"operator": "Jana Schulz"}
        fetch(desk + "/api/v1/incidents", named)
        fetch(desk + "/incidents", named)
    finally:
        proc.terminate()
        proc.wait(timeout=10)
    lines = [l for l in proc.stderr.read().splitlines() if l.startswith("access ")]
    proc.stderr.close()
    assert lines == ['access operator="Jana Schulz" method=GET route=/api/v1/session status=200',
                     'access operator="Jana Schulz" method=GET route=/api/v1/incidents status=200'], lines
    with serving("--demo") as url:
        assert json.loads(fetch(url + "/api/v1/session")[1]) == {"operator": None}, "no header configured, nobody named"
    missing = subprocess.run([BIN, "serve", "--demo", "--port", "0", "--identity-header", "X-Forwarded-User"],
                             env={**ENV, "FMS_REVIEW_TOKEN": ""}, capture_output=True, text=True, timeout=5)
    assert missing.returncode != 0 and "FMS_REVIEW_TOKEN" in missing.stderr


def decisions(log):
    """A log's events without the edition's name and the hashes that cover it."""
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
    for row in rows:
        del row["prev"], row["hash"]
        row["event"].pop("rule_set", None)
        row["event"].get("reason", {}).pop("rule_set", None)
    return rows


def main():
    check_ops()
    check_named_operator()
    with tempfile.TemporaryDirectory() as folder:
        check_station_directory(Path(folder))
        check_trend_replay(Path(folder))
    with serving("--demo", "--feeder", "A & B <Nord>") as url:
        check_reads(url)
        feeder = json.loads(fetch(url + "/api/v1/feeder")[1])
        assert feeder["source"]["integrity"] == "Bundled evidence head and feeder model verified"
        recorded = (SERVICE / "fixtures/channel-outage.jsonl").read_text(encoding="utf-8").splitlines()
        assert feeder["source"]["head"] == json.loads(recorded[-1])["hash"]
        assert (feeder["model"]["premises_count"], feeder["model"]["device_count"]) == (96, 76)
        first = json.loads(fetch(url + "/api/v1/incidents")[1])
        matches = json.loads(fetch(url + "/api/v1/incidents?q=h304C")[1])["items"]
        assert len(matches) == 1 and matches[0]["id"] not in {row["id"] for row in first["items"]}
        confirmed = json.loads(fetch(url + "/api/v1/incidents?q=confirmed")[1])["items"]
        assert confirmed and all(item["outcome"] == "Confirmed" for item in confirmed)
        command = json.loads(fetch(url + "/api/v1/incidents/" + matches[0]["id"])[1])["command"]
        assert command["confirmation"]["seq"] == 80 and command["floor_kw"] == command["limit_kw"] == 7.56
        headers, html = fetch(url + "/")
        assert b"<Nord>" not in html and b"/assets/desk.js" in html
        assert "text/javascript" in fetch(url + "/assets/desk.js")[0]["Content-Type"]
        policy = headers["Content-Security-Policy"].split("; ")
        for directive in ("default-src 'none'", "script-src 'self'", "connect-src 'self'"):
            assert directive in policy
        assert fetch(url + "/", {"Authorization": "Basic " + base64.b64encode(b"operator:local-test").decode()})[1] == html
    if "--demo-only" in sys.argv:
        return
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        check_shadow_intake(folder)
        check_export_bounds(folder)
        check_replay_coverage(folder)
        check_simultaneous_channels(folder)
        fixture = folder / "msb.jsonl"
        for scenario in ("cold-snap", "channel-outage", "lying-sensor"):
            cli = BIN.with_name("fms" + BIN.suffix)
            subprocess.run([cli, "sim", scenario, "--out", folder], check=True, stdout=subprocess.DEVNULL)
            if scenario == "channel-outage":
                # The bundled log keeps the rule-set edition it was recorded under, and so its own hashes.
                bundled = decisions(SERVICE / "fixtures/channel-outage.jsonl")
                assert decisions(folder / "evidence.jsonl")[: len(bundled)] == bundled, "bundled log must match the seed-1 feeder"
            with serving("--log", folder / "evidence.jsonl") as base:
                check_reads(base, folder / "evidence.jsonl")
        fixture.write_bytes((SERVICE / "fixtures/partial-delivery.jsonl").read_bytes())
        head = json.loads(fixture.read_text(encoding="utf-8").splitlines()[-1])["hash"]
        args = ["--log", fixture, "--expect-head", head]
        with http.server.HTTPServer(("127.0.0.1", 0), Peer) as peer:
            peer.events, peer.available = [], False
            threading.Thread(target=peer.serve_forever, daemon=True).start()
            cursor = folder / "cursor"
            hooks = [*args, "--webhook", f"http://127.0.0.1:{peer.server_port}/events", "--cursor", cursor]
            with serving(*hooks):
                wait_until(lambda: peer.events)
            first = peer.events[0]
            peer.available = True
            with serving(*hooks) as base:
                def caught_up():
                    w = json.loads(fetch(base + "/api/v1/incidents")[1])["source"]["webhook"]
                    return w["delivered"] == w["available"] > 0
                wait_until(caught_up)
            assert peer.events.count(first) >= 2
            count = len(peer.events)
            with serving(*hooks) as base:
                assert json.loads(fetch(base + "/api/v1/incidents")[1])["source"]["integrity"] == "Expected head matched"
            assert len(peer.events) == count
            headers, body = peer.last_delivery
            bundle = SERVICE / "fixtures/feeder-export.json"
            digest = hashlib.sha256(bundle.read_bytes()).hexdigest()
            cursor = folder / "bundle.cursor"
            webhook_args = ["--webhook", f"http://127.0.0.1:{peer.server_port}/events", "--cursor", cursor]
            with serving("--bundle", bundle, *webhook_args):
                wait_until(lambda: cursor.exists())
            assert json.loads(peer.last_delivery[1])["source"] == "urn:fms:input:" + digest
            other = folder / "another-export.json"
            other.write_text(json.dumps({**json.loads(bundle.read_text(encoding="utf-8")), "topology_revision": "north-v2"}))
            res = subprocess.run([BIN, "serve", "--bundle", other, *webhook_args], env=ENV, capture_output=True, text=True, encoding="utf-8", timeout=8)
            assert res.returncode != 0 and "different receiver or source" in res.stderr
            peer.shutdown()
            with http.server.HTTPServer(("127.0.0.1", 0), Receiver) as receiver:
                receiver.db = sqlite3.connect(":memory:", check_same_thread=False)
                receiver.db.execute("CREATE TABLE events (source TEXT,id TEXT,kind TEXT,url TEXT,PRIMARY KEY(source,id))")
                receiver.key = KEY
                threading.Thread(target=receiver.serve_forever, daemon=True).start()
                target = f"http://127.0.0.1:{receiver.server_port}"
                for _ in range(2):
                    fetch(target + "/events", headers, body)
                assert fetch(target + "/")[1].count(b"<li>") == 1
                receiver.shutdown()
                receiver.db.close()
        original = fixture.read_text(encoding="utf-8")
        for bad in ["".join(original.splitlines(True)[:-1]), original + "broken\n"]:
            fixture.write_text(bad, encoding="utf-8")
            assert subprocess.run([BIN, "serve", *args], env=ENV, capture_output=True, timeout=8).returncode
        fixture.write_text("", encoding="utf-8")
        with serving("--log", fixture) as base:
            assert json.loads(fetch(base + "/api/v1/incidents")[1])["items"] == []
    print("Operator UI, scoped reads, MCP contracts, signed retry, restart and integrity checks passed")


if __name__ == "__main__":
    main()
