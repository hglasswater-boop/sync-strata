"""Pure, thread-safe helper control core. No CUDA, IPC or process side effects."""
from dataclasses import dataclass, replace
from math import isfinite
from threading import RLock
from uuid import uuid4


@dataclass(frozen=True)
class Operation:
    id: str
    generation: int
    owner: str
    key: str
    required_mib: int
    state: str = "pending"
    lease_id: str | None = None
    reason: str | None = None


def enough(free, required):
    return type(free) in (int, float) and isfinite(free) and free >= required


class HelperState:
    def __init__(self, max_inflight=64):
        if type(max_inflight) is not int or max_inflight <= 0:
            raise ValueError("invalid inflight limit")
        self._lock = RLock()
        self._state = "DETACHED"
        self._generation = 0
        self._next_task = 0
        self._max_inflight = max_inflight
        self._tasks = set()
        self._operations = {}
        self._keys = {}
        self._leases = {}
        self._pending = set()
        self._failed = False

    def snapshot(self):
        with self._lock:
            return dict(state=self._state, generation=self._generation,
                        inflight=len(self._tasks), pending=len(self._pending),
                        leases=len(self._leases))

    def begin_attach(self, *, worker_exited, external_idle, free_mib, min_free_mib):
        with self._lock:
            if (self._state not in ("DETACHED", "FAULTED") or
                    self._leases or self._pending or worker_exited is not True or
                    external_idle is not True or type(min_free_mib) is not int or
                    min_free_mib < 0 or not enough(free_mib, min_free_mib)):
                raise ValueError("attach conditions not verified")
            self._generation += 1
            self._state = "ATTACHING"
            self._failed = False
            return self._generation

    def ready(self, generation):
        with self._lock:
            if self._state != "ATTACHING" or generation != self._generation:
                return False
            self._state = "READY"
            return True

    def submit(self):
        with self._lock:
            if self._state != "READY" or len(self._tasks) >= self._max_inflight:
                raise ValueError("helper not accepting tasks")
            self._next_task += 1
            task = (self._generation, self._next_task)
            self._tasks.add(task)
            return task

    def accept(self, generation, task_id):
        with self._lock:
            task = (generation, task_id)
            if self._state != "READY" or task not in self._tasks:
                return False
            self._tasks.remove(task)
            return True

    def _invalidate(self):
        cancelled = tuple(sorted(self._tasks))
        self._tasks.clear()
        self._generation += 1
        return cancelled

    def fault(self, generation):
        with self._lock:
            if generation != self._generation or self._state not in ("READY", "ATTACHING"):
                return ()
            cancelled = self._invalidate()
            self._failed = True
            self._state = "FAULTED"
            return cancelled

    def acquire(self, owner, key, required_mib):
        if (not isinstance(owner, str) or not owner.strip() or
                not isinstance(key, str) or not key.strip() or
                type(required_mib) is not int or required_mib < 0):
            raise ValueError("invalid lease request")
        with self._lock:
            identity = (owner, key)
            if identity in self._keys:
                op = self._operations[self._keys[identity]]
                if op.required_mib != required_mib:
                    raise ValueError("idempotency key reused with different request")
                return op, ()
            cancelled = ()
            if self._state != "DRAINING":
                cancelled = self._invalidate()
                self._state = "DRAINING"
            op = Operation(uuid4().hex, self._generation, owner, key, required_mib)
            self._operations[op.id] = op
            self._keys[identity] = op.id
            self._pending.add(op.id)
            return op, cancelled

    def operation(self, op_id):
        with self._lock:
            return self._operations.get(op_id)

    def _settle(self):
        self._state = ("DRAINING" if self._pending else
                       "LEASED" if self._leases else
                       "FAULTED" if self._failed else "DETACHED")

    def confirm_detach(self, op_id, generation, *, worker_exited, free_mib):
        with self._lock:
            if op_id not in self._pending or generation != self._generation:
                raise ValueError("unknown or stale detach operation")
            op = self._operations[op_id]
            if worker_exited is not True or self._tasks or not enough(free_mib, op.required_mib):
                op = replace(op, state="failed", reason="worker exit or VRAM not verified")
                self._failed = True
            else:
                op = replace(op, state="detached", lease_id=uuid4().hex)
                self._leases[op.lease_id] = op.id
            self._operations[op.id] = op
            self._pending.remove(op.id)
            self._settle()
            return op

    def release(self, lease_id):
        with self._lock:
            op_id = self._leases.pop(lease_id, None)
            if op_id is None:
                return False
            self._operations[op_id] = replace(self._operations[op_id], state="released")
            self._settle()
            return True
