import pathlib
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "launcher"))
from helper_state import HelperState


class HelperStateTest(unittest.TestCase):
    def setUp(self):
        self.h = HelperState()

    def attach(self):
        generation = self.h.begin_attach(worker_exited=True, external_idle=True, free_mib=8192, min_free_mib=4096)
        self.assertTrue(self.h.ready(generation))
        return generation

    def acquire(self, owner="image", key="1", required=4096):
        return self.h.acquire(owner, key, required)

    def confirm(self, op, free=8192, exited=True):
        return self.h.confirm_detach(op.id, op.generation, worker_exited=exited, free_mib=free)

    def test_initial_and_reattach_require_verified_idle(self):
        for exited, idle, free in [(False, True, 8192), (True, False, 8192), (True, True, None), (True, True, 1024)]:
            with self.assertRaises(ValueError):
                self.h.begin_attach(worker_exited=exited, external_idle=idle, free_mib=free, min_free_mib=4096)
        self.attach()
        op, _ = self.acquire()
        lease = self.confirm(op).lease_id
        with self.assertRaises(ValueError):
            self.attach()
        self.assertTrue(self.h.release(lease))
        self.assertEqual(self.h.snapshot()["state"], "DETACHED")
        self.attach()

    def test_drain_rejects_old_and_duplicate_results(self):
        g = self.attach()
        first = self.h.submit()
        second = self.h.submit()
        self.assertTrue(self.h.accept(*first))
        self.assertFalse(self.h.accept(*first))
        op, cancelled = self.acquire()
        self.assertEqual(cancelled, (second,))
        self.assertGreater(op.generation, g)
        self.assertFalse(self.h.accept(*second))
        self.assertFalse(self.h.ready(g))
        with self.assertRaises(ValueError):
            self.h.submit()
        self.assertEqual(self.confirm(op).state, "detached")

    def test_multiple_leases_and_idempotency(self):
        self.attach()
        a, _ = self.acquire()
        b, _ = self.acquire("other", "1")
        self.assertEqual(self.acquire(), (a, ()))
        with self.assertRaises(ValueError):
            self.acquire(required=1)
        a = self.confirm(a)
        self.assertEqual(self.h.snapshot()["state"], "DRAINING")
        b = self.confirm(b)
        self.assertEqual(self.h.snapshot()["state"], "LEASED")
        self.assertEqual(self.acquire()[0], a)
        self.h.release(a.lease_id)
        self.assertEqual(self.h.snapshot()["state"], "LEASED")
        self.h.release(b.lease_id)
        self.assertEqual(self.h.snapshot()["state"], "DETACHED")

    def test_unverified_detach_never_grants_lease(self):
        for free, exited in [(None, True), (8192, False), (1024, True)]:
            h = HelperState()
            op, _ = h.acquire("image", "1", 4096)
            failed = h.confirm_detach(op.id, op.generation, worker_exited=exited, free_mib=free)
            self.assertEqual(failed.state, "failed")
            self.assertIsNone(failed.lease_id)
            self.assertEqual(h.snapshot()["state"], "FAULTED")

    def test_fault_invalidates_work_and_stale_ready(self):
        g = self.attach()
        task = self.h.submit()
        self.assertEqual(self.h.fault(g), (task,))
        self.assertFalse(self.h.accept(*task))
        new = self.attach()
        self.assertGreater(new, g)
        self.assertFalse(self.h.ready(g))
        self.assertEqual(self.h.fault(g), ())
        self.assertEqual(self.h.snapshot()["state"], "READY")

    def test_concurrent_idempotent_acquire(self):
        self.attach()
        with ThreadPoolExecutor(max_workers=8) as pool:
            ids = list(pool.map(lambda _: self.acquire()[0].id, range(32)))
        self.assertEqual(len(set(ids)), 1)
        self.assertEqual(self.h.snapshot()["pending"], 1)

    def test_invalid_observation_and_stale_confirmation(self):
        op, _ = self.acquire()
        with self.assertRaises(ValueError):
            self.h.confirm_detach(op.id, op.generation - 1, worker_exited=True, free_mib=8192)
        self.assertEqual(self.confirm(op, free=float("nan")).state, "failed")


if __name__ == "__main__":
    unittest.main()
