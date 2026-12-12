"""Exercise a separately built lab controller and MSB peer against the installed edge tools."""
from contextlib import contextmanager
from decimal import Decimal
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import shutil
import subprocess
import sys
import tempfile
import time
from threading import Thread
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import build_opener, ProxyHandler, Request
from uuid import UUID, uuid4

from review_service import serving, fetch, mcp_client

DAEMON = Path(sys.argv[1]).resolve(strict=True)
LAB = Path(sys.argv[2]).resolve(strict=True)
CLI = Path(sys.argv[3]).resolve(strict=True) if sys.argv[3] != "--desk-fixture" else None
TOKEN = secrets.token_hex(24)
ENV = {**os.environ, "FMS_MSB_DEMO_TOKEN": TOKEN}
RESOURCE = "C1137355923"
LOCAL = build_opener(ProxyHandler({}))


def ports():
    with socket.socket() as first, socket.socket() as second:
        for sock in (first, second):
            sock.bind(("127.0.0.1", 0))
        return first.getsockname()[1], second.getsockname()[1]


@contextmanager
def process(args, directory, env=ENV):
    proc = subprocess.Popen([LAB, *args], cwd=directory, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, encoding="utf-8")
    try:
        yield proc
    finally:
        if proc.poll() is None:
            proc.terminate()
        proc.communicate(timeout=10)


def post(port, operation, query, token, transaction=None):
    url = f"http://127.0.0.1:{port}/[Post]/steuerbefehl/{operation}/?" + urlencode(query)
    headers = {"Authorization": f"Bearer {token}", "transactionId": transaction or str(uuid4()),
               "creationDateTime": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")}
    try:
        with LOCAL.open(Request(url, method="POST", headers=headers), timeout=2) as response:
            return response.status
    except HTTPError as err:
        return err.code


def records(path):
    return [json.loads(line) for line in path.read_bytes().splitlines(keepends=True)
            if line.endswith(b"\n")]


def check_review(path, rows, receipts, outcome):
    with serving("--log", str(path), "--expect-head", rows[-1]["hash"]) as base:
        page = json.loads(fetch(base + "/api/v1/incidents")[1])
        assert page["source"]["source_mode"] == "Development MSB · synthetic exchange"
        issue, = [i for i in page["items"] if i["title"] == "Power limit"]
        assert issue["outcome"] == outcome, issue
        if outcome == "Limit withheld":
            assert page["source"]["interventions"] == page["source"]["open_conditions"] == 0
            assert issue["closed"] == rows[-1]["seq"]
        detail = json.loads(fetch(base + "/api/v1/incidents/" + issue["id"])[1])
        latest = {r["event"]["release"]: r for r in receipts}
        for summary in detail["development_receipts"]:
            original = latest.pop(summary["operation"] == "release")
            assert (summary["seq"], summary["stage"]) == (original["seq"], original["event"]["stage"])
            assert original in detail["records"] and summary["offset"] == 0
            assert summary["order_reference"] == original["event"]["order_reference"]
            assert summary["issue_checked_at"] == original["event"]["issue_checked_at"]
            assert summary["peer_certificate_sha256"] == original["event"].get("peer_certificate_sha256")
            assert summary["withheld_reason"] == original["event"].get("withheld_reason")
            assert summary["unresolved_reason"] == original["event"].get("unresolved_reason")
            if summary["operation"] == "limit":
                assert summary["decision_age_seconds"] >= 0
                if outcome == "Limit withheld":
                    assert summary["decision_age_seconds"] > 300
            else:
                assert summary["decision_age_seconds"] is None
        assert detail["command"]["decided_at"] == rows[0]["event"]["decided_at"]
        assert not latest


def check_field_block(path, head):
    directory = path.parent
    (directory / "register.json").write_text("[]", encoding="utf-8")
    manifest = dict(schema_version=1, month="2026-04", area="F0000000000", dso="development",
                    origin="field", expected_head=head, register="register.json", evidence=path.name,
                    register_complete=True, coverage=[], count_policy="bdew-2025-05-registered-peak",
                    execution_profile="partner")
    (directory / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    result = subprocess.run([CLI, "publish", "review", "--manifest", "manifest.json", "--json"],
                            cwd=directory, capture_output=True, encoding="utf-8", check=True, timeout=10)
    assert "development MSB evidence cannot be published as field execution" in json.loads(result.stdout)["blockers"]
    export = subprocess.run([CLI, "publish", "export", "--manifest", "manifest.json",
                             "--approval", "approval.json", "--out", "field.csv"],
                            cwd=directory, capture_output=True, encoding="utf-8", timeout=10)
    assert export.returncode and "handoff blocked" in export.stderr and not (directory / "field.csv").exists()


def reconcile(log, transcript, expected_exit, *options, human=False):
    args = [DAEMON, "reconcile-ingress", log, transcript, *options]
    result = subprocess.run(args if human else [*args, "--json"], capture_output=True, text=True, encoding="utf-8", timeout=10)
    assert result.returncode == expected_exit, (result.stderr, result.stdout, args)
    if expected_exit == 2:
        assert not result.stdout and result.stderr and TOKEN not in result.stderr
        return
    if human:
        assert ("MSB ingress · reconciled" if expected_exit == 0 else "MSB ingress · discrepancy") in result.stdout
        return result.stdout
    report = json.loads(result.stdout)
    assert report["outcome"] == ("reconciled" if expected_exit == 0 else "discrepancy")
    return report["orders"]


def check_ingress(log, transcript, other):
    """Compare real captures, then change each independent input in isolation."""
    captured = records(transcript)
    head = records(log)[-1]["hash"]
    digest = hashlib.sha256(transcript.read_bytes()).hexdigest()
    matched = reconcile(log, transcript, 0, "--expect-head", head, "--expect-sha256", digest)
    assert all(r["status"] == "matched" and r["receiver_minus_controller_seconds"] >= 0 for r in matched)
    assert [r["observations"][0] for r in matched] == captured
    assert "Receiver minus controller clock" in reconcile(log, transcript, 0, human=True)
    assert TOKEN.encode() not in transcript.read_bytes()
    if os.name == "posix":
        assert transcript.stat().st_mode & 0o077 == 0
    assert all(set(row) == {"version", "order_reference", "resource", "operation", "received_at"} for row in captured)
    reconcile(log, transcript, 2, "--expect-head", "0"*64)
    reconcile(log, transcript, 2, "--expect-sha256", "0"*64)

    variant = log.parent / "changed-transcript.jsonl"
    def write(rows):
        variant.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
    first, *rest = captured
    issued = datetime.fromisoformat(matched[0]["expected"]["issue_checked_at"].replace("Z", "+00:00"))
    # Two clocks: the default tolerates a receiver up to 1 s behind the controller.
    within_tolerance = (issued - timedelta(milliseconds=999)).isoformat()
    just_before_issue = (issued - timedelta(seconds=2)).isoformat()
    for rows, status in [
        (rest, "missing"), ([first, first, *rest], "duplicate"),
        ([{**first, "resource": other}, *rest], "mismatch"),
        ([{**first, "operation": {"kind": "release"}}, *rest], "mismatch"),
        ([{**first, "operation": {"kind": "limit", "watts": 1}}, *rest], "mismatch"),
        ([{**first, "received_at": just_before_issue}, *rest], "clock-reversed"),
        ([*captured, {**first, "order_reference": str(uuid4())}], "unexpected"),
    ]:
        write(rows)
        entry, = [r for r in reconcile(log, variant, 1) if r["status"] == status]
        assert status in reconcile(log, variant, 1, human=True)
        if status == "clock-reversed":
            assert -2.001 < entry["receiver_minus_controller_seconds"] < -1.999
    write([{**first, "received_at": within_tolerance}, *rest])
    assert all(r["status"] == "matched" for r in reconcile(log, variant, 0)), "a receiver 999 ms behind is within the default tolerance"
    assert any(r["status"] == "clock-reversed" for r in reconcile(log, variant, 1, "--clock-tolerance-ms", "0"))
    for invalid in [{**first, "version": 2}, {**first, "operation": {"kind": "release", "watts": 3}},
                    {**first, "credential": TOKEN}, {**first, "received_at": "yesterday"}]:
        write([invalid])
        reconcile(log, variant, 2)
    for raw in (b"{", b" " * 4097 + b"\n", b"x" * (8 * 1024**2 + 1),
                (json.dumps(first) + "\n").encode() * 32769):
        variant.write_bytes(raw)
        reconcile(log, variant, 2)
    prefix = log.parent / "ingress-prefix.jsonl"
    prefix.write_bytes(b"".join(log.read_bytes().splitlines(keepends=True)[:2]))
    assert reconcile(prefix, transcript, 1)[0]["status"] == "incomplete"
    prefix.write_bytes(log.read_bytes().replace(head.encode(), b"0"*64))
    reconcile(prefix, transcript, 2)
    prefix.write_bytes(b"")
    reconcile(prefix, transcript, 2)


def exercise(directory, outcome):
    msb, callback = ports()
    routes = ["--msb-port", str(msb), "--callback-port", str(callback)]
    path = directory / (outcome + ".jsonl")
    other = subprocess.check_output([CLI, "sr-id", "C113735591"], encoding="utf-8").strip()
    transcript = directory / (outcome + "-ingress.jsonl")
    with process(["msb-peer", "--outcome", outcome, "--transcript", transcript, *routes], directory) as peer:
        assert "Synthetic MSB listening" in peer.stderr.readline()
        release = {"locationId": other, "commandRegular": '{"executionTimeFrom":"2026-01-01T00:00:00Z"}'}
        assert post(msb, "initialZustand", release, "wrong") == 401
        assert post(msb, "initialZustand", release, TOKEN) == 404
        assert transcript.read_bytes() == b""
        args = ["dispatch-demo", "--evidence", path.name, "--timeout-seconds", "3", *routes]
        with process(args, directory) as controller:
            if outcome == "preliminary-only":
                deadline = time.monotonic() + 2
                while time.monotonic() < deadline:
                    seen = records(path) if path.exists() else []
                    if seen and seen[-1]["event"].get("stage") == "preliminary":
                        break
                    time.sleep(.01)
                else:
                    raise AssertionError("missing preliminary callback")
                reference = seen[-1]["event"]["order_reference"]
                query = {"referenceId": reference, "locationId": RESOURCE,
                         "resultPositive": '{"statePositive":"succeeded"}'}
                assert post(callback, "positiveAntwort", query, "wrong") == 401
                for reused in (reference, seen[-1]["event"]["callback_transaction"]):
                    assert post(callback, "positiveAntwort", query, TOKEN, transaction=reused) == 202
                assert post(callback, "positiveAntwort", {**query, "referenceId": str(uuid4())}, TOKEN) == 202
                for unrelated in (other, "C1137355949"):
                    assert post(callback, "positiveAntwort", {**query, "locationId": unrelated}, TOKEN) == 202
            stdout, stderr = controller.communicate(timeout=15)
            assert controller.returncode == (0 if outcome == "success" else 1), (stdout, stderr)
        saved = path.read_bytes()
        collision = subprocess.run([LAB, *args], cwd=directory, env=ENV, capture_output=True, timeout=5)
        assert collision.returncode == 1 and path.read_bytes() == saved
        assert TOKEN.encode() not in saved and TOKEN not in stdout + stderr
    rows = records(path)
    assert rows[-1]["hash"] in stdout
    if os.name == "posix":
        assert path.stat().st_mode & 0o077 == 0
    command = rows[0]["event"]
    assert command["type"] == "command" and command["reason"]["limit"] == 5
    assert command["floor"] == command["limit"] == 7.56 and command["assignment"]["resource"] == RESOURCE
    receipts = [r for r in rows if r["event"]["type"] == "development-msb-receipt"]
    ends = {"success": ["reported-success", "reported-success"], "refuse": ["reported-failure"],
            "refuse-release": ["reported-success", "reported-failure"], "preliminary-only": ["unresolved"]}
    orders, callbacks = set(), set()
    for is_release, end in enumerate(ends[outcome]):
        ops = [r["event"] for r in receipts if r["event"]["release"] == bool(is_release)]
        assert [e["stage"] for e in ops] == ["submission", "accepted", "preliminary", end]
        ref = UUID(ops[0]["order_reference"])
        assert ref not in orders
        orders.add(ref)
        for event in ops:
            assert UUID(event["order_reference"]) == ref and event["resource"] == RESOURCE
            assert event["connection"] == "ems-1" and event["msg"] == command["msg"] + is_release
            if event["callback_transaction"]:
                tx = UUID(event["callback_transaction"])
                assert tx not in callbacks
                callbacks.add(tx)
            if event["stage"] == "reported-failure":
                assert event["refusal_reason"] == "unable"
    assert orders.isdisjoint(callbacks)
    assert any(r["event"]["type"] == "release" for r in rows) == (len(orders) == 2)
    assert any(r["event"].get("to") == "confirmed" for r in rows) == (len(orders) == 2)
    check_review(path, rows, receipts, {"success": "Peer reported release", "refuse-release": "Release refused",
                                       "refuse": "Refused", "preliminary-only": "Limit unresolved"}[outcome])
    assert all(r["status"] == "matched" for r in reconcile(path, transcript, 0))
    if outcome == "success":
        original = transcript.read_bytes()
        attempt = subprocess.run([LAB, "msb-peer", *routes, "--transcript", transcript], env=ENV, capture_output=True, timeout=5)
        assert attempt.returncode != 0 and transcript.read_bytes() == original
        check_ingress(path, transcript, other)
        check_field_block(path, rows[-1]["hash"])


def independent_receiver(directory):
    """Decode what crossed the socket without using either FMS or energy-api on the MSB side."""
    captured = []
    admissions = []

    class Receiver(BaseHTTPRequestHandler):
        def do_POST(self):
            parsed = urlsplit(self.path)
            query = parse_qs(parsed.query, strict_parsing=True)
            received_at = datetime.now(timezone.utc).isoformat()
            operation = {"kind": "release"}
            if "commandControl" in query:
                kw = json.loads(query["commandControl"][0])["maximumPowerValue"]
                operation = {"kind": "limit", "watts": int(Decimal(kw) * 1000)}
            admissions.append({"version": 1, "order_reference": self.headers["transactionId"],
                               "resource": query["locationId"][0], "operation": operation, "received_at": received_at})
            captured.append((parsed.path, query, self.headers))
            self.send_response(202)
            self.end_headers()
            response = {"referenceId": self.headers["transactionId"], "locationId": query["locationId"][0],
                        "resultPositive": '{"statePositive":"succeeded"}'}
            post(callback, "positiveAntwort", response, TOKEN)

        def log_message(self, *args):
            pass

    # Separate reservations prevent the command server from acquiring the callback port.
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        callback = reserve.getsockname()[1]
        server = ThreadingHTTPServer(("127.0.0.1", 0), Receiver)
    with server:
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            path = directory / "final-only.jsonl"
            subprocess.run([LAB, "dispatch-demo", "--msb-port", str(server.server_port),
                            "--callback-port", str(callback), "--evidence", path], env=ENV, cwd=directory,
                           capture_output=True, timeout=15, check=True)
            # Both workloads use the same two measurements at the same relative ages.
            # A receiver outside FMS counts every submission.
            for age, expected in [(30, 0), (301, 1)]:
                before = len(captured)
                replay = directory / f"grid-{age}.jsonl"
                proc = subprocess.run([LAB, "dispatch-demo", "--msb-port", str(server.server_port),
                                       "--callback-port", str(callback), "--grid-result-age", str(age),
                                       "--evidence", replay], cwd=directory, env=ENV,
                                      capture_output=True, encoding="utf-8", timeout=15)
                assert proc.returncode == expected, proc.stderr
                rows = records(replay)
                cmd = rows[0]["event"]
                assert cmd["reason"]["cause"] == "relieve" and cmd["connection"] == "ems-1"
                parse = lambda stamp: datetime.fromisoformat(stamp.replace("Z", "+00:00"))
                decided = parse(cmd["decided_at"])
                assert [int((decided - parse(i["at"])).total_seconds()) for i in cmd["reason"]["inputs"]] == [3, 3]
                receipts = [r for r in rows if r["event"]["type"] == "development-msb-receipt"]
                limit_receipts = [r["event"] for r in receipts if not r["event"]["release"]]
                checked = parse(limit_receipts[-1]["issue_checked_at"])
                assert checked < parse(cmd["valid_until"])
                assert (checked - decided).total_seconds() >= age
                transcript = directory / f"independent-{age}.jsonl"
                transcript.write_text("".join(json.dumps(row) + "\n" for row in admissions[before:]), encoding="utf-8")
                comparison = reconcile(replay, transcript, 0)
                if expected:
                    assert [r["status"] for r in comparison] == ["withheld"]
                    transcript.write_text(json.dumps({**admissions[0], "order_reference": limit_receipts[-1]["order_reference"]}) + "\n", encoding="utf-8")
                    assert reconcile(replay, transcript, 1)[0]["status"] == "withheld-observed"
                    assert len(captured) == before and "fresh determination" in proc.stderr
                    assert [r["stage"] for r in limit_receipts] == ["submission", "withheld"]
                    assert not any(r["event"]["type"] == "release" for r in rows)
                    check_review(replay, rows, receipts, "Limit withheld")
                    check_field_block(replay, rows[-1]["hash"])
                else:
                    assert [r["stage"] for r in limit_receipts] == ["submission", "accepted", "reported-success"]
                    assert len(captured) == before + 2
                    check_review(replay, rows, receipts, "Peer reported release")
        finally:
            server.shutdown()
            worker.join()
    limit, release = captured[:2]
    assert [entry[0] for entry in captured] == ["/[Post]/steuerbefehl/konfiguration/",
                                                "/[Post]/steuerbefehl/initialZustand/"] * 2
    for _, query, headers in captured:
        assert headers["Authorization"] == "Bearer " + TOKEN and query["locationId"] == [RESOURCE]
        UUID(headers["transactionId"])
        datetime.strptime(headers["creationDateTime"], "%Y-%m-%dT%H:%M:%SZ")
    body = json.loads(limit[1]["commandControl"][0])
    assert body["maximumPowerValue"] == "7.560"
    assert body["executionTimeFrom"] < body["executionTimeUntil"]
    assert set(json.loads(release[1]["commandRegular"][0])) == {"executionTimeFrom"}
    assert limit[2]["transactionId"] != release[2]["transactionId"]
    stages = [r["event"]["stage"] for r in records(path) if "stage" in r["event"]]
    assert stages == ["submission", "accepted", "reported-success"] * 2


def tls_exchange(directory):
    """Check both TLS directions with independent TLS 1.3 client and server implementations."""
    def identities(name):
        path = directory / name
        subprocess.run([LAB, "msb-identities", "--out", path], check=True, capture_output=True, timeout=10)
        return path

    pair = identities("identities")
    other = identities("other")
    controller, msb = pair / "controller", pair / "msb"
    invalid = subprocess.run([LAB, "msb-peer", "--tls-dir", directory / "missing"], env=ENV,
                             capture_output=True, timeout=5)
    assert invalid.returncode == 1 and b"cannot load local TLS identity" in invalid.stderr
    originals = {p: p.read_bytes() for p in pair.rglob("*.pem")}
    assert len(originals) == 9, "both roles' TLS files and the controller's content-signing certificate"
    collision = subprocess.run([LAB, "msb-identities", "--out", pair], capture_output=True, timeout=10)
    assert collision.returncode and all(p.read_bytes() == data for p, data in originals.items())
    if os.name == "posix":
        assert all((p.stat().st_mode & 0o077) == 0 for p in [pair, msb, controller, *originals])
    assert originals[controller / "key.pem"] != originals[msb / "key.pem"]
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert((msb / "cert.pem").read_text(encoding="utf-8"))).hexdigest()

    def request(port, host, identity, operation="initialZustand", query=None):
        ctx = ssl.create_default_context(cafile=str(controller / "ca.pem"))
        ctx.minimum_version = ssl.TLSVersion.TLSv1_3
        if identity:
            ctx.load_cert_chain(identity / "cert.pem", identity / "key.pem")
        if query is None:
            query = {"locationId": "bad", "commandRegular": "{}"}
        with socket.create_connection(("127.0.0.1", port), timeout=3) as tcp:
            with ctx.wrap_socket(tcp, server_hostname=host) as conn:
                cert = conn.getpeercert()
                assert 0 < ssl.cert_time_to_seconds(cert["notAfter"]) - time.time() <= 86401
                target = f"/[Post]/steuerbefehl/{operation}/?" + urlencode(query)
                headers = (f"POST {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n"
                           f"transactionId: {uuid4()}\r\ncreationDateTime: 2026-01-01T00:00:00Z\r\nContent-Length: 0\r\n\r\n")
                conn.sendall(headers.encode())
                return conn.recv(1024)

    def rejected(port, host, identity):
        try:
            reply = request(port, host, identity)
        except (ssl.SSLError, ConnectionResetError, BrokenPipeError):
            return
        assert reply == b"", ("HTTP reached despite rejected TLS identity", reply)

    port, callback = ports()
    routes = ["--msb-port", str(port), "--callback-port", str(callback)]
    env = {k: v for k, v in os.environ.items() if k != "FMS_MSB_DEMO_TOKEN"}
    with process(["msb-peer", *routes, "--tls-dir", msb], directory, env) as peer:
        assert "Synthetic MSB listening" in peer.stderr.readline()
        assert request(port, "msb.localhost", controller).startswith(b"HTTP/1.1 400")
        for identity in (None, msb, other / "controller"):
            rejected(port, "msb.localhost", identity)
        log = directory / "tls.jsonl"
        run = subprocess.run([LAB, "dispatch-demo", *routes, "--evidence", log, "--tls-dir", controller],
                             cwd=directory, env=env, capture_output=True, timeout=15)
        assert run.returncode == 0, run.stderr
        rows = records(log)
        receipts = [r for r in rows if r["event"]["type"] == "development-msb-receipt"]
        assert all(r["event"]["peer_certificate_sha256"] == pin for r in receipts)
        assert b"PRIVATE KEY" not in log.read_bytes() + run.stdout + run.stderr
        check_review(log, rows, receipts, "Peer reported release")
        check_field_block(log, rows[-1]["hash"])

    with process(["msb-peer", *routes, "--tls-dir", msb, "--outcome", "preliminary-only"], directory, env) as peer:
        assert "Synthetic MSB listening" in peer.stderr.readline()
        log = directory / "tls-pending.jsonl"
        with process(["dispatch-demo", *routes, "--tls-dir", controller, "--evidence", log,
                      "--timeout-seconds", "4"], directory, env) as pending:
            end = time.monotonic() + 3
            while time.monotonic() < end:
                rows = records(log) if log.exists() else []
                if rows and rows[-1]["event"].get("stage") == "preliminary":
                    break
                time.sleep(.01)
            else:
                raise AssertionError("TLS peer did not report preliminary acceptance")
            assert request(callback, "controller.localhost", msb, "positiveAntwort", {}).startswith(b"HTTP/1.1 400")
            rejected(callback, "controller.localhost", None)
            rejected(callback, "controller.localhost", controller)
            pending.communicate(timeout=10)
            assert pending.returncode == 1 and records(log)[-1]["event"]["stage"] == "unresolved"

    seen = []

    class Receiver(BaseHTTPRequestHandler):
        def do_POST(self):
            seen.append(self.path)
            self.send_response(202)
            self.end_headers()

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", port), Receiver) as server:
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.minimum_version = ssl.TLSVersion.TLSv1_3
        ctx.load_cert_chain(msb / "cert.pem", msb / "key.pem")
        ctx.load_verify_locations(cafile=msb / "ca.pem")
        ctx.verify_mode = ssl.CERT_REQUIRED
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            for case, replace in (("trusted", None), ("wrong-pin", "peer.pem"), ("wrong-ca", "ca.pem")):
                profile = directory / case
                shutil.copytree(controller, profile)
                if replace:
                    shutil.copyfile(other / "controller" / replace, profile / replace)
                log = directory / (case + ".jsonl")
                run = subprocess.run([LAB, "dispatch-demo", "--tls-dir", profile, *routes,
                                      "--timeout-seconds", "1", "--evidence", log], env=env,
                                     capture_output=True, timeout=10)
                assert run.returncode == 1
                stages = [r["event"]["stage"] for r in records(log) if "stage" in r["event"]]
                assert stages == (["submission", "unresolved"] if replace else ["submission", "accepted", "unresolved"])
                reason = records(log)[-1]["event"]["unresolved_reason"]
                assert ("peer pins" if replace else "terminal callback") in reason, reason
                assert len(seen) == 1, "incorrectly trusted receiver obtained an HTTP order"
        finally:
            server.shutdown()
            worker.join()


def closed_loop(directory, scenario, outcome=None):
    if outcome is None:
        outcome = "refuse-first-target" if scenario == "two-target" else "success"
    msb, callback = ports()
    routes = ["--msb-port", str(msb), "--callback-port", str(callback)]
    identities = directory / f"loop-identities-{scenario}-{outcome}"
    subprocess.run([LAB, "msb-identities", "--out", identities], check=True, capture_output=True)
    replay = directory / f"loop-{scenario}-{outcome}.jsonl"
    transcript = replay.with_suffix(".ingress.jsonl")
    with process(["msb-peer", *routes, "--tls-dir", identities / "msb", "--outcome", outcome, "--transcript", transcript], directory) as peer:
        assert "listening" in peer.stderr.readline()
        args = [LAB, "dispatch-demo", "--closed-loop", scenario, *routes, "--tls-dir", identities / "controller", "--evidence", replay]
        result = subprocess.run(args, capture_output=True, timeout=35)
        assert result.returncode == (0 if outcome == "success" else 1), result.stderr
        original = replay.read_bytes()
        rerun = subprocess.run(args, capture_output=True, timeout=5)
        assert rerun.returncode and replay.read_bytes() == original
    assert all(r["status"] == "matched" for r in reconcile(replay, transcript, 0))
    return replay


def check_two_targets(directory, outcome):
    replay = closed_loop(directory, "two-target", outcome)
    rows = records(replay)
    ticks = [r for r in rows if r["event"]["type"] == "development-feeder-tick"]
    assert len(ticks) == 2 and ticks[0] == rows[0]
    first, follow = [r["event"] for r in ticks]
    assert first["tick_at"] < follow["tick_at"] and first["asset"] == follow["asset"] == "T1"
    assert first["total_kw"] == 35 and first["rating_kw"] == follow["rating_kw"] == 26
    commands = {r["event"]["msg"]: r["event"] for r in rows if r["event"]["type"] == "command"}
    refused = outcome == "refuse-first-target"
    final = [r["event"] for r in rows if r["event"].get("stage", "").startswith("reported-")]
    terminals = [(e["connection"], e["stage"]) for e in final]
    assert terminals[:2] == [("ems-1", "reported-failure" if refused else "reported-success"), ("ems-2", "reported-success")]
    assert follow["total_kw"] == (30.2 if refused else 23.76), follow
    assert [t["decision"]["kind"] for t in follow["targets"]] == (["limit","hold"] if refused else ["hold","hold"])
    assert len(final) == len(commands) == (3 if refused else 2)
    if refused:
        assert terminals[-1] == ("ems-1", "reported-failure")
    expected = {"ems-1": (RESOURCE, 7.56), "ems-2": ("C1137355949", 4.2)}
    admitted = {e["order_reference"]: e for e in records(replay.with_suffix(".ingress.jsonl"))}
    assert len(admitted) == len(final)
    for receipt in final:
        command = commands[receipt["msg"]]
        target = receipt["connection"]
        resource, floor = expected[target]
        assert command["connection"] == target and command["assignment"]["resource"] == resource
        assert command["floor"] == floor and command["limit"] >= floor
        ingress = admitted[receipt["order_reference"]]
        assert ingress["resource"] == resource and ingress["operation"] == {"kind":"limit","watts":round(command["limit"]*1000)}
    with serving("--log", str(replay), "--expect-head", rows[-1]["hash"]) as base:
        endpoint = base + "/api/v1/incidents/"
        rpc = mcp_client(base)
        incidents = [i for i in json.loads(fetch(endpoint[:-1])[1])["items"] if i["title"] == "Power limit"]
        assert {i["subject"] for i in incidents} == set(expected)
        for incident in incidents:
            detail = json.loads(fetch(endpoint + incident["id"])[1])
            assert rpc("tools/call", {"name":"get_incident","arguments":{"id":incident["id"]}})["structuredContent"] == detail
            timeline = detail["feeder_response"]
            assert [point["seq"] for point in timeline["ticks"]] == [r["seq"] for r in ticks]
            for point, original in zip(timeline["ticks"], ticks, strict=True):
                assert point["total_kw"] == original["event"]["total_kw"]
                assert [t["connection"] for t in point["targets"]] == list(expected)
                for target in point["targets"]:
                    resource, floor = expected[target["connection"]]
                    assert (target["resource"], target["floor_kw"]) == (resource, floor)
                    owner = json.loads(fetch(endpoint + target["incident"])[1])
                    assert owner["incident"]["subject"] == target["connection"]
                    receipt = target["peer_receipt"]
                    if target["decision"]["kind"] == "hold":
                        assert receipt is None
                        continue
                    wire = rows[receipt["seq"]-1]["event"]
                    assert wire["connection"] == target["connection"] and wire["msg"] == target["decision"]["msg"]
                    assert wire["stage"] == receipt["stage"] and wire["order_reference"] in admitted
                    assert receipt["refusal_reason"] == ("unable" if wire["stage"] == "reported-failure" else None)
                    assert owner["command"]["message_id"] == wire["msg"]
    return replay


def check_two_target_transport_failure(directory):
    msb, callback = ports()
    path = directory / "failed-two-target.jsonl"
    proc = subprocess.run([LAB, "dispatch-demo", "--closed-loop", "two-target", "--msb-port", str(msb),
                           "--callback-port", str(callback), "--evidence", path], capture_output=True, env=ENV, timeout=10)
    assert proc.returncode == 1
    rows = records(path)
    receipts = [r["event"] for r in rows if r["event"]["type"] == "development-msb-receipt"]
    assert [e["stage"] for e in receipts] == ["submission","unresolved"]
    assert all(e["connection"] == "ems-1" for e in receipts)
    assert sum(r["event"]["type"] == "development-feeder-tick" for r in rows) == 1


def check_closed_loop(directory, scenario):
    replay = closed_loop(directory, scenario)
    rows = records(replay)
    ticks = [r for r in rows if r["event"]["type"] == "development-feeder-tick"]
    assert ticks[0] == rows[0]
    assert all(r["event"]["source"] == "lab-transformer-meter" and r["event"]["asset"] == "T1"
               and r["event"]["rating_kw"] == 18 for r in ticks)
    assert ticks[0]["event"]["targets"][0]["decision"] == {"kind": "limit", "msg": 1, "kw": 7.56}
    assert all(a["event"]["tick_at"] < b["event"]["tick_at"] for a,b in zip(ticks,ticks[1:]))
    orders = [r["event"] for r in rows if r["event"]["type"] in ("command","release")]
    receipts = [r["event"] for r in rows if r["event"]["type"] == "development-msb-receipt"]
    for order in orders:
        assert order["connection"] == "ems-1"
        if order["type"] == "command":
            assert order["reason"]["cause"] in ("relieve", "restore")
        else:
            assert order["asset"] == "T1"
        stages = [r for r in receipts if r["msg"] == order["msg"]]
        assert [r["stage"] for r in stages] == ["submission","accepted","preliminary","reported-success"]
        assert len({r["order_reference"] for r in stages}) == 1
        assert all(r["peer_certificate_sha256"] and r["resource"] == RESOURCE for r in stages)
        assert stages[-1]["issue_checked_at"] is not None
    assert len({r["order_reference"] for r in receipts}) == len(orders)
    values = [r["event"]["total_kw"] for r in ticks]
    if scenario == "restored":
        assert values[:2] == [25,25] and set(values[2:]) == {4}
        assert ticks[1]["event"]["targets"][0]["decision"]["kind"] == "hold"
        assert orders[0]["reason"]["cause"] == "relieve"
        limits = [o["limit"] for o in orders if o["type"] == "command"]
        assert len(limits) > 1 and limits == sorted(set(limits))
        assert orders[-1]["type"] == "release" and ticks[-1]["event"]["targets"][0]["decision"]["kind"] == "release"
    else:
        assert values == [25,None] and len(orders) == 1
        assert any(r["event"].get("alarm") == "not-determinable" for r in rows)
    with serving("--log", str(replay), "--expect-head", rows[-1]["hash"]) as base:
        trends = json.loads(fetch(base + "/api/v1/trends")[1])
        channel, = trends["channels"]
        series = json.loads(fetch(base + "/api/v1/trends/series?" + urlencode(channel))[1])
        assert channel == {"source": "lab-transformer-meter", "kind": "asset", "target": "T1"}
        assert series["evidence_head"] == rows[-1]["hash"] and series["input_sha256"] is None
        assert [sample["kw"] for sample in series["samples"]] == values
        for sample, record in zip(series["samples"], ticks, strict=True):
            assert sample["status"] == ("missing" if record["event"]["total_kw"] is None else "observed")
            assert (sample["row_id"], sample["at"]) == (f"record-{record['seq']}", record["event"]["tick_at"])
        index = json.loads(fetch(base + "/api/v1/incidents")[1])
        rpc = mcp_client(base)
        endpoint = base + "/api/v1/incidents/"
        for issue in (i for i in index["items"] if i["title"] == "Power limit"):
            detail = json.loads(fetch(endpoint + issue["id"])[1])
            response = detail["feeder_response"]
            assert response and [p["total_kw"] for p in response["ticks"]] == values
            assert rpc("tools/call", {"name": "get_incident", "arguments": {"id": issue["id"]}})["structuredContent"] == detail
            for point, original in zip(response["ticks"], ticks, strict=True):
                page = json.loads(fetch(endpoint + response["incident"] + "?offset=" + str(point["offset"]))[1])
                assert original in page["records"] and point["seq"] == original["seq"]
                expected = None if point["targets"][0]["decision"]["kind"] == "hold" else "reported-success"
                receipt = point["targets"][0]["peer_receipt"]
                if expected is None:
                    assert receipt is None
                else:
                    assert receipt["stage"] == expected
                    receipt_page = json.loads(fetch(endpoint + receipt["incident"] + "?offset=" + str(receipt["offset"]))[1])
                    wire, = [r["event"] for r in receipt_page["records"] if r["seq"] == receipt["seq"]]
                    assert wire["stage"] == expected and wire["msg"] == point["targets"][0]["decision"]["msg"]
        assert any(i["title"] == "Power limit" for i in index["items"])
    # A crash after the first durable observation already has lab provenance.
    prefix = directory / f"interrupted-{scenario}.jsonl"
    prefix.write_bytes(replay.read_bytes().splitlines(keepends=True)[0])
    with serving("--log", str(prefix)) as base:
        assert json.loads(fetch(base + "/api/v1/incidents")[1])["source"]["source_mode"].startswith("Development MSB")
    check_field_block(prefix, rows[0]["hash"])


if __name__ == "__main__":
    if sys.argv[3] == "--desk-fixture":
        print(closed_loop(Path(sys.argv[5]), sys.argv[4]))
        sys.exit(0)
    with tempfile.TemporaryDirectory() as tmp:
        for scenario in ("restored", "missing"):
            check_closed_loop(Path(tmp), scenario)
        refused = records(closed_loop(Path(tmp), "restored", "refuse"))
        assert any(r["event"].get("stage") == "reported-failure" for r in refused)
        assert sum(r["event"]["type"] == "development-feeder-tick" for r in refused) == 1
        assert not any(r["event"]["type"] == "release" for r in refused)
        for outcome in ("success", "refuse-first-target"):
            check_two_targets(Path(tmp), outcome)
        check_two_target_transport_failure(Path(tmp))
        tls_exchange(Path(tmp))
        independent_receiver(Path(tmp))
        for scenario in ("success", "refuse", "refuse-release", "preliminary-only"):
            exercise(Path(tmp), scenario)
    print("MSB exchange passed over mutual TLS and bearer HTTP, including mixed two-target delivery, automatic restoration, missing telemetry, peer rejection, issue timing and callback outcomes")
