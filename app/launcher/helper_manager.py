"""Test-stage lifecycle adapter. Worker methods must be bounded and verify exit."""
import os
import re
from threading import RLock

from helper_state import HelperState


class HelperManager:
    def __init__(self, device_uuid, worker_factory, free_mib, external_idle, *, min_free_mib):
        if not re.fullmatch(r"GPU-[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", device_uuid):
            raise ValueError("physical GPU UUID required")
        if type(min_free_mib) is not int or min_free_mib < 0:
            raise ValueError("invalid minimum free memory")
        self.device_uuid = device_uuid
        self.worker_factory = worker_factory
        self.free_mib = free_mib
        self.external_idle = external_idle
        self.min_free_mib = min_free_mib
        self.state = HelperState()
        self._lock = RLock()
        self._worker = None
        self._worker_generation = None

    @staticmethod
    def _observe(read):
        try:
            return read()
        except Exception:
            return None

    def _exited(self):
        if self._worker is None:
            return True
        if self._observe(self._worker.exited) is not True:
            return False
        self._worker = None
        self._worker_generation = None
        return True

    def attach(self):
        with self._lock:
            if self.state.snapshot()["state"] not in ("DETACHED", "FAULTED"):
                raise ValueError("helper must be detached or faulted before attach")
            generation = self.state.begin_attach(
                worker_exited=self._exited(),
                external_idle=self._observe(self.external_idle),
                free_mib=self._observe(self.free_mib),
                min_free_mib=self.min_free_mib)
            try:
                env = dict(os.environ, CUDA_VISIBLE_DEVICES=self.device_uuid,
                           CUDA_DEVICE_ORDER="PCI_BUS_ID")
                self._worker = self.worker_factory()
                self._worker_generation = generation
                if self._worker.start(env) is not True or self._observe(self._worker.exited) is not False:
                    raise RuntimeError("worker readiness not verified")
                if not self.state.ready(generation):
                    raise RuntimeError("worker generation invalidated")
            except Exception as exc:
                self.state.fault(generation)
                raise RuntimeError("helper start failed") from exc
            return generation

    def acquire(self, owner, key, required_mib):
        with self._lock:
            op, cancelled = self.state.acquire(owner, key, required_mib)
            if op.state != "pending":
                return op, cancelled
            if not self._exited():
                try:
                    self._worker.stop()
                except Exception:
                    pass
            exited = self._exited()
            free = self._observe(self.free_mib) if exited else None
            op = self.state.confirm_detach(op.id, op.generation,
                                           worker_exited=exited, free_mib=free)
            return op, cancelled

    def release(self, lease_id):
        with self._lock:
            return self.state.release(lease_id)

    def poll(self):
        with self._lock:
            generation = self._worker_generation
            if generation is None:
                return ()
            exited = self._observe(self._worker.exited)
            if exited is False:
                return ()
            if exited is True:
                self._worker = None
                self._worker_generation = None
            return self.state.fault(generation)
