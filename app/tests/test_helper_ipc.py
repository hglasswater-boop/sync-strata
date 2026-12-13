import pathlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

LAUNCHER = pathlib.Path(__file__).resolve().parents[1] / "launcher"
sys.path.insert(0, str(LAUNCHER))
from helper_ipc import Mailbox, read_request, write_result


class IPCTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.box = Mailbox(self.tmp.name, 7, max_tasks=2, max_payload=32)
        self.addCleanup(lambda: self.box.close(worker_exited=True))

    def test_real_process_roundtrip(self):
        task = self.box.submit(1, b"abcdef", timeout=10)
        code = ("import sys; from helper_ipc import read_request,write_result; "
                "p=sys.argv[1]; data=read_request(p,7,1,32); write_result(p,7,1,data[::-1],32)")
        subprocess.run([sys.executable, "-c", code, str(self.box.directory)],
                       cwd=LAUNCHER, check=True, timeout=5)
        self.assertEqual(self.box.poll(task), b"fedcba")
        with self.assertRaises(ValueError):
            self.box.poll(task)

    def test_timeout_discards_late_result(self):
        with patch("helper_ipc.time.monotonic", return_value=10):
            task = self.box.submit(1, b"x", timeout=1)
        with patch("helper_ipc.time.monotonic", return_value=11):
            with self.assertRaises(TimeoutError):
                self.box.poll(task)
        write_result(self.box.directory, 7, 1, b"late", 32)
        with self.assertRaises(ValueError):
            self.box.poll(task)
        with self.assertRaises(ValueError):
            self.box.submit(1, b"x", timeout=1)

    def test_cancel_does_not_reuse_capacity(self):
        first = self.box.submit(1, b"x", timeout=10)
        self.assertTrue(self.box.cancel(first))
        self.assertFalse(self.box.cancel(first))
        self.box.submit(2, b"y", timeout=10)
        with self.assertRaises(ValueError):
            self.box.submit(3, b"z", timeout=10)

    def test_wrong_generation_and_corrupt_header(self):
        task = self.box.submit(1, b"x", timeout=10)
        with self.assertRaises(ValueError):
            read_request(self.box.directory, 8, 1, 32)
        path = self.box.directory / "1.result"
        path.write_bytes(b"bad")
        with self.assertRaises(ValueError):
            self.box.poll(task)
        with self.assertRaises(ValueError):
            self.box.poll(task)

    def test_limits_and_duplicate_result(self):
        with self.assertRaises(ValueError):
            self.box.submit(1, b"x" * 33, timeout=10)
        task = self.box.submit(1, b"", timeout=10)
        self.assertIsNone(self.box.poll(task))
        self.assertEqual(read_request(self.box.directory, 7, 1, 32), b"")
        with self.assertRaises(ValueError):
            write_result(self.box.directory, 7, 1, b"x" * 33, 32)
        write_result(self.box.directory, 7, 1, b"", 32)
        with self.assertRaises(FileExistsError):
            write_result(self.box.directory, 7, 1, b"again", 32)
        self.assertEqual(self.box.poll(task), b"")

    def test_close_requires_verified_exit(self):
        self.box.submit(1, b"x", timeout=10)
        with self.assertRaises(ValueError):
            self.box.close(worker_exited=False)
        self.assertTrue(self.box.directory.exists())
        self.box.close(worker_exited=True)
        self.assertFalse(self.box.directory.exists())
        with self.assertRaises(ValueError):
            self.box.submit(2, b"x", timeout=10)


if __name__ == "__main__":
    unittest.main()
