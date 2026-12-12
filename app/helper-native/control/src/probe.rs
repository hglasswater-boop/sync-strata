//! Fixed, bounded NVIDIA queries. Unknown observations never become zero.
use crate::gpu::{parse_nvidia, Gpu};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const MAX_OUTPUT: u64 = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

pub fn valid_uuid(uuid: &str) -> bool {
    let Some(hex) = uuid.strip_prefix("GPU-") else { return false; };
    hex.len() == 36 && hex.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    })
}

pub fn free_from_csv(uuid: &str, output: &str) -> Option<u64> {
    if !valid_uuid(uuid) { return None; }
    let mut rows = output.trim().lines();
    let (actual, free) = rows.next()?.split_once(',')?;
    if !actual.trim().eq_ignore_ascii_case(uuid) || rows.next().is_some() { return None; }
    free.trim().parse().ok()
}

pub fn driver_ok(have: &str, need: &str) -> bool {
    fn parts(s: &str) -> Option<Vec<u64>> {
        s.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty())
            .map(str::parse).collect::<Result<Vec<_>, _>>().ok().filter(|v| !v.is_empty())
    }
    let (Some(mut a), Some(mut b)) = (parts(have), parts(need)) else { return false; };
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a >= b
}

pub(crate) fn bounded_query(exe: &Path, args: &[&str], timeout: Duration) -> io::Result<String> {
    if !exe.is_absolute() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "absolute executable path required")); }
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = thread::Builder::new().spawn(move || {
        let mut output = Vec::new();
        let result = stdout.take(MAX_OUTPUT + 1).read_to_end(&mut output).and_then(|_| {
            if output.len() as u64 > MAX_OUTPUT {
                Err(io::Error::new(io::ErrorKind::InvalidData, "command output limit"))
            } else {
                String::from_utf8(output).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
        });
        let _ = tx.send(result);
    });
    if let Err(e) = reader {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let deadline = Instant::now() + timeout;
    let mut output = None;
    let result = loop {
        if output.is_none() {
            match rx.try_recv() {
                Ok(Ok(value)) => output = Some(value),
                Ok(Err(e)) => break Err(e),
                Err(mpsc::TryRecvError::Disconnected) => break Err(io::Error::new(io::ErrorKind::BrokenPipe, "output reader failed")),
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => break Err(io::Error::new(io::ErrorKind::Other, "command failed")),
            Ok(Some(_)) if output.is_some() => break Ok(output.take().unwrap()),
            Ok(_) => {},
            Err(e) => break Err(e),
        }
        if Instant::now() >= deadline {
            break Err(io::Error::new(io::ErrorKind::TimedOut, "command timed out"));
        }
        thread::sleep(Duration::from_millis(10));
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn query(exe: &Path, args: &[&str]) -> io::Result<String> {
    bounded_query(exe, args, TIMEOUT)
}

pub fn inventory(exe: &Path) -> io::Result<Vec<Gpu>> {
    query(exe, &["--query-gpu=index,uuid,name,compute_cap,driver_version,memory.total",
        "--format=csv,noheader,nounits"]).map(|s| parse_nvidia(&s))
}

pub fn free_mib(exe: &Path, uuid: &str) -> Option<u64> {
    if !valid_uuid(uuid) { return None; }
    query(exe, &["-i", uuid, "--query-gpu=uuid,memory.free", "--format=csv,noheader,nounits"])
        .ok().and_then(|s| free_from_csv(uuid, &s))
}
