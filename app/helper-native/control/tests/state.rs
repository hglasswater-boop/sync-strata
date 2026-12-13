use sync_helper_control::state::{Control, Error, OperationState, State};
use std::time::{Duration, Instant};

fn attach(c: &mut Control) -> u64 {
    let g = c.begin_attach(true, true, Some(8192), 4096).unwrap();
    assert!(c.ready(g));
    g
}

#[test]
fn invalidation_and_stale_results() {
    let mut c = Control::new(2, 8).unwrap();
    let g = attach(&mut c);
    let now = Instant::now();
    let a = c.submit(now, Duration::from_secs(1)).unwrap();
    let b = c.submit(now, Duration::from_secs(1)).unwrap();
    assert_eq!(c.submit(now, Duration::from_secs(1)), Err(Error::Capacity));
    assert!(c.accept(a, now));
    assert!(!c.accept(a, now));
    let (op, cancelled) = c.acquire("image", "one", 4096).unwrap();
    assert_eq!(cancelled, vec![b]);
    assert!(!c.accept(b, now));
    assert!(!c.ready(g));
    assert_eq!(c.state(), State::Draining);
    let op = c.confirm_detach(op.id, op.generation, true, Some(8192)).unwrap();
    assert_eq!(op.state, OperationState::Detached);
    assert_eq!(c.state(), State::Leased);
    assert_eq!(c.begin_attach(true, true, Some(8192), 4096), Err(Error::Conflict));
    assert!(c.release(op.id));
    assert_eq!(c.state(), State::Detached);
    assert!(attach(&mut c) > g);
}

#[test]
fn deadlines_and_fault() {
    let mut c = Control::new(2, 8).unwrap();
    let g = attach(&mut c);
    let now = Instant::now();
    let a = c.submit(now, Duration::from_millis(1)).unwrap();
    assert!(!c.accept(a, now + Duration::from_millis(1)));
    let b = c.submit(now, Duration::from_secs(1)).unwrap();
    assert_eq!(c.fault(g).unwrap(), vec![b]);
    assert_eq!(c.state(), State::Faulted);
    assert!(!c.accept(b, now));
    let new = attach(&mut c);
    assert!(new > g);
    assert!(c.fault(g).unwrap().is_empty());
    assert_eq!(c.state(), State::Ready);
}

#[test]
fn idempotency_and_multiple_leases() {
    let mut c = Control::new(2, 2).unwrap();
    let (a, _) = c.acquire("image", "1", 10).unwrap();
    let (b, _) = c.acquire("other", "1", 10).unwrap();
    assert_eq!(c.acquire("image", "1", 11), Err(Error::Conflict));
    assert_eq!(c.acquire("image", "1", 10).unwrap().0, a);
    assert_eq!(c.acquire("third", "1", 10), Err(Error::Capacity));
    assert_eq!(c.confirm_detach(a.id, a.generation + 1, true, Some(10)), Err(Error::Conflict));
    c.confirm_detach(a.id, a.generation, true, Some(10)).unwrap();
    assert_eq!(c.state(), State::Draining);
    c.confirm_detach(b.id, b.generation, true, Some(10)).unwrap();
    assert_eq!(c.state(), State::Leased);
    assert!(c.release(a.id));
    assert_eq!(c.state(), State::Leased);
    assert!(c.release(b.id));
    assert!(!c.release(b.id));
    assert_eq!(c.state(), State::Detached);
    assert_eq!(c.acquire("image", "1", 10).unwrap().0.state, OperationState::Released);
}

#[test]
fn unverified_observations_fail_closed() {
    let mut c = Control::new(2, 8).unwrap();
    for (exited, idle, free) in [(false,true,Some(8192)),(true,false,Some(8192)),(true,true,None),(true,true,Some(1))] {
        assert_eq!(c.begin_attach(exited,idle,free,4096), Err(Error::Conflict));
    }
    let (a, _) = c.acquire("image","1",0).unwrap();
    assert_eq!(c.confirm_detach(a.id,a.generation,false,Some(8192)).unwrap().state, OperationState::Failed);
    assert_eq!(c.state(), State::Faulted);
    let (b, _) = c.acquire("image","2",0).unwrap();
    assert_eq!(c.confirm_detach(b.id,b.generation,true,None).unwrap().state, OperationState::Failed);
    assert_eq!(c.state(), State::Faulted);
}
