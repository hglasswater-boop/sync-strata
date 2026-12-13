import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "launcher"))
from helper_manager import HelperManager

UUID = "GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"


class FakeWorker:
    def __init__(self):
        self.running = False
        self.stop_fails = False
        self.start_fails = False
        self.stops = 0

    def start(self, env):
        self.env = env
        self.running = True
        if self.start_fails:
            raise OSError("start failed")
        return True

    def stop(self):
        self.stops += 1
        if self.stop_fails:
            raise OSError("stop failed")
        self.running = False

    def exited(self):
        return not self.running


class ManagerTests(unittest.TestCase):
    def setUp(self):
        self.workers = []
        self.free = 8192
        self.idle = True
        self.fail_start = False

        def factory():
            w = FakeWorker()
            w.start_fails = self.fail_start
            self.workers.append(w)
            return w

        self.m = HelperManager(UUID, factory, lambda: self.free,
                               lambda: self.idle, min_free_mib=4096)

    def test_attach_detach_reattach(self):
        g = self.m.attach()
        w = self.workers[0]
        self.assertEqual(w.env["CUDA_VISIBLE_DEVICES"], UUID)
        task = self.m.state.submit()
        op, cancelled = self.m.acquire("image", "1", 4096)
        self.assertEqual(cancelled, (task,))
        self.assertFalse(self.m.state.accept(*task))
        self.assertTrue(w.exited())
        self.assertEqual(op.state, "detached")
        with self.assertRaises(ValueError):
            self.m.attach()
        self.assertTrue(self.m.release(op.lease_id))
        self.assertEqual(len(self.workers), 1)
        self.assertGreater(self.m.attach(), g)

    def test_stop_failure_retains_worker_and_blocks_attach(self):
        self.m.attach()
        w = self.workers[0]
        w.stop_fails = True
        op, _ = self.m.acquire("image", "1", 0)
        self.assertEqual(op.state, "failed")
        with self.assertRaises(ValueError):
            self.m.attach()
        self.assertEqual(len(self.workers), 1)
        w.stop_fails = False
        op, _ = self.m.acquire("image", "2", 0)
        self.assertEqual(op.state, "detached")

    def test_start_failure_retains_live_worker(self):
        self.fail_start = True
        with self.assertRaises(RuntimeError):
            self.m.attach()
        self.assertEqual(self.m.state.snapshot()["state"], "FAULTED")
        self.assertTrue(self.workers[0].running)
        with self.assertRaises(ValueError):
            self.m.attach()
        self.assertEqual(len(self.workers), 1)

    def test_observation_after_stop_and_idempotency(self):
        self.m.attach()
        w = self.workers[0]
        self.m.free_mib = lambda: 8192 if w.exited() else 0
        op, _ = self.m.acquire("image", "1", 4096)
        self.assertEqual(op.state, "detached")
        self.assertEqual(self.m.acquire("image", "1", 4096), (op, ()))
        self.assertEqual(w.stops, 1)

    def test_unknown_free_or_external_busy_fails_closed(self):
        self.idle = False
        with self.assertRaises(ValueError):
            self.m.attach()
        self.idle = True
        self.free = None
        with self.assertRaises(ValueError):
            self.m.attach()
        op, _ = self.m.acquire("image", "1", 0)
        self.assertEqual(op.state, "failed")
        self.assertEqual(self.workers, [])

    def test_attach_does_not_discard_tasks_after_unexpected_exit(self):
        g = self.m.attach()
        task = self.m.state.submit()
        self.workers[0].running = False
        with self.assertRaises(ValueError):
            self.m.attach()
        self.assertEqual(self.m.poll(), (task,))
        self.assertGreater(self.m.attach(), g)

    def test_unknown_liveness_faults_without_losing_worker(self):
        self.m.attach()
        task = self.m.state.submit()
        w = self.workers[0]
        w.exited = lambda: None
        self.assertEqual(self.m.poll(), (task,))
        self.assertEqual(self.m.state.snapshot()["state"], "FAULTED")
        with self.assertRaises(ValueError):
            self.m.attach()
        self.assertEqual(len(self.workers), 1)

    def test_poll_detects_unexpected_exit(self):
        self.m.attach()
        task = self.m.state.submit()
        self.workers[0].running = False
        self.assertEqual(self.m.poll(), (task,))
        self.assertEqual(self.m.state.snapshot()["state"], "FAULTED")
        self.assertFalse(self.m.state.accept(*task))
        self.assertEqual(self.m.poll(), ())


if __name__ == "__main__":
    unittest.main()
