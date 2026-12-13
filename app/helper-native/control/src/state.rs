//! Single-owner helper state machine. Serialize access in the service.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State { Detached, Attaching, Ready, Draining, Leased, Faulted }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationState { Pending, Detached, Failed, Released }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Invalid, Conflict, Capacity, Exhausted }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Task { pub generation: u64, pub id: u64 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub id: u64,
    pub generation: u64,
    pub owner: String,
    pub key: String,
    pub required_mib: u64,
    pub state: OperationState,
}

pub struct Control {
    state: State,
    generation: u64,
    next_task: u64,
    next_op: u64,
    max_inflight: usize,
    max_history: usize,
    tasks: BTreeMap<Task, Instant>,
    operations: BTreeMap<u64, Operation>,
    failed: bool,
}

fn enough(free: Option<u64>, required: u64) -> bool {
    free.is_some_and(|value| value >= required)
}

impl Control {
    pub fn new(max_inflight: usize, max_history: usize) -> Result<Self, Error> {
        if max_inflight == 0 || max_history == 0 { return Err(Error::Invalid); }
        Ok(Self {
            state: State::Detached, generation: 0, next_task: 0, next_op: 0,
            max_inflight, max_history, tasks: BTreeMap::new(),
            operations: BTreeMap::new(), failed: false,
        })
    }

    pub fn state(&self) -> State { self.state }
    pub fn generation(&self) -> u64 { self.generation }
    pub fn inflight(&self) -> usize { self.tasks.len() }
    pub fn operation(&self, id: u64) -> Option<&Operation> { self.operations.get(&id) }

    pub fn begin_attach(&mut self, worker_exited: bool, external_idle: bool, free: Option<u64>, required: u64) -> Result<u64, Error> {
        if !matches!(self.state, State::Detached | State::Faulted)
            || !worker_exited || !external_idle || !enough(free, required) {
            return Err(Error::Conflict);
        }
        self.generation = self.generation.checked_add(1).ok_or(Error::Exhausted)?;
        self.state = State::Attaching;
        self.failed = false;
        Ok(self.generation)
    }

    pub fn ready(&mut self, generation: u64) -> bool {
        if self.state != State::Attaching || generation != self.generation { return false; }
        self.state = State::Ready;
        true
    }

    pub fn submit(&mut self, now: Instant, timeout: Duration) -> Result<Task, Error> {
        if self.state != State::Ready { return Err(Error::Conflict); }
        if timeout.is_zero() { return Err(Error::Invalid); }
        if self.tasks.len() >= self.max_inflight { return Err(Error::Capacity); }
        let deadline = now.checked_add(timeout).ok_or(Error::Invalid)?;
        self.next_task = self.next_task.checked_add(1).ok_or(Error::Exhausted)?;
        let task = Task { generation: self.generation, id: self.next_task };
        self.tasks.insert(task, deadline);
        Ok(task)
    }

    pub fn accept(&mut self, task: Task, now: Instant) -> bool {
        self.state == State::Ready && task.generation == self.generation &&
            self.tasks.remove(&task).is_some_and(|deadline| now < deadline)
    }

    pub fn cancel(&mut self, task: Task) -> bool { self.tasks.remove(&task).is_some() }

    fn invalidate(&mut self) -> Result<Vec<Task>, Error> {
        let next = self.generation.checked_add(1).ok_or(Error::Exhausted)?;
        let tasks = std::mem::take(&mut self.tasks).into_keys().collect();
        self.generation = next;
        Ok(tasks)
    }

    pub fn fault(&mut self, generation: u64) -> Result<Vec<Task>, Error> {
        if generation != self.generation || !matches!(self.state, State::Ready | State::Attaching) {
            return Ok(Vec::new());
        }
        // Even if the counter is exhausted, stop accepting work.
        self.failed = true;
        self.state = State::Faulted;
        self.invalidate()
    }

    pub fn acquire(&mut self, owner: &str, key: &str, required_mib: u64) -> Result<(Operation, Vec<Task>), Error> {
        if owner.trim().is_empty() || key.trim().is_empty() || owner.len() > 256 || key.len() > 256 {
            return Err(Error::Invalid);
        }
        if let Some(op) = self.operations.values().find(|op| op.owner == owner && op.key == key) {
            if op.required_mib != required_mib { return Err(Error::Conflict); }
            return Ok((op.clone(), Vec::new()));
        }
        if self.operations.len() >= self.max_history { return Err(Error::Capacity); }
        let id = self.next_op.checked_add(1).ok_or(Error::Exhausted)?;
        let cancelled = if self.state == State::Draining { Vec::new() } else { self.invalidate()? };
        self.next_op = id;
        self.state = State::Draining;
        let op = Operation {
            id, generation: self.generation, owner: owner.into(), key: key.into(),
            required_mib, state: OperationState::Pending,
        };
        self.operations.insert(id, op.clone());
        Ok((op, cancelled))
    }

    fn settle(&mut self) {
        self.state = if self.operations.values().any(|op| op.state == OperationState::Pending) {
            State::Draining
        } else if self.operations.values().any(|op| op.state == OperationState::Detached) {
            State::Leased
        } else if self.failed { State::Faulted } else { State::Detached };
    }

    pub fn confirm_detach(&mut self, id: u64, generation: u64, worker_exited: bool, free: Option<u64>) -> Result<Operation, Error> {
        if generation != self.generation { return Err(Error::Conflict); }
        let op = self.operations.get_mut(&id).ok_or(Error::Conflict)?;
        if op.generation != generation || op.state != OperationState::Pending {
            return Err(Error::Conflict);
        }
        if worker_exited && self.tasks.is_empty() && enough(free, op.required_mib) {
            op.state = OperationState::Detached;
        } else {
            op.state = OperationState::Failed;
            self.failed = true;
        }
        let result = op.clone();
        self.settle();
        Ok(result)
    }

    pub fn release(&mut self, id: u64) -> bool {
        let Some(op) = self.operations.get_mut(&id) else { return false; };
        if op.state != OperationState::Detached { return false; }
        op.state = OperationState::Released;
        self.settle();
        true
    }
}
