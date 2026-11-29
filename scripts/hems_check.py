"""Run isolated LPC development peers and verify the guard's wire-level responses."""

import asyncio
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
import uuid
from contextlib import asynccontextmanager
from datetime import datetime
from decimal import Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LAUNCH = ROOT / "scripts/mock-hems"
GO_REV = "0aa83d264add807f8bd5f54aabd7ba82fd9e8c04"
SKI = r"│ SKI\s+([\dA-Fa-f ]+)"
TIMEOUT = 45


@asynccontextmanager
async def process(*args):
    proc = await asyncio.create_subprocess_exec(
        *map(str, args),
        stdin=subprocess.DEVNULL,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.STDOUT,
    )
    try:
        yield proc
    finally:
        if proc.returncode is None:
            proc.terminate()
        try:
            await asyncio.wait_for(proc.communicate(), 5)
        except TimeoutError:
            proc.kill()
            await proc.communicate()


async def receive(proc, pattern, timeout=TIMEOUT):
    # The Go EVSE prints its generated private key during startup. Never relay
    # arbitrary subprocess output, including on startup failure or timeout.
    try:
        async with asyncio.timeout(timeout):
            while line := await proc.stdout.readline():
                match = re.search(pattern, line.decode(errors="replace").strip())
                if match:
                    return match
    except TimeoutError:
        raise RuntimeError(f"Missing {pattern!r} after {timeout:g}s") from None
    raise RuntimeError(
        f"Missing {pattern!r}: peer output closed (exit status {proc.returncode})"
    )


def go_binary():
    directory = ROOT / "target/mock-hems/tools" / GO_REV
    binary = directory / "evse"
    if not binary.is_file():
        directory.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["go", "install", "github.com/enbility/eebus-go/examples/evse@" + GO_REV],
            env={**os.environ, "GOBIN": str(directory)},
            check=True,
            stdout=sys.stderr,
        )
    return binary


def reference_command(directory):
    """Take a fresh FMS decision, preserving watts and its full window in simulated time."""
    subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--release",
            "--locked",
            "--",
            "sim",
            "cold-snap",
            "--seed",
            "1",
            "--out",
            directory,
        ],
        cwd=ROOT,
        stdout=subprocess.DEVNULL,
        check=True,
    )
    with (directory / "evidence.jsonl").open() as records:
        for line in records:
            record = json.loads(line, parse_float=Decimal)
            cmd = record["event"]
            if cmd["type"] == "command" and cmd["attempt"] == 1:
                window = datetime.fromisoformat(
                    cmd["valid_until"]
                ) - datetime.fromisoformat(record["at"])
                power = cmd["limit"] * 1000
                seconds = window.total_seconds()
                if power != int(power) or seconds <= 0 or not seconds.is_integer():
                    raise ValueError(
                        "Reference command needs whole watts and a positive whole-second window"
                    )
                return int(power), int(seconds), cmd["msg"]
    raise ValueError("Reference day emitted no command")


async def exercise(kind, state, go, command):
    suffix = uuid.uuid4().hex[:8]
    guard_args = [
        LAUNCH,
        "steuerbox",
        "--state",
        state / "guard",
        "--port",
        "0",
        "--name",
        "FMS-Guard-" + suffix,
    ]
    async with process(*guard_args) as guard:
        guard_ski = (await receive(guard, SKI))[1].replace(" ", "")
    if kind == "rust":
        peer_args = [
            LAUNCH,
            "household",
            "--state",
            state / "household",
            "--port",
            "0",
            "--name",
            "FMS-House-" + suffix,
            "--trust",
            guard_ski,
        ]
    else:
        # The Go example requires a nonzero port and generates its own transient identity.
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        peer_args = [go, "-port", port, "-remoteski", guard_ski.lower()]

    results = []
    async with process(*peer_args) as peer:
        if kind == "rust":
            ski = (await receive(peer, SKI))[1].replace(" ", "")
            port = (await receive(peer, r"listening on .*:(\d+)"))[1]
        else:
            ski = (await receive(peer, r"Local SKI:\s*([0-9a-fA-F]{40})"))[1]
        address = f"127.0.0.1:{port}"

        async def write(operation, watts, *flags, refusal=False):
            async with process(
                *guard_args, "--dial", address, "--trust", ski, *flags
            ) as guard:
                reply_pattern = rf"\[box\]\s+{watts} W (accepted, answering msgCounter (\d+)|refused: (.+))"
                response = await receive(guard, reply_pattern)
                if operation == "recovery" and response[3]:
                    # After reconnect, a receiver can still be waiting for a fresh heartbeat.
                    # Leave this guard alive for its LPC retry and require a real acceptance.
                    results.append(
                        {
                            "peer": kind,
                            "operation": "recovery-first-write",
                            "watts": watts,
                            "verdict": "refused",
                            "error": response[3],
                        }
                    )
                    response = await receive(guard, reply_pattern, timeout=95)
                if bool(response[3]) != refusal:
                    raise RuntimeError(
                        f"{kind} {operation}: unexpected response {response[1]}"
                    )
                row = {
                    "peer": kind,
                    "operation": operation,
                    "watts": watts,
                    "verdict": "refused" if refusal else "acknowledged",
                }
                if operation == "release":
                    del row["watts"]
                elif operation == "timed-limit":
                    row["duration_seconds"] = 3
                if operation == "reference-command":
                    row.update(duration_seconds=command[1], fms_message=command[2])
                if refusal:
                    row["error"] = response[3]
                else:
                    row["write_counter"] = int(response[2])
                results.append(row)
                if kind == "rust" and operation == "timed-limit":
                    await receive(peer, r"lpc:duration\s+3 s")
                    await receive(peer, r"lpc:isActive\s+true")
                    await receive(peer, r"lpc:isActive\s+false", timeout=15)
                    results.append(
                        {
                            "peer": kind,
                            "operation": "expiry",
                            "verdict": "observed on mock",
                        }
                    )

        await write("timed-limit", 6000, "--limit", "6000", "--for", "3")
        watts, seconds, _ = command
        await write(
            "reference-command", watts, "--limit", str(watts), "--for", str(seconds)
        )
        if kind == "rust":
            # The guard process just stopped. Observe this transition after the active write,
            # so the initial failsafe state at power-on cannot satisfy the assertion.
            await receive(peer, rf"lpc:limit\s+{watts} W")
            await receive(peer, r"lpc:isActive\s+true")
            print(
                "Rust household: waiting for the 120-second heartbeat timeout…",
                file=sys.stderr,
                flush=True,
            )
            await receive(peer, r"lpc:state\s+failsafe state", timeout=145)
            await receive(peer, r"lpc:effectiveLimit\s+4200 W")
            results.append(
                {
                    "peer": kind,
                    "operation": "heartbeat-outage",
                    "verdict": "observed on mock",
                }
            )
            await write("recovery", 6500, "--limit", "6500")
            await receive(peer, r"lpc:state\s+limited")
            await receive(peer, r"lpc:limit\s+6500 W")
        await write("release", 0, "--release")
        if kind == "rust":
            await write("below-floor", 3000, "--limit", "3000", refusal=True)
    return results


def run_check(selected_peer, as_json, rust_version):
    if not hasattr(asyncio, "timeout"):
        raise RuntimeError("The interoperability check requires Python 3.11 or newer")
    # Install before starting any protocol deadlines.
    subprocess.run([LAUNCH, "demo"], stdout=subprocess.DEVNULL, check=True)
    peers = ["rust", "go"] if selected_peer == "both" else [selected_peer]
    go = go_binary() if "go" in peers else None
    rows = []
    with tempfile.TemporaryDirectory(prefix="fms-reference-") as bundle:
        command = reference_command(Path(bundle))
    for peer in peers:
        print(
            f"Testing {peer} peer with FMS message {command[2]} ({command[0]} W for {command[1]} s)…",
            file=sys.stderr,
            flush=True,
        )
        with tempfile.TemporaryDirectory(prefix="fms-lpc-") as state:
            rows.extend(asyncio.run(exercise(peer, Path(state), go, command)))
    if as_json:
        print(
            json.dumps(
                {
                    "rust_eebus": rust_version,
                    "go_revision": GO_REV if go else None,
                    "results": rows,
                },
                indent=2,
            )
        )
    else:
        for row in rows:
            print(f"{row['peer']:5}  {row['operation']:14}  {row['verdict']}")
    return 0
