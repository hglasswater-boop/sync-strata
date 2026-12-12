import os
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "launcher"))
from helper_process import JobWorker


class FakeJob:
    def __init__(self, ready=True, graceful=True, force=True):
        self.ready = ready
        self.graceful = graceful
        self.force = force
        self.active = False
        self.root = False
        self.kills = 0
        self.closed = False

    def start(self, argv, env):
        self.env = env
        self.active = self.root = True
        if self.ready:
            pathlib.Path(env["STRATA_HELPER_READY"]).write_text(env["STRATA_HELPER_NONCE"], encoding="ascii")

    def status(self):
        if self.graceful and pathlib.Path(self.env["STRATA_HELPER_STOP"]).exists():
            self.active = self.root = False
        return self.root, self.active

    def terminate(self):
        self.kills += 1
        if self.force:
            self.active = self.root = False

    def close(self):
        self.closed = True


class WorkerTests(unittest.TestCase):
    def worker(self, job):
        w = JobWorker([sys.executable], start_timeout=0.03, stop_timeout=0.03,
                      kill_timeout=0.03, backend_factory=lambda: job)
        self.addCleanup(lambda: w.stop() if w.exited() is not True else None)
        return w

    def test_ready_and_graceful_stop(self):
        job = FakeJob()
        w = self.worker(job)
        self.assertTrue(w.start({"CUDA_VISIBLE_DEVICES": "GPU-test"}))
        self.assertFalse(w.exited())
        self.assertEqual(job.env["CUDA_VISIBLE_DEVICES"], "GPU-test")
        path = pathlib.Path(job.env["STRATA_HELPER_READY"]).parent
        w.stop()
        self.assertTrue(w.exited())
        self.assertTrue(job.closed)
        self.assertFalse(path.exists())
        self.assertEqual(job.kills, 0)

    def test_timeout_forces_only_owned_job(self):
        job = FakeJob(graceful=False)
        w = self.worker(job)
        self.assertTrue(w.start({}))
        w.stop()
        self.assertEqual(job.kills, 1)
        self.assertTrue(w.exited())

    def test_unconfirmed_kill_retains_resources(self):
        job = FakeJob(graceful=False, force=False)
        w = self.worker(job)
        self.assertTrue(w.start({}))
        with self.assertRaises(TimeoutError):
            w.stop()
        self.assertFalse(w.exited())
        self.assertFalse(job.closed)
        job.force = True
        w.stop()
        self.assertTrue(w.exited())

    def test_missing_ready_is_not_success(self):
        job = FakeJob(ready=False)
        w = self.worker(job)
        self.assertFalse(w.start({}))
        self.assertFalse(w.exited())
        w.stop()
        self.assertTrue(w.exited())

    def test_root_exited_with_children_is_unknown(self):
        job = FakeJob(graceful=False)
        w = self.worker(job)
        self.assertTrue(w.start({}))
        job.root = False
        self.assertIsNone(w.exited())
        w.stop()
        self.assertTrue(w.exited())

    def test_invalid_inputs(self):
        for argv, timeout in [(["relative.exe"], 1), ([sys.executable], float("nan")), ([sys.executable], 0)]:
            with self.assertRaises(ValueError):
                JobWorker(argv, start_timeout=timeout)

    @unittest.skipUnless(os.name == "nt", "Windows Job Object integration")
    def test_windows_real_process_and_descendant(self):
        code = (
            "import os,pathlib,subprocess,sys,time; "
            "subprocess.Popen([sys.executable,'-c','import time; time.sleep(60)']); "
            "pathlib.Path(os.environ['STRATA_HELPER_READY']).write_text(os.environ['STRATA_HELPER_NONCE']); "
            "time.sleep(60)"
        )
        w = JobWorker([sys.executable, "-c", code], start_timeout=10, stop_timeout=0.1, kill_timeout=5)
        try:
            self.assertTrue(w.start(dict(os.environ)))
            w.stop()
            self.assertTrue(w.exited())
        finally:
            if w.exited() is not True:
                w.stop()


if __name__ == "__main__":
    unittest.main()
