//! Bounded generation-scoped mailbox for a trusted, single-writer local peer.
//! Published files must be immutable until every reader has exited.
use crate::{decode, encode, Frame, HEADER_SIZE, MAX_PAYLOAD};
use crate::state::Task;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

struct Mapping { ptr: *const u8, len: usize }
impl Mapping {
    fn read(file: &File, len: usize) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            extern "C" {
                fn mmap(addr: *mut std::ffi::c_void, length: usize, prot: i32,
                        flags: i32, fd: i32, offset: std::ffi::c_long) -> *mut std::ffi::c_void;
            }
            let ptr = unsafe { mmap(std::ptr::null_mut(), len, 1, 1, file.as_raw_fd(), 0) };
            if ptr as usize == usize::MAX { return Err(io::Error::last_os_error()); }
            if ptr.is_null() {
                unsafe { unmap(ptr.cast(), len); }
                return Err(invalid("null mapping"));
            }
            Ok(Self { ptr: ptr.cast(), len })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use std::ffi::c_void;
            #[link(name = "kernel32")]
            extern "system" {
                fn CreateFileMappingW(file: *mut c_void, attr: *const c_void, protect: u32,
                    high: u32, low: u32, name: *const u16) -> *mut c_void;
                fn MapViewOfFile(mapping: *mut c_void, access: u32, high: u32, low: u32, len: usize) -> *mut c_void;
                fn CloseHandle(handle: *mut c_void) -> i32;
            }
            let handle = unsafe { CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), 2, 0, 0, std::ptr::null()) };
            if handle.is_null() { return Err(io::Error::last_os_error()); }
            let ptr = unsafe { MapViewOfFile(handle, 4, 0, 0, len) };
            let error = if ptr.is_null() { Some(io::Error::last_os_error()) } else { None };
            unsafe { CloseHandle(handle); }
            if let Some(e) = error { return Err(e); }
            Ok(Self { ptr: ptr.cast(), len })
        }
    }
    // The mapping owns the view. The private protocol forbids mutation or
    // truncation of a published file; no concurrent writer may modify this view.
    fn bytes(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.ptr, self.len) } }
}
#[cfg(target_os = "linux")]
unsafe fn unmap(ptr: *const u8, len: usize) {
    extern "C" { fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32; }
    unsafe { munmap(ptr.cast_mut().cast(), len); }
}
#[cfg(windows)]
unsafe fn unmap(ptr: *const u8, _len: usize) {
    #[link(name = "kernel32")]
    extern "system" { fn UnmapViewOfFile(address: *const std::ffi::c_void) -> i32; }
    unsafe { UnmapViewOfFile(ptr.cast()); }
}
impl Drop for Mapping { fn drop(&mut self) { unsafe { unmap(self.ptr, self.len); } } }

fn path(dir: &Path, task: u64, suffix: &str) -> PathBuf {
    dir.join(format!("{task}.{suffix}"))
}

fn publish(dir: &Path, generation: u64, task: u64, suffix: &str, payload: &[u8], limit: usize) -> io::Result<()> {
    let bytes = encode(Frame { generation, task_id: task, payload }, limit)
        .map_err(|_| invalid("invalid frame"))?;
    let target = path(dir, task, suffix);
    let temporary = path(dir, task, &format!("{suffix}.tmp"));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let result = file.write_all(&bytes);
    drop(file);
    let result = result.and_then(|()| fs::hard_link(&temporary, &target));
    let _ = fs::remove_file(&temporary);
    result
}

fn read(dir: &Path, generation: u64, task: u64, suffix: &str, limit: usize) -> io::Result<Vec<u8>> {
    if generation == 0 || task == 0 || limit > MAX_PAYLOAD { return Err(invalid("invalid request")); }
    let file = File::open(path(dir, task, suffix))?;
    let metadata = file.metadata()?;
    let len = metadata.len();
    if !metadata.is_file() || len < HEADER_SIZE as u64 || len > (HEADER_SIZE + limit) as u64 {
        return Err(invalid("invalid frame size"));
    }
    let view = Mapping::read(&file, len as usize)?;
    let frame = decode(view.bytes(), limit).map_err(|_| invalid("invalid frame"))?;
    if frame.generation != generation || frame.task_id != task { return Err(invalid("stale frame")); }
    Ok(frame.payload.to_vec())
}

/// # Safety
/// The caller must ensure the private mailbox's published files cannot be
/// modified or truncated while mapped, and that the directory remains owned.
pub unsafe fn read_request(dir: &Path, generation: u64, task: u64, limit: usize) -> io::Result<Vec<u8>> {
    read(dir, generation, task, "request", limit)
}

/// # Safety
/// Same immutable-file and private-directory contract as read_request.
pub unsafe fn write_result(dir: &Path, generation: u64, task: u64, payload: &[u8], limit: usize) -> io::Result<()> {
    unsafe { read_request(dir, generation, task, limit)?; }
    publish(dir, generation, task, "result", payload, limit)
}

pub struct Mailbox {
    directory: PathBuf, generation: u64, max_tasks: usize, limit: usize,
    seen: BTreeSet<u64>, pending: BTreeMap<Task, Instant>, closed: bool, removed: bool,
}
impl Mailbox {
    /// # Safety
    /// The caller must keep this directory exclusively owned through close and
    /// ensure that no peer mutates or truncates published files while mapped.
    pub unsafe fn create(directory: PathBuf, generation: u64, max_tasks: usize, limit: usize) -> io::Result<Self> {
        if !directory.is_absolute() || generation == 0 || max_tasks == 0 || max_tasks > 64
            || limit > MAX_PAYLOAD || 2 * max_tasks as u64 * (HEADER_SIZE + limit) as u64 > MAX_PAYLOAD as u64 {
            return Err(invalid("invalid mailbox configuration"));
        }
        let mut builder = fs::DirBuilder::new();
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        Ok(Self { directory, generation, max_tasks, limit, seen: BTreeSet::new(), pending: BTreeMap::new(), closed: false, removed: false })
    }
    pub fn directory(&self) -> &Path { &self.directory }

    pub fn submit(&mut self, id: u64, payload: &[u8], now: Instant, timeout: Duration) -> io::Result<Task> {
        if self.closed || id == 0 || self.seen.contains(&id) || self.seen.len() >= self.max_tasks
            || payload.len() > self.limit || timeout.is_zero() {
            return Err(invalid("closed, full or invalid mailbox"));
        }
        let deadline = now.checked_add(timeout).ok_or_else(|| invalid("invalid timeout"))?;
        self.seen.insert(id);
        publish(&self.directory, self.generation, id, "request", payload, self.limit)?;
        let task = Task { generation: self.generation, id };
        self.pending.insert(task, deadline);
        Ok(task)
    }
    pub fn cancel(&mut self, task: Task) -> bool { self.pending.remove(&task).is_some() }
    /// 'now' is the caller's observation time. The controller must recheck the
    /// deadline/generation at the actual result-commit boundary.
    pub fn poll(&mut self, task: Task, now: Instant) -> io::Result<Option<Vec<u8>>> {
        let deadline = *self.pending.get(&task).ok_or_else(|| invalid("unknown or retired task"))?;
        if now >= deadline {
            self.cancel(task);
            return Err(io::Error::new(io::ErrorKind::TimedOut, "task expired"));
        }
        match read(&self.directory, task.generation, task.id, "result", self.limit) {
            Ok(payload) => { self.cancel(task); Ok(Some(payload)) }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => { self.cancel(task); Err(e) }
        }
    }
    pub fn close(&mut self, worker_exited: bool) -> io::Result<()> {
        if !worker_exited { return Err(invalid("worker exit unverified")); }
        if self.removed { return Ok(()); }
        self.closed = true;
        self.pending.clear();
        match fs::remove_dir_all(&self.directory) {
            Ok(()) => {},
            Err(e) if e.kind() == io::ErrorKind::NotFound => {},
            Err(e) => return Err(e),
        }
        self.removed = true;
        Ok(())
    }
}
// No implicit deletion on Drop: worker exit must be confirmed by the caller.
