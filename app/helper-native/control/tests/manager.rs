use sync_helper_control::manager::{Manager, Worker, Liveness};
use sync_helper_control::state::{Control, State, OperationState};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAIN: &str = "GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const HELPER: &str = "GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";

struct Fake {
    live: Rc<Cell<Liveness>>,
    start_ok: bool,
    stop_ok: bool,
}
impl Worker for Fake {
    fn start(&mut self, uuid: &str) -> bool {
        assert_eq!(uuid, HELPER);
        self.live.set(Liveness::Running);
        self.start_ok
    }
    fn stop(&mut self) -> bool {
        if self.stop_ok { self.live.set(Liveness::Exited); }
        self.stop_ok
    }
    fn liveness(&mut self) -> Liveness { self.live.get() }
}
fn manager() -> Manager<Fake> {
    Manager::new(Control::new(4, 16).unwrap(), MAIN, HELPER, 4096).unwrap()
}
fn worker(start_ok: bool, stop_ok: bool) -> (Fake, Rc<Cell<Liveness>>) {
    let live = Rc::new(Cell::new(Liveness::Exited));
    (Fake { live: live.clone(), start_ok, stop_ok }, live)
}

#[test]
fn isolation_and_detach() {
    assert!(Manager::<Fake>::new(Control::new(4,16).unwrap(), MAIN,
        &MAIN.to_ascii_uppercase().replacen("GPU-", "GPU-", 1), 4096).is_err());
    let mut m = manager();
    let (w, live) = worker(true, true);
    m.attach(|| w, true, || Some(8192)).unwrap();
    let task = m.submit(Instant::now(), Duration::from_secs(1)).unwrap();
    let (op, cancelled) = m.acquire("image", "1", 4096, || {
        assert_eq!(live.get(), Liveness::Exited);
        Some(8192)
    }).unwrap();
    assert_eq!(cancelled, vec![task]);
    assert_eq!(op.state, OperationState::Detached);
    assert!(!m.accept(task, Instant::now()));
    assert!(m.release(op.id));
    assert_eq!(m.state(), State::Detached);
}

#[test]
fn failed_stop_retains_worker() {
    let mut m = manager();
    let (w, live) = worker(true, false);
    m.attach(|| w, true, || Some(8192)).unwrap();
    let (op, _) = m.acquire("image","1",0, || panic!("must not probe live worker")).unwrap();
    assert_eq!(op.state, OperationState::Failed);
    assert_eq!(m.state(), State::Faulted);
    assert!(m.attach(|| panic!("must not create another worker"), true, || Some(8192)).is_err());
    live.set(Liveness::Exited);
    let (w, _) = worker(true, true);
    assert!(m.attach(|| w, true, || Some(8192)).is_ok());
}

#[test]
fn unknown_liveness_invalidates_work() {
    let mut m = manager();
    let (w, live) = worker(true, true);
    m.attach(|| w, true, || Some(8192)).unwrap();
    let t = m.submit(Instant::now(), Duration::from_secs(1)).unwrap();
    live.set(Liveness::Unknown);
    assert_eq!(m.poll().unwrap(), vec![t]);
    assert_eq!(m.state(), State::Faulted);
    assert!(m.attach(|| panic!("unknown worker retained"), true, || Some(8192)).is_err());
}

#[test]
fn failed_start_and_idempotency() {
    let mut m = manager();
    let (w, _) = worker(false, true);
    assert!(m.attach(|| w, true, || Some(8192)).is_err());
    let (op, _) = m.acquire("image","1",4096, || Some(8192)).unwrap();
    assert_eq!(op.state, OperationState::Detached);
    assert_eq!(m.acquire("image","1",4096, || panic!("idempotent")).unwrap().0, op);
}
