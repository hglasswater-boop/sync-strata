#![cfg(windows)]
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use sync_helper_control::manager::{Liveness, Worker};
use sync_helper_control::windows_job::JobWorker;

const UUID: &str = "GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn directory() -> PathBuf {
    env::temp_dir().join(format!("strata-native-test-{}-{}", std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn worker(mode: &str, path: PathBuf) -> JobWorker {
    JobWorker::new(
        env::current_exe().unwrap(),
        vec!["--exact".into(), "child_entry".into(), "--nocapture".into()],
        path, mode.into(),
        Duration::from_secs(8), Duration::from_millis(200), Duration::from_secs(5),
    ).unwrap()
}

// This test is also invoked by the test executable's child processes.
#[test]
fn child_entry() {
    let Ok(ready) = env::var("STRATA_HELPER_READY") else { return; };
    let stop = env::var("STRATA_HELPER_STOP").unwrap();
    let mode = env::var("STRATA_HELPER_NONCE").unwrap();
    assert_eq!(env::var("CUDA_VISIBLE_DEVICES").unwrap(), UUID);
    assert_eq!(env::var("CUDA_DEVICE_ORDER").unwrap(), "PCI_BUS_ID");
    if mode == "descendant" {
        fs::write(PathBuf::from(&ready).with_file_name("descendant"), b"ready").unwrap();
        thread::sleep(Duration::from_secs(60));
        return;
    }
    if mode == "tree" {
        let _child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "child_entry", "--nocapture"])
            .env("STRATA_HELPER_NONCE", "descendant")
            .spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !PathBuf::from(&ready).with_file_name("descendant").exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
    }
    if mode != "no-ready" {
        fs::write(&ready, env::var("STRATA_HELPER_NONCE").unwrap()).unwrap();
    }
    if mode == "graceful" {
        while !PathBuf::from(&stop).exists() { thread::sleep(Duration::from_millis(10)); }
    } else {
        thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn graceful_worker() {
    let dir = directory();
    let mut w = worker("graceful", dir.clone());
    assert!(w.start(UUID));
    assert_eq!(w.liveness(), Liveness::Running);
    assert!(w.stop());
    assert_eq!(w.liveness(), Liveness::Exited);
    drop(w);
    assert!(!dir.exists());
}

#[test]
fn terminate_job_with_descendant() {
    let dir = directory();
    let mut w = worker("tree", dir.clone());
    assert!(w.start(UUID));
    assert!(dir.join("descendant").exists());
    assert!(w.stop());
    assert_eq!(w.liveness(), Liveness::Exited);
}

#[test]
fn existing_directory_is_not_owned_or_removed() {
    let dir = directory();
    fs::create_dir(&dir).unwrap();
    let mut w = worker("graceful", dir.clone());
    assert!(!w.start(UUID));
    drop(w);
    assert!(dir.exists());
    fs::remove_dir(dir).unwrap();
}
