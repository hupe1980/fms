"""Three fmsd nodes on one journal: lose the leader during a limit, pause the next, lose the majority."""

import json
import os
from pathlib import Path
import shutil
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from datetime import datetime, timezone
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener
from uuid import uuid4

EDGE, LAB = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
TOKEN = uuid4().hex
ENV = {**os.environ, "FMS_REVIEW_TOKEN": TOKEN}
HTTP = build_opener(ProxyHandler({}))


def ports(n):
    held = [socket.socket() for _ in range(n)]
    try:
        for s in held:
            s.bind(("127.0.0.1", 0))
        return [s.getsockname()[1] for s in held]
    finally:
        for s in held:
            s.close()


def wait(read, what, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = read()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for {what}")


def get(url, token=False):
    try:
        with HTTP.open(Request(url, headers={"Authorization": f"Bearer {TOKEN}"} if token else {}), timeout=2) as r:
            return r.status, r.read()
    except HTTPError as e:
        return e.code, e.read()
    except OSError:
        return 0, b""


class Node:
    def __init__(self, number, folder, common, ops, desk):
        self.number, self.folder, self.ops, self.desk = number, folder, ops, desk
        self.args = [EDGE, "monitor", *common, "--cluster", folder / "cluster.json",
                     "--port", str(desk), "--ops-listen", f"127.0.0.1:{ops}"]
        self.log = folder / "stderr.log"
        self.proc = None

    def start(self, *extra):
        with self.log.open("a") as err:
            self.proc = subprocess.Popen([*self.args, *extra], env=ENV, stderr=err, stdout=subprocess.DEVNULL)

    def view(self):
        assert self.proc.poll() is None, self.log.read_text()
        status, body = get(f"http://127.0.0.1:{self.desk}/api/v1/telemetry", True)
        return json.loads(body) if status == 200 else None

    def leads(self):
        v = self.view()
        return bool(v and v["cluster"]["leader"] == self.number)

    def ready(self):
        return get(f"http://127.0.0.1:{self.ops}/readyz")[0] == 200

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGCONT)
            self.proc.terminate()
            try:
                self.proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


def rows(node):
    lines = []
    for file in sorted((node.folder / "data/recording").glob("0*.jsonl")):
        # The first line is the model; a line without its end is still being written.
        lines += [json.loads(line) for line in file.read_bytes().split(b"\n")[1:-1]]
    return lines


def receipts(node, stage):
    return [r["event"] for r in rows(node) if r["event"]["kind"] == "dispatch" and r["event"]["stage"] == stage]


def leader(nodes):
    return wait(lambda: next((n for n in nodes if n.leads()), None), "a leader")


def refused(port, tls):
    """A handshake with this identity ends without an answer to a request."""
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=5) as raw, tls.wrap_socket(raw) as s:
            s.sendall(b"POST /raft HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n")
            return s.recv(64) == b""
    except (ssl.SSLError, ConnectionError):
        return True


def client(identity=None):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname, context.verify_mode = False, ssl.CERT_NONE
    if identity:
        context.load_cert_chain(identity / "cert.pem", identity / "key.pem")
    return context


def main(folder, cleanup):
    (station, msb, callback), raft, desks = ports(3), ports(3), ports(6)
    subprocess.run([EDGE, "example", "voltage-drop", "--out", folder / "example.json"], check=True, capture_output=True)
    model = json.loads((folder / "example.json").read_bytes())
    del model["rows"]
    (folder / "model.json").write_text(json.dumps(model))
    subprocess.run([EDGE, "example", "voltage-map", "--out", folder / "map.json"], check=True, capture_output=True)
    subprocess.run([LAB, "msb-identities", "--out", folder / "msb"], check=True, capture_output=True)
    subprocess.run([LAB, "cluster-identities", "--out", folder / "nodes"], check=True, capture_output=True)
    subprocess.run([LAB, "cluster-identities", "--out", folder / "foreign"], check=True, capture_output=True)

    config = json.loads((folder / "msb/controller/msb.json").read_bytes())
    config.update(destination=f"https://127.0.0.1:{msb}")
    config["callback"].update(listen=f"127.0.0.1:{callback}", origin=f"https://controller.localhost:{callback}")
    (folder / "msb.json").write_text(json.dumps(config))
    common = ["--model", folder / "model.json", "--map", folder / "map.json", "--station", f"127.0.0.1:{station}",
              "--msb", folder / "msb.json", "--tick-seconds", "1"]
    nodes = []
    for i in range(3):
        home = folder / "nodes" / f"node-{i + 1}"
        cluster = json.loads((home / "cluster.json").read_bytes())
        cluster.update(listen=f"127.0.0.1:{raft[i]}", members={str(j + 1): f"127.0.0.1:{raft[j]}" for j in range(3)})
        (home / "cluster.json").write_text(json.dumps(cluster))
        nodes.append(Node(i + 1, home, common, desks[2 * i], desks[2 * i + 1]))
        cleanup.callback(nodes[-1].stop)

    def background(name, *args):
        with (folder / f"{name}.log").open("w") as err:
            proc = subprocess.Popen([LAB, *args], stderr=err, stdout=subprocess.DEVNULL)
        cleanup.callback(lambda: (proc.poll() is None and proc.kill(), proc.wait()))

    background("station", "iec104-station", "--port", str(station), "--hold-secs", "120")
    for n in nodes[1:]:
        n.start()
    nodes[0].start("--form-cluster")

    # A limit is decided and recorded; the MSB is down, so nobody knows whether it arrived.
    first = leader(nodes)
    wait(lambda: receipts(first, "submission"), "the first limit's submission")
    first.proc.kill()
    first.proc.wait()
    lost_at, lost_wall = time.monotonic(), datetime.now(timezone.utc)
    second = leader([n for n in nodes if n is not first])
    order = receipts(second, "submission")[0]["order_reference"]
    transcript = folder / "msb.jsonl"
    background("peer", "msb-peer", "--tls-dir", folder / "msb/msb", "--msb-port", str(msb), "--callback-port",
               str(callback), "--transcript", transcript)
    confirmed = wait(lambda: receipts(second, "reported-success"), "the MSB's answer on the new leader")
    print(f"limit {order[:8]} of the lost node confirmed on node {second.number} after {time.monotonic() - lost_at:.1f} s")
    assert confirmed[0]["order_reference"] == order, "the new leader repeats the order under its own transaction"
    arrived = {json.loads(line)["order_reference"] for line in transcript.read_text().splitlines()}
    assert arrived == {order}, ("the MSB knows one order", arrived)
    assert not first.log.read_text().count("Repeating order")

    # A node outside the group's issuer, or without a certificate, reaches nothing.
    port = raft[second.number - 1]
    assert refused(port, client()) and refused(port, client(folder / "foreign/node-1"))
    assert not refused(port, client(folder / "nodes/node-1")), "a member is answered"

    # The lost node returns and catches up; then the leader stands still for longer than its lease.
    first.start()
    wait(lambda: first.view() and first.view()["cluster"]["leader"] == second.number and first.view()["last_tick_at"], "the lost node to follow")
    second.proc.send_signal(signal.SIGSTOP)
    third = leader([n for n in nodes if n is not second])
    before = len(rows(third))
    wait(lambda: len(rows(third)) > before + 2, "ticks under the third leader")
    second.proc.send_signal(signal.SIGCONT)
    wait(lambda: second.view() and second.view()["cluster"]["leader"] not in (None, second.number), "the paused leader to step down")

    # Without a majority nothing is decided.
    alone, *others = sorted(nodes, key=lambda n: n is not third)
    for n in others:
        n.proc.send_signal(signal.SIGSTOP)
    wait(lambda: not alone.ready(), "the lone node to withhold")
    held = len(rows(alone))
    time.sleep(3)
    assert len(rows(alone)) == held and not alone.leads(), "a node without a majority records nothing"
    for n in others:
        n.proc.send_signal(signal.SIGCONT)
    wait(lambda: len(rows(alone)) > held + 2, "the group to go on")

    # Every node derived the same evidence, each from its own copy.
    for n in nodes:
        n.stop()
        assert n.proc.returncode == 0, n.log.read_text()
    recorded = [rows(n) for n in nodes]
    shortest = min(map(len, recorded))
    assert shortest > 10 and all(r[:shortest] == recorded[0][:shortest] for r in recorded), [len(r) for r in recorded]
    logs = []
    for n in nodes:
        replayed = json.loads(subprocess.check_output([EDGE, "replay-input", n.folder / "data/recording"]))
        log = (n.folder / "data/recording/evidence.jsonl").read_text().splitlines()
        assert json.loads(log[-1])["hash"] == replayed["evidence_head"] and len(log) == replayed["records"]
        logs.append(log)
    common_log = min(map(len, logs))
    assert common_log > 3 and all(log[:common_log] == logs[0][:common_log] for log in logs), "one evidence log"
    assert first.log.read_text().count("Continuing ") == 1, "the lost node went on with its own recording"
    leads = sum(n.log.read_text().count("This node leads its group") for n in nodes)
    ticks = [datetime.fromisoformat(r["arrived_at"]) for r in recorded[0] if r["event"]["kind"] == "tick"]
    print(f"{leads} leaders in turn, {shortest} rows, {common_log} records of one evidence log; "
          f"the first change cost {gap(ticks, lost_wall):.1f} s without a decision")
    assert gap(ticks, lost_wall) < 10

    # A machine is gone for good: node 4 takes its place, once it is commissioned like the others.
    replaced = Node(4, folder / "nodes/node-1", common, *ports(2))
    cleanup.callback(replaced.stop)
    members = {"2": f"127.0.0.1:{raft[1]}", "3": f"127.0.0.1:{raft[2]}", "4": f"127.0.0.1:{raft[0]}"}
    for n in (nodes[1], nodes[2], replaced):
        cluster = json.loads((n.folder / "cluster.json").read_bytes())
        cluster.update(node=n.number, members=members)
        if n is replaced:
            cluster["data"] = str(n.folder / "data-4")
        (n.folder / "cluster.json").write_text(json.dumps(cluster))
    nodes[1].start()
    nodes[2].start()
    commissioned, replaced.args = replaced.args, [a if a != "1" else "2" for a in replaced.args]
    replaced.start()
    wait(lambda: "another feeder model" in replaced.log.read_text(), "a node commissioned differently to be refused")
    replaced.stop()
    replaced.args = commissioned
    replaced.start()
    wait(lambda: replaced.view() and replaced.view()["head"] and replaced.ready(), "the new node to follow")
    leading = leader([nodes[1], nodes[2], replaced])
    wait(lambda: leading.view()["cluster"]["spare"] == 1, "one node to spare again")
    renew([nodes[1], nodes[2], replaced], folder)


def recording(node):
    return Path(json.loads((node.folder / "cluster.json").read_bytes())["data"]) / "recording"


def renew(nodes, folder):
    """A new journal goes on with the old recording, on the nodes that hold all of it."""
    for n in nodes:
        n.stop()
        assert n.proc.returncode == 0, n.log.read_text()
    state = {n: json.loads(sorted(recording(n).glob("0*.jsonl"))[-1].read_bytes().split(b"\n")[0])["start"]["position"] for n in nodes}
    longest = max(nodes, key=lambda n: state[n]["rows"])
    other = next(n for n in nodes if n is not longest)
    for n in nodes:
        shutil.rmtree(recording(n).parent / "journal")
        if n is not longest:
            shutil.rmtree(recording(n))
        if n not in (longest, other):
            shutil.copytree(recording(longest), recording(n))
    for n in nodes:
        n.start(*(["--form-cluster"] if n is longest else []))
    wait(lambda: "copy the directory `recording`" in other.log.read_text(), "a node without the recording to be refused")
    leading = leader([n for n in nodes if n is not other])
    wait(lambda: rows_of(leading) > state[longest]["rows"] + 2, "ticks in the new journal")
    log = (recording(leading) / "evidence.jsonl").read_text().splitlines()
    before = state[longest]["records"]
    assert json.loads(log[before - 1])["hash"] == state[longest]["head"], "the same log goes on"


def rows_of(node):
    return sum(len(f.read_bytes().split(b"\n")) - 2 for f in recording(node).glob("0*.jsonl"))


def gap(ticks, lost):
    """The longest time between two ticks around the loss of the first leader."""
    near = [t for t in ticks if abs((t - lost).total_seconds()) < 12]
    return max((b - a).total_seconds() for a, b in zip(near, near[1:]))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="fms-failover-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        try:
            main(root, stack)
        except BaseException:
            for log in sorted(root.rglob("*.log")):
                print(f"--- {log.relative_to(root)}\n{log.read_text()[-2500:]}", file=sys.stderr)
            raise
