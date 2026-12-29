"""Exercise live shadow monitoring, loss of the RTU and replay through the shipped commands."""

import hashlib
import json
import os
from pathlib import Path
import re
import signal
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from datetime import datetime
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import ProxyHandler, Request, build_opener
from uuid import uuid4


EDGE, LAB = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
TOKEN = uuid4().hex
ENV = {**os.environ, "FMS_REVIEW_TOKEN": TOKEN}
HTTP = build_opener(ProxyHandler({}))


def wait_for(fn, description, timeout=18):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = fn()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {description}")


@contextmanager
def running(args, log):
    with log.open("w") as stderr:
        proc = subprocess.Popen(args, env=ENV, stderr=stderr, stdout=subprocess.DEVNULL)
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)


def address(proc, log, pattern):
    def scan():
        text = log.read_text(encoding="utf-8")
        assert proc.poll() is None, text
        return re.search(pattern, text)
    return wait_for(scan, f"listener in {log.name}").group(1)


def request(url, headers, expected):
    try:
        with HTTP.open(Request(url, headers=headers), timeout=3) as r:
            assert r.status == expected
            return r.read()
    except HTTPError as err:
        assert err.code == expected, (url, err.code, expected)
        return b""


def snapshot(base):
    return json.loads(request(base + "/api/v1/telemetry", {"Authorization": "Bearer " + TOKEN}, 200))


def until(base, description, predicate, timeout=18):
    def read():
        s = snapshot(base)
        assert s["capture"] != "failed", s
        return s if predicate(s) else None
    return wait_for(read, description, timeout)


def output(*args):
    return subprocess.check_output([EDGE, *args], env=ENV, text=True, encoding="utf-8", timeout=20)


def reject(args, env=ENV):
    result = subprocess.run(args, env=env, capture_output=True, text=True, encoding="utf-8", timeout=6)
    assert result.returncode != 0 and result.stderr.strip(), result


def recorded(folder):
    """The input rows of a recording, and its files one after the other."""
    whole = b"".join(f.read_bytes() for f in sorted(folder.glob("0*.jsonl")))
    lines = [json.loads(line) for line in whole.splitlines()]
    return [line for line in lines if "model" not in line], whole


def check_proposal_evidence(snapshot, report, evidence_file, recording, config):
    records = {record["seq"]: record["event"] for record in
               (json.loads(line) for line in evidence_file.read_text(encoding="utf-8").splitlines())}
    limits = {limit["seq"]: limit for limit in report["proposed_limits"]}
    rows = {row["id"]: row for row in recorded(recording)[0]}
    addresses = {(kind, target): (point["ca"], point["ioa"]) for point in config["points"]
                 for kind, target in point["target"].items()}
    for proposal in snapshot["proposals"]:
        seq = proposal["evidence_seq"]
        command = records[seq]
        limit = limits[seq]
        reason = command["reason"]
        assert command["type"] == "command" and command["attempt"] == 1
        assert proposal["at"] == command["decided_at"]
        assert proposal["valid_until"] == command["valid_until"]
        assert proposal["target"] == command["connection"] and proposal["limit_kw"] == command["limit"]
        assert proposal["floor_kw"] == command["floor"] and proposal["cause"] == reason["cause"]
        assert proposal["asset"] == reason["asset"]
        assert (limit["asset"], limit["constraint_kind"], limit["voltage_node"]) == (
            reason["asset"], reason["kind"], reason.get("voltage_node"))
        assert proposal["constraint"] == {
            "kind": reason["kind"], "estimate": reason["estimate"]["mean"], "quality": reason["estimate"]["quality"],
            "threshold": reason["limit"], "unit": "kW" if reason["kind"] == "thermal" else "p.u.",
            "voltage_node": reason.get("voltage_node"),
        }
        # This two-point feeder fits in one live explanation. Verify against the capture by
        # identity even when the RTU timestamps for transformer and premises are identical.
        assert proposal["input_count"] == len(reason["inputs"]) == len(proposal["inputs"])
        originals = {}
        for row_id in limit["input_rows"]:
            row = rows[row_id]
            event = row["event"]
            reading = event["reading"]
            kind = reading["kind"]
            originals[(event["source"], event["at"], kind, reading[kind])] = (reading["total"], row["arrived_at"])
        seen = set()
        for point in proposal["inputs"]:
            key = (point["source"], point["measured_at"], point["kind"], point["target"])
            value, admission = originals[key]
            assert value == point["value"]
            assert addresses[(point["kind"], point["target"])] == (point["ca"], point["ioa"])
            # The capture uses engine admission time. The desk preserves the wire receipt.
            measured, received, admitted = (datetime.fromisoformat(value.replace("Z", "+00:00"))
                                            for value in (point["measured_at"], point["arrived_at"], admission))
            assert measured <= received <= admitted
            seen.add(key)
        assert seen == originals.keys()


def verify(folder):
    model, mapping = folder / "feeder.json", folder / "map.json"
    recording = folder / "recording"
    output("example", "telemetry-model", "--out", model)
    output("example", "telemetry-map", "--out", mapping)
    config = json.loads(mapping.read_bytes())
    target_names = {b["target"].get("asset", b["target"].get("connection")) for b in config["points"]}
    assert target_names == {"T1", "H1"}

    def monitor(station, dest, point_map=mapping, *options):
        return [EDGE, "monitor", "--model", model, "--map", point_map, "--station", station,
                "--recording", dest, "--port", "0", "--tick-seconds", "1", *options]

    # These checks must fail before constructing a capture or connecting to any station.
    bad = folder / "invalid.json"
    unused = folder / "unused.json"
    for invalid in [
        {**config, "feeder": "uncommissioned"},
        {**config, "points": config["points"] * 2},
        {**config, "points": [{**config["points"][0], "target": {"asset": "uncommissioned"}}]},
    ]:
        bad.write_text(json.dumps(invalid), encoding="utf-8")
        reject(monitor("127.0.0.1:1", unused, bad))
        assert not unused.exists()
    reject(monitor("192.0.2.1:2404", unused))
    # A live monitor decides under the current rule-set edition only.
    current = json.loads(model.read_bytes())
    model.write_text(json.dumps({**current, "rule_set": "bk6-22-300/netzorientiert"}), encoding="utf-8")
    try:
        refusal = subprocess.run(monitor("127.0.0.1:1", unused), env=ENV, capture_output=True, text=True, timeout=6)
    finally:
        model.write_text(json.dumps(current), encoding="utf-8")
    assert refusal.returncode != 0 and "is superseded" in refusal.stderr, refusal
    reject(monitor("127.0.0.1:1", unused), {**ENV, "FMS_REVIEW_TOKEN": ""})
    assert not unused.exists()

    rtu_log, edge_log = folder / "rtu.log", folder / "edge.log"
    with running([LAB, "iec104-station", "--port", "0", "--sample-age-secs", "295"], rtu_log) as rtu:
        peer = address(rtu, rtu_log, r"IEC 104 station at (127\.0\.0\.1:\d+)")
        with running(monitor(peer, recording, mapping, "--ticks", "32"), edge_log) as edge:
            base = address(edge, edge_log, r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
            for path in ["/telemetry", "/api/v1/telemetry", "/api/v1/trends", "/api/v1/trends/series"]:
                request(base + path, {}, 401)
                request(base + path, {"Authorization": "Bearer " + TOKEN, "Origin": "https://unrelated.invalid"}, 403)
            request(base + "/telemetry", {"Authorization": "Bearer " + TOKEN}, 200)
            fresh = until(base, "an overload proposal", lambda s: s["proposal_count"] > 0)
            assert set(p["target"] for p in fresh["points"]) == target_names
            for p in fresh["points"]:
                assert p["value"] == 25.0 and p["quality"] == "good" and p["freshness"] == "fresh", p
                assert p["arrived_at"] > p["measured_at"]
            first = fresh["proposals"][0]
            assert first["cause"] == "relieve" and first["asset"] == "T1"
            assert first["constraint"]["estimate"] > first["constraint"]["threshold"]
            assert 0 < first["floor_kw"] <= first["limit_kw"]
            assert {point["target"] for point in first["inputs"]} == target_names
            assert {point["value"] for point in first["inputs"]} == {25.0}
            assert rtu.wait(timeout=6) == 0, rtu_log.read_text(encoding="utf-8")
            stale = until(base, "both samples stale after station loss", lambda s: s["connection"] == "disconnected"
                          and all(p["freshness"] == "stale" for p in s["points"]))
            after = until(base, "a further quiet decision tick", lambda s: s["last_tick_at"] > stale["last_tick_at"])
            assert stale["proposal_count"] == after["proposal_count"]

            # A freshly started RTU at the commissioned address can replenish observation. The
            # reader backs off 1, 2, 4, 8 s (half again at most, jitter) while the station is away,
            # and the session's 32 ticks keep it collecting until then, even on a loaded machine.
            with running([LAB, "iec104-station", "--port", peer.rsplit(":", 1)[1]], folder / "next-rtu.log"):
                renewed = until(base, "new good readings after reconnect", lambda s: s["connection"] == "connected"
                                and all(p["freshness"] == "fresh" for p in s["points"]), timeout=30)
                assert renewed["points"][0]["measured_at"] > stale["points"][0]["measured_at"]
                done = until(base, "a completed capture", lambda s: s["capture"] == "complete", timeout=40)
            assert next(p for p in done["proposals"] if p["evidence_seq"] == first["evidence_seq"]) == first
            head = done["head"]
            auth = {"Authorization": "Bearer " + TOKEN}
            directory = json.loads(request(base + "/api/v1/trends", auth, 200))
            assert directory["evidence_head"] == head and directory["input_sha256"] is None
            assert {c["target"] for c in directory["channels"]} == target_names
            series_paths = ["/api/v1/trends/series?" + urlencode(channel) for channel in directory["channels"]]
            live_series = [json.loads(request(base + path, auth, 200)) for path in series_paths]
            for trace in live_series:
                assert trace["evidence_head"] == head and trace["total"] >= 2
                assert [s["value"] for s in trace["samples"] if s["status"] == "observed"][:2] == [8, 25]

    with running([EDGE, "serve", "--bundle", recording, "--port", "0"], folder / "replay.log") as replay:
        base = address(replay, folder / "replay.log", r"FMS operator workspace at (http://127\.0\.0\.1:\d+)")
        for path, live in zip(series_paths, live_series):
            trace = json.loads(request(base + path, auth, 200))
            assert trace["input_sha256"] == hashlib.sha256(recorded(recording)[1]).hexdigest()
            assert {**trace, "input_sha256": None} == live

    original = recorded(recording)[1]
    evidence_file = folder / "evidence.jsonl"
    wrong = "f" * 64 if head != "f" * 64 else "0" * 64
    mismatch = subprocess.run([EDGE, "replay-input", recording, "--expect-head", wrong, "--evidence", evidence_file],
                              env=ENV, capture_output=True, text=True, encoding="utf-8", timeout=20)
    assert mismatch.returncode != 0 and "replay evidence head anchor mismatch" in mismatch.stderr
    assert mismatch.stdout == "" and not evidence_file.exists()
    report = json.loads(output("replay-input", recording, "--expect-head", head, "--expect-sha256",
                               hashlib.sha256(original).hexdigest(), "--evidence", evidence_file))
    check_proposal_evidence(done, report, evidence_file, recording, config)
    assert report["evidence_head"] == head
    assert sum(limit["attempt"] == 1 for limit in report["proposed_limits"]) == done["proposal_count"]

    # Lose the monitor without a word, then start it again: one recording, one evidence log.
    before = (recording / "evidence.jsonl").read_bytes()
    with running([LAB, "iec104-station", "--port", peer.rsplit(":", 1)[1]], folder / "third-rtu.log"):
        for lost in (True, False):
            with running(monitor(peer, recording), edge_log) as edge:
                base = address(edge, edge_log, r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
                until(base, "a proposal shown again", lambda s: s["proposal_count"] >= done["proposal_count"] and s["connection"] == "connected")
                reject(monitor(peer, recording))
                until(base, "a few more ticks", lambda s: s["last_tick_at"] > done["last_tick_at"])
                edge.send_signal(signal.SIGKILL if lost else signal.SIGTERM)
                assert (edge.wait(timeout=12) == 0) is not lost, edge_log.read_text(encoding="utf-8")
    assert "Continuing" in edge_log.read_text(encoding="utf-8")
    log = (recording / "evidence.jsonl").read_bytes()
    assert log.startswith(before) and recorded(recording)[1].startswith(original)
    report = json.loads(output("replay-input", recording))
    assert report["evidence_head"] == json.loads(log.splitlines()[-1])["hash"]

    # Interrupt a second session while the RTU is offline and replay its quiet ticks.
    interrupted = folder / "interrupted"
    with running(monitor(peer, interrupted), edge_log) as edge:
        base = address(edge, edge_log, r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
        until(base, "offline station detected on initial connection", lambda s: s["connection"] == "disconnected" and s["last_tick_at"] is not None)
        edge.send_signal(signal.SIGINT)
        assert edge.wait(timeout=6) == 0, edge_log.read_text(encoding="utf-8")
    assert json.loads(output("replay-input", interrupted))["proposed_limits"] == []


def verify_voltage(folder):
    export, model = folder / "west.json", folder / "west-model.json"
    mapping, recording = folder / "west-points.json", folder / "west-recording"
    output("example", "voltage-drop", "--out", export)
    output("example", "voltage-map", "--out", mapping)
    example = json.loads(export.read_bytes())
    expected, = json.loads(output("replay-input", export))["proposed_limits"]
    assert (expected["tick"], expected["voltage_node"], expected["input_rows"]) == (
        "decision", "west-end", ["load-rise"])
    del example["rows"]
    model.write_text(json.dumps(example), encoding="utf-8")

    station_log, monitor_log = folder / "west-rtu.log", folder / "west-monitor.log"
    with running([LAB, "iec104-station", "--port", "0"], station_log) as station:
        peer = address(station, station_log, r"IEC 104 station at (127\.0\.0\.1:\d+)")
        with running([EDGE, "monitor", "--model", model, "--map", mapping, "--station", peer,
                      "--recording", recording, "--port", "0", "--tick-seconds", "1", "--ticks", "6",
                      "--ops-listen", "127.0.0.1:0"], monitor_log) as monitor:
            base = address(monitor, monitor_log, r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
            ops = address(monitor, monitor_log, r"Probes and metrics at (http://127\.0\.0\.1:\d+)/metrics")
            done = until(base, "voltage capture to complete", lambda s: s["capture"] == "complete")
            assert request(ops + "/readyz", {}, 200) == b"ready\n"
            metrics = request(ops + "/metrics", {}, 200).decode()
            for line in ("fms_telemetry_link_up 0", "fms_decision_ticks_total 6", "fms_capture_failed 0",
                         f"fms_proposals_total {done['proposal_count']}", 'fms_telemetry_points{freshness="fresh"}',
                         'fms_http_requests_total{route="/api/v1/telemetry",status="200"}'):
                assert line in metrics, (line, metrics)
            assert '"H1"' not in metrics and "west-end" not in metrics, metrics

    first = done["proposals"][0]
    constraint = first["constraint"]
    assert (first["target"], first["limit_kw"], first["floor_kw"]) == (
        expected["target"], expected["limit_kw"], expected["floor_kw"])
    assert (constraint["kind"], constraint["voltage_node"], constraint["unit"]) == ("voltage", "west-end", "p.u.")
    assert 0.90 < constraint["estimate"] < constraint["threshold"] == 0.91
    meter, = first["inputs"]
    assert (meter["target"], meter["source"], meter["value"]) == ("H1", "rtu-west", 25)
    evidence = folder / "west-evidence.jsonl"
    report = json.loads(output("replay-input", recording, "--expect-head", done["head"], "--evidence", evidence))
    check_proposal_evidence(done, report, evidence, recording, json.loads(mapping.read_bytes()))


def verify_tls(folder):
    """IEC 62351-3: mutual TLS with the station, and a refused handshake for a foreign master."""
    export, model, mapping = folder / "tls.json", folder / "tls-model.json", folder / "tls-points.json"
    output("example", "voltage-drop", "--out", export)
    output("example", "voltage-map", "--out", mapping)
    example = json.loads(export.read_bytes())
    del example["rows"]
    model.write_text(json.dumps(example), encoding="utf-8")
    ids, foreign = folder / "ids", folder / "foreign"
    subprocess.run([LAB, "iec104-identities", "--out", ids], check=True, capture_output=True)
    subprocess.run([LAB, "iec104-identities", "--out", foreign], check=True, capture_output=True)

    def watch(master, ticks, log, wanted):
        recording = folder / f"{log}-recording"
        station_log, monitor_log = folder / f"{log}-rtu.log", folder / f"{log}.log"
        with running([LAB, "iec104-station", "--port", "0", "--tls-dir", ids / "station"], station_log) as station:
            peer = address(station, station_log, r"IEC 104 station at (127\.0\.0\.1:\d+)")
            with running([EDGE, "monitor", "--model", model, "--map", mapping, "--station", peer, "--tls-dir", master,
                          "--tls-server-name", "station.localhost", "--recording", recording, "--port", "0",
                          "--tick-seconds", "1", "--ticks", ticks], monitor_log) as monitor:
                base = address(monitor, monitor_log, r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
                return until(base, wanted[0], wanted[1])

    done = watch(ids / "master", "6", "tls", ("TLS capture to complete", lambda s: s["capture"] == "complete"))
    assert done["transport"].startswith("IEC 62351-3 · TLSv1_3 · TLS13_"), done["transport"]
    assert "CN=station" in done["transport"], done["transport"]
    assert done["proposals"], "telemetry arrived over TLS and was decided on"
    refused = watch(foreign / "master", "4", "foreign",
                    ("the foreign master's handshake to be refused", lambda s: "handshake refused" in s["transport"]))
    assert refused["connection"] != "connected" and not refused["proposals"], refused


def verify_msb(folder):
    """A live limit reaches the commissioned MSB, and its answer reaches the evidence."""
    export, model, mapping = folder / "msb.json", folder / "msb-model.json", folder / "msb-points.json"
    output("example", "voltage-drop", "--out", export)
    output("example", "voltage-map", "--out", mapping)
    example = json.loads(export.read_bytes())
    del example["rows"]
    model.write_text(json.dumps(example), encoding="utf-8")
    ids = folder / "msb-ids"
    subprocess.run([LAB, "msb-identities", "--out", ids], check=True, capture_output=True)
    with socket.socket() as a, socket.socket() as b:
        a.bind(("127.0.0.1", 0))
        b.bind(("127.0.0.1", 0))
        msb, callback = a.getsockname()[1], b.getsockname()[1]
    config = ids / "controller" / "msb.json"
    sender = json.loads(config.read_bytes())
    sender["destination"] = f"https://127.0.0.1:{msb}"
    sender["callback"].update(listen=f"127.0.0.1:{callback}", origin=f"https://controller.localhost:{callback}")
    config.write_text(json.dumps(sender), encoding="utf-8")
    recording, evidence = folder / "msb-recording", folder / "msb-evidence.jsonl"
    with (running([LAB, "msb-peer", "--tls-dir", ids / "msb", "--msb-port", str(msb), "--callback-port", str(callback)], folder / "peer.log") as peer,
          running([LAB, "iec104-station", "--port", "0"], folder / "msb-rtu.log") as station):
        address(peer, folder / "peer.log", r"Synthetic MSB listening at (\S+)")
        at = address(station, folder / "msb-rtu.log", r"IEC 104 station at (127\.0\.0\.1:\d+)")
        with running([EDGE, "monitor", "--model", model, "--map", mapping, "--station", at, "--recording", recording,
                      "--msb", config, "--port", "0", "--tick-seconds", "1", "--ticks", "6"], folder / "msb.log") as monitor:
            base = address(monitor, folder / "msb.log", r"FMS telemetry desk at (http://127\.0\.0\.1:\d+)/telemetry")
            done = until(base, "the MSB run to complete", lambda s: s["capture"] == "complete")
    assert (done["msb"]["sent"], done["msb"]["accepted"], done["msb"]["confirmed"]) == (1, 1, 1), (done["msb"], done["diagnostic"])
    output("replay-input", recording, "--expect-head", done["head"], "--evidence", evidence)
    stages = [r["event"]["stage"] for r in map(json.loads, evidence.read_text(encoding="utf-8").splitlines()) if r["event"]["type"] == "dispatch"]
    assert stages[0] == "submission" and stages[-1] == "reported-success", stages


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        verify(Path(folder))
        verify_voltage(Path(folder))
        verify_tls(Path(folder))
        verify_msb(Path(folder))
    print("Live IEC 104 thermal and voltage proposals, node attribution, private access, reconnection, anchored replay and IEC 62351-3 mutual TLS and a limit confirmed by the MSB passed.")
