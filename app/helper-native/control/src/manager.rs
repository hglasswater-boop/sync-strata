//! Synchronous, single-owner lifecycle orchestration; no CUDA in this process.
use crate::probe::valid_uuid;
use crate::state::{Control, Error, Operation, OperationState, State, Task};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liveness { Running, Exited, Unknown }

/// All methods must be bounded. start=true means readiness has been verified.
/// A worker owns its process tree until liveness returns Exited.
pub trait Worker {
    fn start(&mut self, uuid: &str) -> bool;
    fn stop(&mut self) -> bool;
    fn liveness(&mut self) -> Liveness;
}

pub struct Manager<W: Worker> {
    control: Control,
    uuid: String,
    min_free_mib: u64,
    worker: Option<(u64, W)>,
}

impl<W: Worker> Manager<W> {
    pub fn new(control: Control, primary: &str, helper: &str, min_free_mib: u64) -> Result<Self, Error> {
        if !valid_uuid(primary) || !valid_uuid(helper) || primary.eq_ignore_ascii_case(helper)
            || control.state() != State::Detached || control.generation() != 0 {
            return Err(Error::Invalid);
        }
        Ok(Self { control, uuid: helper.into(), min_free_mib, worker: None })
    }

    pub fn state(&self) -> State { self.control.state() }
    pub fn submit(&mut self, now: Instant, timeout: Duration) -> Result<Task, Error> {
        self.control.submit(now, timeout)
    }
    pub fn accept(&mut self, task: Task, now: Instant) -> bool { self.control.accept(task, now) }
    pub fn cancel(&mut self, task: Task) -> bool { self.control.cancel(task) }

    fn exited(&mut self) -> bool {
        match self.worker.as_mut() {
            None => true,
            Some((_, worker)) if worker.liveness() == Liveness::Exited => {
                self.worker = None;
                true
            }
            Some(_) => false,
        }
    }

    pub fn attach(&mut self, factory: impl FnOnce() -> W, external_idle: bool,
                  free: impl FnOnce() -> Option<u64>) -> Result<u64, Error> {
        if !matches!(self.state(), State::Detached | State::Faulted)
            || !external_idle || !self.exited() {
            return Err(Error::Conflict);
        }
        let generation = self.control.begin_attach(true, external_idle, free(), self.min_free_mib)?;
        self.worker = Some((generation, factory()));
        let worker = &mut self.worker.as_mut().expect("installed worker").1;
        if !worker.start(&self.uuid) || worker.liveness() != Liveness::Running {
            self.control.fault(generation)?;
            return Err(Error::Conflict);
        }
        if !self.control.ready(generation) { return Err(Error::Conflict); }
        Ok(generation)
    }

    pub fn acquire(&mut self, owner: &str, key: &str, required_mib: u64,
                   free: impl FnOnce() -> Option<u64>) -> Result<(Operation, Vec<Task>), Error> {
        let (op, cancelled) = self.control.acquire(owner, key, required_mib)?;
        if op.state != OperationState::Pending { return Ok((op, cancelled)); }
        let stopped = if self.exited() { true } else {
            self.worker.as_mut().expect("live worker").1.stop()
        };
        let exited = self.exited();
        let observed = if stopped && exited { free() } else { None };
        let op = self.control.confirm_detach(op.id, op.generation, stopped && exited, observed)?;
        Ok((op, cancelled))
    }

    pub fn release(&mut self, id: u64) -> bool { self.control.release(id) }

    pub fn poll(&mut self) -> Result<Vec<Task>, Error> {
        let Some((generation, worker)) = self.worker.as_mut() else { return Ok(Vec::new()); };
        let generation = *generation;
        match worker.liveness() {
            Liveness::Running => Ok(Vec::new()),
            Liveness::Exited => {
                self.worker = None;
                self.control.fault(generation)
            }
            Liveness::Unknown => self.control.fault(generation),
        }
    }
}
