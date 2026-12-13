//! Windows 10+ worker tree isolation. No CUDA in the controller.
use crate::manager::{Liveness, Worker};
use crate::probe::valid_uuid;
use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

type RawHandle = *mut c_void;
const JOB_LIST: usize = 0x0002_000d;
const KILL_ON_CLOSE: u32 = 0x2000;
const CREATE_FLAGS: u32 = 0x0008_0000 | 0x0000_0400 | 0x0800_0000;

#[repr(C)]
struct BasicLimit {
    process_time: i64, job_time: i64, flags: u32,
    min_ws: usize, max_ws: usize, active_limit: u32,
    affinity: usize, priority: u32, scheduling: u32,
}
#[repr(C)]
struct ExtendedLimit {
    basic: BasicLimit, io: [u64; 6],
    process_memory: usize, job_memory: usize, peak_process: usize, peak_job: usize,
}
#[repr(C)]
struct Accounting {
    times: [i64; 4], faults: u32, total: u32, active: u32, terminated: u32,
}
#[repr(C)]
struct StartupInfo {
    size: u32, reserved: *mut u16, desktop: *mut u16, title: *mut u16,
    x: u32, y: u32, xsize: u32, ysize: u32, xchars: u32, ychars: u32,
    fill: u32, flags: u32, show: u16, reserved_len: u16, reserved_bytes: *mut u8,
    stdin: RawHandle, stdout: RawHandle, stderr: RawHandle,
}
#[repr(C)]
struct StartupInfoEx { startup: StartupInfo, attributes: *mut c_void }
#[repr(C)]
struct ProcessInfo { process: RawHandle, thread: RawHandle, pid: u32, tid: u32 }

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> RawHandle;
    fn SetInformationJobObject(job: RawHandle, class: i32, info: *const c_void, len: u32) -> i32;
    fn QueryInformationJobObject(job: RawHandle, class: i32, info: *mut c_void, len: u32, returned: *mut u32) -> i32;
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *mut c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(app: *const u16, command: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32, environment: *const c_void, cwd: *const u16, startup: *mut StartupInfo, info: *mut ProcessInfo) -> i32;
    fn WaitForSingleObject(handle: RawHandle, millis: u32) -> u32;
    fn TerminateJobObject(job: RawHandle, code: u32) -> i32;
    fn CloseHandle(handle: RawHandle) -> i32;
}

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
struct Handle(RawHandle);
impl Drop for Handle {
    fn drop(&mut self) { unsafe { CloseHandle(self.0); } }
}
struct Attributes { storage: Vec<usize> }
impl Attributes {
    fn new() -> io::Result<Self> {
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size); }
        if size == 0 { return Err(io::Error::last_os_error()); }
        let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        checked(unsafe { InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 1, 0, &mut size) })?;
        Ok(Self { storage })
    }
    fn ptr(&mut self) -> *mut c_void { self.storage.as_mut_ptr().cast() }
}
impl Drop for Attributes {
    fn drop(&mut self) { unsafe { DeleteProcThreadAttributeList(self.ptr()); } }
}

fn wide(s: &OsStr) -> io::Result<Vec<u16>> {
    let mut value: Vec<u16> = s.encode_wide().collect();
    if value.contains(&0) { return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL")); }
    value.push(0);
    Ok(value)
}

// Windows CRT argument quoting, including trailing backslashes.
fn append_arg(out: &mut Vec<u16>, arg: &OsStr) -> io::Result<()> {
    let value = wide(arg)?;
    out.push(34);
    let mut slashes = 0;
    for &ch in &value[..value.len()-1] {
        if ch == 92 { slashes += 1; continue; }
        let count = if ch == 34 { slashes * 2 + 1 } else { slashes };
        out.extend(std::iter::repeat(92).take(count));
        out.push(ch);
        slashes = 0;
    }
    out.extend(std::iter::repeat(92).take(slashes * 2));
    out.push(34);
    Ok(())
}

fn environment(extra: &[(&str, OsString)]) -> io::Result<Vec<u16>> {
    let mut vars: BTreeMap<String, (OsString, OsString)> = env::vars_os()
        .map(|(k,v)| (k.to_string_lossy().to_uppercase(), (k,v))).collect();
    for (key, value) in extra {
        vars.insert(key.to_uppercase(), (OsString::from(key), value.clone()));
    }
    let mut block = Vec::new();
    for (_, (key, value)) in vars {
        let mut entry = key;
        entry.push("=");
        entry.push(value);
        block.extend(wide(&entry)?);
    }
    block.push(0);
    if block.len() == 1 { block.push(0); }
    Ok(block)
}

struct Job { job: Handle, process: Handle }
impl Job {
    fn spawn(exe: &Path, args: &[OsString], extra: &[(&str, OsString)]) -> io::Result<Self> {
        let app = wide(exe.as_os_str())?;
        let mut command = Vec::new();
        append_arg(&mut command, exe.as_os_str())?;
        for arg in args { command.push(32); append_arg(&mut command, arg)?; }
        command.push(0);
        let block = environment(extra)?;
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() { return Err(io::Error::last_os_error()); }
        let job = Handle(raw);
        // All fields are integers or pointers; zero is a valid initialization.
        let mut limits: ExtendedLimit = unsafe { std::mem::zeroed() };
        limits.basic.flags = KILL_ON_CLOSE;
        checked(unsafe { SetInformationJobObject(job.0, 9, (&limits as *const ExtendedLimit).cast(), std::mem::size_of_val(&limits) as u32) })?;
        let mut handles = [job.0];
        let mut attributes = Attributes::new()?;
        checked(unsafe { UpdateProcThreadAttribute(attributes.ptr(), 0, JOB_LIST,
            handles.as_mut_ptr().cast(), std::mem::size_of_val(&handles), null_mut(), null_mut()) })?;
        let mut startup: StartupInfoEx = unsafe { std::mem::zeroed() };
        startup.startup.size = std::mem::size_of_val(&startup) as u32;
        startup.attributes = attributes.ptr();
        let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
        checked(unsafe { CreateProcessW(app.as_ptr(), command.as_mut_ptr(), null(), null(), 0,
            CREATE_FLAGS, block.as_ptr().cast(), null(), &mut startup.startup, &mut info) })?;
        let _thread = Handle(info.thread);
        Ok(Self { job, process: Handle(info.process) })
    }
    fn liveness(&self) -> Liveness {
        let root = match unsafe { WaitForSingleObject(self.process.0, 0) } {
            0 => false, 258 => true, _ => return Liveness::Unknown,
        };
        let mut accounting: Accounting = unsafe { std::mem::zeroed() };
        if unsafe { QueryInformationJobObject(self.job.0, 1, (&mut accounting as *mut Accounting).cast(),
            std::mem::size_of_val(&accounting) as u32, null_mut()) } == 0 {
            return Liveness::Unknown;
        }
        match (root, accounting.active > 0) {
            (true, true) => Liveness::Running,
            (false, false) => Liveness::Exited,
            _ => Liveness::Unknown,
        }
    }
    fn terminate(&self) -> bool { unsafe { TerminateJobObject(self.job.0, 1) != 0 } }
}

pub struct JobWorker {
    exe: PathBuf, args: Vec<OsString>, directory: PathBuf, nonce: String,
    startup_timeout: Duration, stop_timeout: Duration, kill_timeout: Duration,
    job: Option<Job>, owns_directory: bool,
}

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let now = Instant::now();
    let Some(deadline) = now.checked_add(timeout) else { return false; };
    loop {
        if predicate() { return true; }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return false; }
        thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

impl JobWorker {
    pub fn new(exe: PathBuf, args: Vec<OsString>, directory: PathBuf, nonce: String,
        startup_timeout: Duration, stop_timeout: Duration, kill_timeout: Duration) -> io::Result<Self> {
        if !exe.is_absolute() || !directory.is_absolute() || nonce.is_empty() || nonce.len() > 256
            || nonce.contains('\0') || [startup_timeout, stop_timeout, kill_timeout].iter().any(|d| d.is_zero() || *d > Duration::from_secs(300)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid worker configuration"));
        }
        Ok(Self { exe, args, directory, nonce, startup_timeout, stop_timeout, kill_timeout, job: None, owns_directory: false })
    }
}
impl Worker for JobWorker {
    fn start(&mut self, uuid: &str) -> bool {
        if self.job.is_some() || self.owns_directory || !valid_uuid(uuid) || fs::create_dir(&self.directory).is_err() { return false; }
        self.owns_directory = true;
        let ready = self.directory.join("ready");
        let extra = [
            ("CUDA_VISIBLE_DEVICES", uuid.into()),
            ("CUDA_DEVICE_ORDER", "PCI_BUS_ID".into()),
            ("STRATA_HELPER_READY", ready.as_os_str().to_owned()),
            ("STRATA_HELPER_STOP", self.directory.join("stop").into_os_string()),
            ("STRATA_HELPER_NONCE", self.nonce.clone().into()),
        ];
        let Ok(job) = Job::spawn(&self.exe, &self.args, &extra) else { return false; };
        self.job = Some(job);
        let timeout = self.startup_timeout;
        wait_until(timeout, || {
            if self.liveness() != Liveness::Running { return false; }
            use std::io::Read;
            let mut value = Vec::new();
            fs::File::open(&ready).and_then(|f| f.take(257).read_to_end(&mut value)).is_ok()
                && value == self.nonce.as_bytes()
        })
    }
    fn liveness(&mut self) -> Liveness {
        self.job.as_ref().map_or(Liveness::Exited, Job::liveness)
    }
    fn stop(&mut self) -> bool {
        if self.liveness() == Liveness::Exited { return true; }
        let _ = fs::write(self.directory.join("stop"), b"");
        if wait_until(self.stop_timeout, || self.liveness() == Liveness::Exited) { return true; }
        if !self.job.as_ref().is_some_and(Job::terminate) { return false; }
        wait_until(self.kill_timeout, || self.liveness() == Liveness::Exited)
    }
}
impl Drop for JobWorker {
    fn drop(&mut self) {
        let exited = self.liveness() == Liveness::Exited;
        self.job = None; // Close job handle even if the process is still running.
        if exited && self.owns_directory { let _ = fs::remove_dir_all(&self.directory); }
    }
}
