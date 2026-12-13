"""Compatibility checks for the launcher-to-Rust TCP observation."""
import os
import socket
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "launcher"))
import oscompat


class NativePortsTest(unittest.TestCase):
    def test_default_and_relative_use_reference(self):
        for value in ("", "relative/sync-native"):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": value}), \
                 patch.object(oscompat, "_legacy_listen_ports", return_value={42}), \
                 patch.object(oscompat.subprocess, "run") as run:
                self.assertEqual(oscompat.listen_ports(), {42})
                run.assert_not_called()

    def test_native_result_and_empty_set(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        for output, expected in (("ports-v1\n443\n8080\n", {443, 8080}), ("ports-v1\n", set())):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_listen_ports", side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, output)) as run:
                self.assertEqual(oscompat.listen_ports(), expected)
                self.assertEqual(run.call_args.args[0], [exe, "ports-v1"])
                self.assertEqual(run.call_args.kwargs["timeout"], 5)

    def test_failure_falls_back(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        responses = [
            subprocess.CompletedProcess([], 1, "ports-v1\n"),
            subprocess.CompletedProcess([], 0, "wrong-version\n443\n"),
            subprocess.CompletedProcess([], 0, "ports-v1\n65536\n"),
            subprocess.CompletedProcess([], 0, "ports-v1\n-1\n"),
            subprocess.CompletedProcess([], 0, "ports-v1\n\n"),
            OSError("missing"),
            subprocess.TimeoutExpired(exe, 5),
            UnicodeError("bad output"),
        ]
        for response in responses:
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_listen_ports", return_value={42}), \
                 patch.object(oscompat.subprocess, "run", side_effect=[response]):
                self.assertEqual(oscompat.listen_ports(), {42})

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_launcher_calls_rust(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            port = sock.getsockname()[1]
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}):
                reference = oscompat._legacy_listen_ports()
                self.assertIn(port, reference)
                with patch.object(oscompat, "_legacy_listen_ports", side_effect=AssertionError("legacy called")):
                    self.assertIn(port, oscompat.listen_ports())
            extra = subprocess.run([str(exe), "ports-v1", "extra"], capture_output=True)
            self.assertNotEqual(extra.returncode, 0)


class NativeMemoryCpuTest(unittest.TestCase):
    def test_native_values_and_fallback(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        cases = [
            (oscompat.mem_gib, "_legacy_mem_gib", "memory-v1", "64\n20\n", (64.0, 20.0), (8.0, 2.0)),
            (oscompat.cpu_flags, "_legacy_cpu_flags", "cpu-v1", "1\n0\n", (True, False), (False, True)),
        ]
        for call, legacy, command, payload, expected, fallback in cases:
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, legacy, side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, command + "\n" + payload)) as run:
                self.assertEqual(call(), expected)
                self.assertEqual(run.call_args.args[0], [exe, command])
            for bad in ("", "0\n0\nextra\n", "NaN\n1\n", "1\n2\n", "-1\n0\n"):
                with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                     patch.object(oscompat, legacy, return_value=fallback), \
                     patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, command + "\n" + bad)):
                    self.assertEqual(call(), fallback)
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": ""}), \
                 patch.object(oscompat, legacy, return_value=fallback), \
                 patch.object(oscompat.subprocess, "run") as run:
                self.assertEqual(call(), fallback)
                run.assert_not_called()

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_memory_cpu(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        reference_total, _ = oscompat._legacy_mem_gib()
        reference_cpu = oscompat._legacy_cpu_flags()
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}), \
             patch.object(oscompat, "_legacy_mem_gib", side_effect=AssertionError("legacy called")), \
             patch.object(oscompat, "_legacy_cpu_flags", side_effect=AssertionError("legacy called")):
            total, available = oscompat.mem_gib()
            self.assertEqual(total, reference_total)
            self.assertTrue(0 <= available <= total)
            self.assertEqual(oscompat.cpu_flags(), reference_cpu)
        for command in ("memory-v1", "cpu-v1"):
            self.assertNotEqual(subprocess.run([str(exe), command, "extra"], capture_output=True).returncode, 0)


if __name__ == "__main__":
    unittest.main()
