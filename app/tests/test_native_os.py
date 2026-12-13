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


class NativeInstalledPathsTest(unittest.TestCase):
    def test_installed_values(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        for value, expected in (("64.125", 64.125), ("unknown", None)):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_installed_mem_gib", side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "installed-memory-v1\n" + value + "\n")) as run:
                self.assertEqual(oscompat.installed_mem_gib(), expected)
                self.assertEqual(run.call_args.args[0], [exe, "installed-memory-v1"])
                self.assertEqual(run.call_args.kwargs["timeout"], 35)
        for bad in ("nan", "inf", "-1", "0", "64\nextra", ""):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_installed_mem_gib", return_value=32.0), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "installed-memory-v1\n" + bad + "\n")):
                self.assertEqual(oscompat.installed_mem_gib(), 32.0)

    def test_path_protocol(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        path = str(Path.cwd() / "日本語 folder")
        for command, call, legacy in (("home-v1", oscompat.default_home, "_legacy_default_home"),
                                       ("models-v1", lambda: oscompat.default_models_dir(path), "_legacy_default_models_dir")):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, legacy, side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, command + "\n" + path.encode("utf-8").hex() + "\n")) as run:
                self.assertEqual(call(), path)
                self.assertEqual(run.call_args.args[0][:2], [exe, command])
            for bad in ("", "0", "zz", "ff", "00", "61 62", "61\n62"):
                with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                     patch.object(oscompat, legacy, return_value="reference"), \
                     patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, command + "\n" + bad + "\n")):
                    self.assertEqual(call(), "reference")

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_installed_and_paths(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        custom = str(Path.cwd() / "日本語 folder")
        for config in ("", custom, "relative"):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe), "SYNC_RAM_INSTALLED_GIB": "64.125",
                                         "LOCALAPPDATA": config, "XDG_CONFIG_HOME": config, "XDG_DATA_HOME": config}):
                expected_home = oscompat._legacy_default_home()
                expected_models = oscompat._legacy_default_models_dir(expected_home)
                self.assertEqual(oscompat._legacy_installed_mem_gib(), 64.125)
                with patch.object(oscompat, "_legacy_default_home", side_effect=AssertionError("legacy called")), \
                     patch.object(oscompat, "_legacy_default_models_dir", side_effect=AssertionError("legacy called")), \
                     patch.object(oscompat, "_legacy_installed_mem_gib", side_effect=AssertionError("legacy called")):
                    self.assertEqual(os.path.normpath(oscompat.default_home()), os.path.normpath(expected_home))
                    self.assertEqual(os.path.normpath(oscompat.default_models_dir(expected_home)), os.path.normpath(expected_models))
                    self.assertEqual(oscompat.installed_mem_gib(), 64.125)
        for args in (["installed-memory-v1", "extra"], ["home-v1"], ["home-v1", "home", "extra"], ["models-v1", "home"]):
            self.assertNotEqual(subprocess.run([str(exe), *args], capture_output=True).returncode, 0)


class NativeProcessCreatedTest(unittest.TestCase):
    def test_protocol_and_fallback(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        for value, expected in (("123456789", 123456789), ("0", 0), ("unknown", None)):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_proc_created", side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "proc-created-v1\n" + value + "\n")) as run:
                self.assertEqual(oscompat.proc_created(123), expected)
                self.assertEqual(run.call_args.args[0], [exe, "proc-created-v1", "123"])
        for bad in ("", "-1", "1.0", "18446744073709551616", "1\n2"):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_proc_created", return_value=42), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "proc-created-v1\n" + bad + "\n")):
                self.assertEqual(oscompat.proc_created(123), 42)
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), patch.object(oscompat.subprocess, "run") as run:
            self.assertIsNone(oscompat.proc_created(0))
            run.assert_not_called()

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_process_identity(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        try:
            expected = oscompat._legacy_proc_created(child.pid)
            self.assertIsNotNone(expected)
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}), \
                 patch.object(oscompat, "_legacy_proc_created", side_effect=AssertionError("legacy called")):
                self.assertEqual(oscompat.proc_created(child.pid), expected)
                self.assertEqual(oscompat.proc_created(child.pid), expected)
                child.terminate()
                child.wait(timeout=10)
                self.assertIsNone(oscompat.proc_created(child.pid))
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=10)
        for args in (["proc-created-v1"], ["proc-created-v1", "-1"], ["proc-created-v1", "1", "extra"]):
            self.assertNotEqual(subprocess.run([str(exe), *args], capture_output=True).returncode, 0)


class NativeProcessPairsTest(unittest.TestCase):
    def test_protocol_and_fallback(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        for payload, expected in (("0\t0\n123\t42\n", [(0, 0), (123, 42)]), ("", [])):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_proc_pairs", side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "proc-pairs-v1\n" + payload)) as run:
                self.assertEqual(oscompat.proc_pairs(), expected)
                self.assertEqual(run.call_args.args[0], [exe, "proc-pairs-v1"])
        for bad in ("1\n", "1\t2\t3\n", "-1\t2\n", "1\t4294967296\n", "1\t\n", "\n"):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_proc_pairs", return_value=[(42, 1)]), \
                 patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "proc-pairs-v1\n" + bad)):
                self.assertEqual(oscompat.proc_pairs(), [(42, 1)])
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": ""}), \
             patch.object(oscompat, "_legacy_proc_pairs", return_value=[(42, 1)]), \
             patch.object(oscompat.subprocess, "run") as run:
            self.assertEqual(oscompat.proc_pairs(), [(42, 1)])
            run.assert_not_called()

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_parent_child(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        try:
            pair = (child.pid, os.getpid())
            self.assertIn(pair, oscompat._legacy_proc_pairs())
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}), \
                 patch.object(oscompat, "_legacy_proc_pairs", side_effect=AssertionError("legacy called")):
                self.assertIn(pair, oscompat.proc_pairs())
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=10)
        self.assertNotEqual(subprocess.run([str(exe), "proc-pairs-v1", "extra"], capture_output=True).returncode, 0)


class NativeTerminateTest(unittest.TestCase):
    def test_native_never_retries_destructive_operation(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        for response, expected in (
            (subprocess.CompletedProcess([], 0, "proc-terminate-v1\n1\n"), True),
            (subprocess.CompletedProcess([], 0, "proc-terminate-v1\n0\n"), False),
            (subprocess.CompletedProcess([], 1, ""), False),
            (subprocess.CompletedProcess([], 0, "proc-terminate-v1\n1\nextra\n"), False),
            (subprocess.TimeoutExpired(exe, 6), False),
            (OSError("missing"), False),
        ):
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
                 patch.object(oscompat, "_legacy_terminate", side_effect=AssertionError("legacy called")), \
                 patch.object(oscompat.subprocess, "run", side_effect=[response]) as run:
                self.assertEqual(oscompat.terminate(123, 456), expected)
                self.assertEqual(run.call_args.args[0], [exe, "proc-terminate-v1", "123", "456"])
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), \
             patch.object(oscompat, "_legacy_terminate", side_effect=AssertionError("legacy called")), \
             patch.object(oscompat.subprocess, "run") as run:
            self.assertFalse(oscompat.terminate(123))
            self.assertFalse(oscompat.terminate(0, 456))
            self.assertFalse(oscompat.terminate(1, 456))
            self.assertFalse(oscompat.terminate(os.getpid(), 456))
            run.assert_not_called()

    def test_legacy_identity_check(self):
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": ""}), \
             patch.object(oscompat, "_legacy_proc_created", return_value=456), \
             patch.object(oscompat, "_legacy_terminate", return_value=True) as old:
            self.assertFalse(oscompat.terminate(123, 789))
            old.assert_not_called()
            self.assertTrue(oscompat.terminate(123, 456))
            old.assert_called_once_with(123)

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1", "requires built Rust binary")
    def test_actual_checked_termination(self):
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / ("sync-native" + oscompat.EXE)
        self.assertTrue(exe.is_file(), exe)
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        try:
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}), \
                 patch.object(oscompat, "_legacy_terminate", side_effect=AssertionError("legacy called")):
                created = oscompat.proc_created(child.pid)
                self.assertIsNotNone(created)
                self.assertFalse(oscompat.terminate(child.pid, created + 1))
                self.assertIsNone(child.poll())
                self.assertTrue(oscompat.terminate(child.pid, created))
                child.wait(timeout=10)
                self.assertFalse(oscompat.terminate(child.pid, created))
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=10)


class NativeRestrictTest(unittest.TestCase):
    def test_protocol(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), patch.object(oscompat, "_legacy_restrict") as old:
            for payload in ("1", "0", "1\nextra"):
                with patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "restrict-v1\n" + payload + "\n")) as run:
                    if payload == "1":
                        self.assertIsNone(oscompat.restrict("a b"))
                    else:
                        with self.assertRaises(OSError):
                            oscompat.restrict("a b")
                    self.assertEqual(run.call_args.args[0], [exe, "restrict-v1", "a b"])
            old.assert_not_called()

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1" and not oscompat.IS_WIN, "requires Unix Rust binary")
    def test_actual_permissions(self):
        import tempfile
        import stat
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / "sync-native"
        with tempfile.TemporaryDirectory() as tmp:
            for directory in (False, True):
                p = Path(tmp) / ("dir" if directory else "file")
                if directory:
                    p.mkdir()
                else:
                    p.touch()
                p.chmod(0o777)
                oscompat._legacy_restrict(p)
                expected = stat.S_IMODE(p.stat().st_mode)
                p.chmod(0o777)
                with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe)}):
                    oscompat.restrict(p)
                self.assertEqual(stat.S_IMODE(p.stat().st_mode), expected)


class NativeOpenUrlTest(unittest.TestCase):
    def test_protocol(self):
        exe = str(Path.cwd() / ("sync-native" + oscompat.EXE))
        url = "https://localhost:8080/a?x=1&y=2"
        with patch.dict(os.environ, {"SYNC_NATIVE_EXE": exe}), patch.object(oscompat, "_legacy_open_url") as old:
            for payload in ("1", "0", "1\nextra"):
                with patch.object(oscompat.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "open-url-v1\n" + payload + "\n")) as run:
                    if payload == "1":
                        self.assertIsNone(oscompat.open_url(url))
                    else:
                        with self.assertRaises(OSError):
                            oscompat.open_url(url)
                    self.assertEqual(run.call_args.args[0], [exe, "open-url-v1", url])
            old.assert_not_called()

    @unittest.skipUnless(os.environ.get("SYNC_NATIVE_TEST") == "1" and not oscompat.IS_WIN, "requires Linux Rust binary")
    def test_fake_browser(self):
        import tempfile
        import time
        exe = Path(__file__).resolve().parents[1] / "helper-native/control/target/debug" / "sync-native"
        with tempfile.TemporaryDirectory() as tmp:
            opener = Path(tmp) / "xdg-open"
            result = Path(tmp) / "result"
            opener.write_text('#!/bin/sh\nprintf "%s" "$1" > "$RESULT"\n')
            opener.chmod(0o700)
            url = "https://localhost/a?x=1&y=2"
            with patch.dict(os.environ, {"SYNC_NATIVE_EXE": str(exe), "PATH": tmp, "RESULT": str(result)}):
                oscompat.open_url(url)
                for _ in range(100):
                    if result.exists() and result.read_text() == url:
                        break
                    time.sleep(0.02)
                self.assertEqual(result.read_text(), url)
                with self.assertRaises(OSError):
                    oscompat.open_url("file:///tmp/example")


if __name__ == "__main__":
    unittest.main()
