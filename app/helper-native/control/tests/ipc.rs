#![cfg(any(windows, target_os = "linux"))]
use std::{env, fs, path::PathBuf, process::Command, sync::atomic::{AtomicU64, Ordering}, time::{Duration, Instant}};
use sync_helper_control::ipc::{Mailbox, read_request, write_result};

static NEXT: AtomicU64 = AtomicU64::new(0);
fn directory() -> PathBuf {
    env::temp_dir().join(format!("strata-ipc-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}
// The tests own each private directory and never modify a file while mapped.
fn mailbox() -> Mailbox { unsafe { Mailbox::create(directory(), 7, 3, 64) }.unwrap() }

#[test]
fn child_entry() {
    let Ok(dir) = env::var("STRATA_IPC_FIXTURE") else { return; };
    let path = PathBuf::from(dir);
    let mut payload = unsafe { read_request(&path, 7, 1, 64) }.unwrap();
    payload.reverse();
    unsafe { write_result(&path, 7, 1, &payload, 64) }.unwrap();
}

#[test]
fn child_round_trip() {
    let mut m = mailbox();
    let now = Instant::now();
    let t = m.submit(1, b"abcdef", now, Duration::from_secs(10)).unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args(["--exact", "child_entry"])
        .env("STRATA_IPC_FIXTURE", m.directory()).status().unwrap();
    assert!(status.success());
    assert_eq!(m.poll(t, Instant::now()).unwrap(), Some(b"fedcba".to_vec()));
    assert!(m.poll(t, Instant::now()).is_err());
    m.close(true).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn cpp_round_trip() {
    let Ok(exe) = env::var("STRATA_CPP_FIXTURE") else {
        assert!(env::var_os("CI").is_none(), "C++ fixture missing in CI");
        return;
    };
    let mut m = mailbox();
    let t = m.submit(1, b"abc", Instant::now(), Duration::from_secs(10)).unwrap();
    assert!(Command::new(exe).arg(m.directory()).status().unwrap().success());
    assert_eq!(m.poll(t, Instant::now()).unwrap(), Some(b"cba".to_vec()));
    m.close(true).unwrap();
}

#[test]
fn late_duplicate_invalid_and_capacity() {
    let mut m = mailbox();
    let now = Instant::now();
    let t = m.submit(1, b"a", now, Duration::from_millis(1)).unwrap();
    assert_eq!(m.poll(t, now).unwrap(), None);
    assert!(m.poll(t, now + Duration::from_millis(1)).is_err());
    unsafe { write_result(m.directory(), 7, 1, b"x", 64) }.unwrap();
    assert!(m.poll(t, now).is_err());
    assert!(unsafe { write_result(m.directory(), 7, 1, b"y", 64) }.is_err());
    assert!(m.submit(1, b"x", now, Duration::from_secs(1)).is_err());
    let t2 = m.submit(2, b"", now, Duration::from_secs(1)).unwrap();
    assert!(m.cancel(t2));
    let t3 = m.submit(3, b"c", now, Duration::from_secs(1)).unwrap();
    fs::write(m.directory().join("3.result"), b"bad").unwrap();
    assert!(m.poll(t3, now).is_err());
    assert!(m.poll(t3, now).is_err());
    assert!(m.submit(4, b"x", now, Duration::from_secs(1)).is_err());
    assert!(m.close(false).is_err());
    assert!(m.directory().exists());
    m.close(true).unwrap();
    assert!(!m.directory().exists());
}

#[test]
fn refuses_existing_directory_and_wrong_generation() {
    let dir = directory();
    fs::create_dir(&dir).unwrap();
    assert!(unsafe { Mailbox::create(dir.clone(), 7, 3, 64) }.is_err());
    assert!(dir.exists());
    fs::remove_dir(dir).unwrap();
    let mut m = mailbox();
    m.submit(1, b"x", Instant::now(), Duration::from_secs(1)).unwrap();
    assert!(unsafe { read_request(m.directory(), 8, 1, 64) }.is_err());
    assert!(unsafe { write_result(m.directory(), 8, 1, b"x", 64) }.is_err());
    m.close(true).unwrap();
}

#[test]
fn repeated_close_does_not_remove_recreated_path() {
    let mut m = mailbox();
    m.close(true).unwrap();
    fs::create_dir(m.directory()).unwrap();
    m.close(true).unwrap();
    assert!(m.directory().exists());
    fs::remove_dir(m.directory()).unwrap();
}
