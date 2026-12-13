"""Bounded, single-writer, file-backed shared memory transport prototype."""
import math
import mmap
import os
from pathlib import Path
import shutil
import struct
import tempfile
from threading import RLock
import time

_HEADER = struct.Struct('<4sQQI')
_MAGIC = b'SHP1'
_MAX_PAYLOAD = 64 * 1024 * 1024
_MAX_TASKS = 64


def _id(value):
    if type(value) is not int or not 0 < value < 2**64:
        raise ValueError('invalid generation or task ID')
    return value


def _limit(value):
    if type(value) is not int or not 0 <= value <= _MAX_PAYLOAD:
        raise ValueError('invalid payload limit')
    return value


def _publish(path, generation, task_id, payload, limit):
    _id(generation)
    _id(task_id)
    if not isinstance(payload, bytes) or len(payload) > _limit(limit):
        raise ValueError('invalid payload')
    if path.exists():
        raise FileExistsError(path)
    fd, temporary = tempfile.mkstemp(dir=path.parent)
    try:
        with os.fdopen(fd, 'w+b') as stream:
            stream.truncate(_HEADER.size + len(payload))
            with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_WRITE) as region:
                region[:_HEADER.size] = _HEADER.pack(_MAGIC, generation, task_id, len(payload))
                region[_HEADER.size:] = payload
                region.flush()
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def _read(path, generation, task_id, limit):
    _id(generation)
    _id(task_id)
    _limit(limit)
    with path.open('rb') as stream:
        size = os.fstat(stream.fileno()).st_size
        if not _HEADER.size <= size <= _HEADER.size + limit:
            raise ValueError('invalid mapped size')
        with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as region:
            magic, gen, task, length = _HEADER.unpack(region[:_HEADER.size])
            if (magic, gen, task, length) != (_MAGIC, generation, task_id, size - _HEADER.size):
                raise ValueError('invalid header or task identity')
            return region[_HEADER.size:]


def read_request(directory, generation, task_id, max_payload):
    return _read(Path(directory) / f'{_id(task_id)}.request', generation, task_id, max_payload)


def write_result(directory, generation, task_id, payload, max_payload):
    # Only the generation's single trusted worker may publish a result.
    read_request(directory, generation, task_id, max_payload)
    _publish(Path(directory) / f'{task_id}.result', generation, task_id, payload, max_payload)


class Mailbox:
    def __init__(self, parent, generation, *, max_tasks=8, max_payload=1024*1024):
        self.generation = _id(generation)
        self.max_payload = _limit(max_payload)
        if type(max_tasks) is not int or not 1 <= max_tasks <= _MAX_TASKS or max_tasks * (self.max_payload + _HEADER.size) * 2 > _MAX_PAYLOAD:
            raise ValueError('invalid mailbox capacity')
        self.max_tasks = max_tasks
        self.directory = Path(tempfile.mkdtemp(prefix=f'helper-{generation}-', dir=parent))
        self._deadlines = {}
        self._seen = set()
        self._closed = False
        self._lock = RLock()

    def submit(self, task_id, payload, *, timeout):
        _id(task_id)
        if type(timeout) not in (int, float) or not math.isfinite(timeout) or timeout <= 0:
            raise ValueError('invalid timeout')
        if not isinstance(payload, bytes) or len(payload) > self.max_payload:
            raise ValueError('invalid payload')
        with self._lock:
            if self._closed or task_id in self._seen or len(self._seen) >= self.max_tasks:
                raise ValueError('mailbox closed, full, or duplicate task')
            self._seen.add(task_id)
            _publish(self.directory / f'{task_id}.request', self.generation, task_id, payload, self.max_payload)
            self._deadlines[task_id] = time.monotonic() + timeout
            return (self.generation, task_id)

    def _pending(self, task):
        return task[0] == self.generation and task[1] in self._deadlines

    def cancel(self, task):
        with self._lock:
            if not self._pending(task):
                return False
            del self._deadlines[task[1]]
            return True

    def poll(self, task):
        with self._lock:
            if not self._pending(task):
                raise ValueError('unknown or retired task')
            task_id = task[1]
            deadline = self._deadlines[task_id]
            if time.monotonic() >= deadline:
                self.cancel(task)
                raise TimeoutError('task expired')
            try:
                result = _read(self.directory / f'{task_id}.result', self.generation, task_id, self.max_payload)
            except FileNotFoundError:
                return None
            except (OSError, ValueError):
                self.cancel(task)
                raise
            self.cancel(task)
            if time.monotonic() >= deadline:
                raise TimeoutError('task expired')
            return result

    def close(self, *, worker_exited):
        with self._lock:
            if worker_exited is not True:
                raise ValueError('worker exit not confirmed')
            if not self._closed:
                self._deadlines.clear()
                shutil.rmtree(self.directory)
                self._closed = True
