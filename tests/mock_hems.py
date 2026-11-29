"""Regression checks for the LPC development launcher and its response deadlines."""

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from hems_check import process, receive


class LauncherTests(unittest.TestCase):
    def test_invalid_requests_fail_before_launch(self):
        for args in [
            ["steuerbox", "--limit", "nan"],
            ["steuerbox", "--limit", "inf"],
            ["steuerbox", "--limit", "-1"],
            ["steuerbox", "--release", "--limit", "6000"],
            ["steuerbox", "--for", "10"],
            ["steuerbox", "--limit", "6000", "--for", "0"],
            ["steuerbox", "--dial", "localhost:99999"],
            ["household", "--floor", "6000", "--failsafe", "4200"],
            ["household", "--trust", "abc"],
            ["household", "--port", "65536"],
            ["demo", "--unknown"],
        ]:
            with self.subTest(args=args):
                result = subprocess.run(
                    [ROOT / "scripts/mock-hems", *args],
                    check=False,
                    capture_output=True,
                    timeout=5,
                )
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn(b"error:", result.stderr)


class ResponseTests(unittest.IsolatedAsyncioTestCase):
    async def test_peer_diagnostics_are_private_on_failure(self):
        async with process(
            sys.executable, "-c", "print('private-test-marker')"
        ) as peer:
            with self.assertRaises(RuntimeError) as failure:
                await receive(peer, r"expected response")
            self.assertNotIn("private-test-marker", str(failure.exception))

    async def test_silence_or_exit_cannot_confirm_a_write(self):
        for code in ["print('request sent')", "import time; time.sleep(10)"]:
            async with process(sys.executable, "-c", code) as peer:
                with self.assertRaisesRegex(RuntimeError, "Missing"):
                    await receive(
                        peer, r"accepted, answering msgCounter (\d+)", timeout=0.2
                    )
            self.assertIsNotNone(peer.returncode)


if __name__ == "__main__":
    unittest.main()
