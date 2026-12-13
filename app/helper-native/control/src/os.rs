//! OS observations used by the launcher. Unknown memory is not zero.
use std::path::{Path, PathBuf};

pub fn default_home(windows: bool, user_home: Option<&Path>, config: Option<&Path>) -> Option<PathBuf> {
    let base = config.filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
        .or_else(|| user_home.filter(|p| !p.as_os_str().is_empty()).map(|p| {
            if windows { p.to_path_buf() } else { p.join(".config") }
        }))?;
    Some(base.join("SyncStrata"))
}

pub fn default_models(windows: bool, sync_home: &Path, user_home: Option<&Path>, data: Option<&Path>) -> Option<PathBuf> {
    if windows { return Some(sync_home.join("models")); }
    let base = data.filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
        .or_else(|| user_home.filter(|p| !p.as_os_str().is_empty()).map(|p| p.join(".local/share")))?;
    Some(base.join("SyncStrata").join("models"))
}

pub fn parse_meminfo(input: &str) -> Option<(f64,f64)> {
    let (mut total, mut available, mut free) = (None,None,None);
    for line in input.lines() {
        let Some((key,value)) = line.split_once(':') else { continue; };
        let target = match key {
            "MemTotal" => &mut total,
            "MemAvailable" => &mut available,
            "MemFree" => &mut free,
            _ => continue,
        };
        let mut fields = value.split_whitespace();
        let kib = fields.next()?.parse::<u64>().ok()?;
        if fields.next() != Some("kB") { return None; }
        *target = Some(kib);
    }
    let total = total?;
    let available = available.or(free)?;
    if total == 0 || available > total { return None; }
    Some((total as f64 / 1048576.0, available as f64 / 1048576.0))
}

pub fn parse_cpu_flags(input: &str) -> (bool,bool) {
    let flags = input.lines().find(|line| line.starts_with("flags"))
        .and_then(|line| line.split_once(':')).map(|(_,v)| v).unwrap_or("");
    (flags.split_whitespace().any(|f| f == "avx2"),
     flags.split_whitespace().any(|f| f == "avx512f"))
}

#[cfg(target_os = "linux")]
pub fn memory_gib() -> Option<(f64,f64)> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}
#[cfg(target_os = "linux")]
pub fn cpu_flags() -> (bool,bool) {
    parse_cpu_flags(&std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default())
}

#[cfg(windows)]
mod win {
    #[repr(C)]
    struct MemoryStatus {
        length: u32, load: u32, total: u64, available: u64,
        total_page: u64, available_page: u64, total_virtual: u64,
        available_virtual: u64, extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
        fn IsProcessorFeaturePresent(feature: u32) -> i32;
        fn GetPhysicallyInstalledSystemMemory(kib: *mut u64) -> i32;
    }
    pub fn memory_gib() -> Option<(f64,f64)> {
        let mut status = MemoryStatus {
            length: std::mem::size_of::<MemoryStatus>() as u32, load: 0,
            total: 0, available: 0, total_page: 0, available_page: 0,
            total_virtual: 0, available_virtual: 0, extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.total == 0
            || status.available > status.total { return None; }
        Some((status.total as f64 / 1073741824.0, status.available as f64 / 1073741824.0))
    }
    pub(super) fn installed_memory() -> Option<f64> {
        let mut kib = 0u64;
        if unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) } != 0 && kib != 0 {
            if let Some(value) = kib.checked_mul(1024).and_then(super::installed_bytes_gib) {
                return Some(value);
            }
        }
        let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let output = crate::probe::bounded_query(&exe, &["-NoProfile", "-NonInteractive", "-Command",
            "(Get-CimInstance Win32_PhysicalMemory | Measure-Object Capacity -Sum).Sum"],
            std::time::Duration::from_secs(30)).ok()?;
        super::installed_bytes_gib(output.trim().parse().ok()?)
    }
    pub fn cpu_flags() -> (bool,bool) {
        unsafe { (IsProcessorFeaturePresent(40) != 0, IsProcessorFeaturePresent(41) != 0) }
    }
}
#[cfg(windows)]
pub use win::{memory_gib,cpu_flags};

#[cfg(not(any(windows,target_os = "linux")))]
pub fn memory_gib() -> Option<(f64,f64)> { None }
#[cfg(not(any(windows,target_os = "linux")))]
pub fn cpu_flags() -> (bool,bool) { (false,false) }


use std::collections::BTreeSet;

/// Linux /proc/net/tcp{,6}: only local endpoints in TCP_LISTEN.
pub fn parse_proc_tcp(input: &str) -> Option<BTreeSet<u16>> {
    let mut ports = BTreeSet::new();
    for line in input.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let local = fields.nth(1);
        if fields.nth(1) != Some("0A") { continue; }
        let (_, port) = local?.rsplit_once(':')?;
        ports.insert(u16::from_str_radix(port, 16).ok()?);
    }
    Some(ports)
}

/// MIB_TCP{6}TABLE_OWNER_PID: DWORD count followed by fixed-width rows.
pub fn parse_windows_tcp_table(bytes: &[u8], ipv6: bool) -> Option<BTreeSet<u16>> {
    let count = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let (row, offset) = if ipv6 { (56, 20) } else { (24, 8) };
    let rows = bytes.get(4..4usize.checked_add(count.checked_mul(row)?)?)?;
    Some(rows.chunks_exact(row).map(|r| u16::from_be_bytes([r[offset], r[offset+1]])).collect())
}

#[cfg(target_os = "linux")]
pub fn listen_ports() -> Option<BTreeSet<u16>> {
    let mut ports = BTreeSet::new();
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        match std::fs::read_to_string(path) {
            Ok(input) => ports.extend(parse_proc_tcp(&input)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return None,
        }
    }
    Some(ports)
}

#[cfg(windows)]
pub fn listen_ports() -> Option<BTreeSet<u16>> {
    use std::ffi::c_void;
    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(table: *mut c_void, size: *mut u32, order: i32,
            family: u32, class: u32, reserved: u32) -> u32;
    }
    const INSUFFICIENT_BUFFER: u32 = 122;
    let mut ports = BTreeSet::new();
    for family in [2u32, 23] {
        let mut size = 0u32;
        let status = unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, family, 3, 0) };
        if status != INSUFFICIENT_BUFFER { return None; }
        let mut complete = false;
        for _ in 0..4 {
            if !(4..=64 * 1024 * 1024).contains(&size) { return None; }
            // DWORD-aligned storage for the Windows API.
            let mut buffer = vec![0u32; (size as usize + 3) / 4];
            let capacity = buffer.len() * 4;
            size = capacity as u32;
            let status = unsafe { GetExtendedTcpTable(buffer.as_mut_ptr().cast(), &mut size, 0, family, 3, 0) };
            if status == INSUFFICIENT_BUFFER { continue; }
            if status != 0 || size as usize > capacity { return None; }
            // The initialized allocation remains alive for the whole read.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size as usize) };
            ports.extend(parse_windows_tcp_table(bytes, family == 23)?);
            complete = true;
            break;
        }
        if !complete { return None; }
    }
    Some(ports)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn listen_ports() -> Option<BTreeSet<u16>> { None }


/// Test override, not an OS measurement.
pub fn installed_override(value: Option<&str>) -> Option<f64> {
    let value: f64 = value?.trim().parse().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Round measured bytes to tenths of a GiB, ties to even.
pub fn installed_bytes_gib(bytes: u64) -> Option<f64> {
    if bytes == 0 { return None; }
    let scaled = u128::from(bytes) * 10;
    let unit = 1u128 << 30;
    let whole = scaled / unit;
    let rest = scaled % unit;
    let up = rest * 2 > unit || (rest * 2 == unit && whole % 2 != 0);
    Some((whole + u128::from(up)) as f64 / 10.0)
}

pub fn installed_from_sysfs(base: &Path) -> Option<f64> {
    let block = std::fs::read_to_string(base.join("block_size_bytes")).ok()?;
    let bytes = u64::from_str_radix(block.trim(), 16).ok()?;
    let mut count = 0u64;
    for entry in std::fs::read_dir(base).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|s| s.strip_prefix("memory")) else { continue; };
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) { continue; }
        if let Ok(online) = std::fs::read_to_string(entry.path().join("online")) {
            if online.trim() != "1" { continue; }
        }
        count = count.checked_add(1)?;
    }
    installed_bytes_gib(count.checked_mul(bytes)?)
}

pub fn installed_mem_gib() -> Option<f64> {
    if let Some(value) = installed_override(std::env::var("SYNC_RAM_INSTALLED_GIB").ok().as_deref()) {
        return Some(value);
    }
    #[cfg(windows)]
    { win::installed_memory() }
    #[cfg(target_os = "linux")]
    { installed_from_sysfs(Path::new("/sys/devices/system/memory")) }
    #[cfg(not(any(windows, target_os = "linux")))]
    { None }
}


/// /proc/PID/stat field 22, in clock ticks since boot. The comm field is opaque.
pub fn parse_proc_created(stat: &[u8]) -> Option<u64> {
    let mut fields = proc_stat_fields(stat)?;
    let state = fields.next()?;
    if state.len() != 1 || state == b"Z" || state == b"X" { return None; }
    std::str::from_utf8(fields.nth(18)?).ok()?.parse().ok()
}

#[cfg(target_os = "linux")]
pub fn proc_created(pid: u32) -> Option<u64> {
    if pid == 0 { return None; }
    parse_proc_created(&std::fs::read(format!("/proc/{pid}/stat")).ok()?)
}

#[cfg(windows)]
mod process_win {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct FileTime { low: u32, high: u32 }
    impl FileTime {
        fn value(&self) -> u64 { (u64::from(self.high) << 32) | u64::from(self.low) }
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetProcessTimes(handle: *mut c_void, created: *mut FileTime, exited: *mut FileTime,
            kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn TerminateProcess(handle: *mut c_void, code: u32) -> i32;
    }
    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) { unsafe { CloseHandle(self.0); } }
    }
    impl Handle {
        fn open(pid: u32, terminate: bool) -> Option<Self> {
            if pid == 0 { return None; }
            let access = 0x00101000 | u32::from(terminate);
            let raw = unsafe { OpenProcess(access, 0, pid) };
            if raw.is_null() { None } else { Some(Self(raw)) }
        }
        fn created(&self) -> Option<u64> {
            let (mut created, mut exited, mut kernel, mut user) = (
                FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
            if unsafe { GetProcessTimes(self.0, &mut created, &mut exited, &mut kernel, &mut user) } == 0 { return None; }
            if unsafe { WaitForSingleObject(self.0, 0) } != 258 { return None; }
            Some(created.value())
        }
    }
    pub fn proc_created(pid: u32) -> Option<u64> { Handle::open(pid, false)?.created() }
    pub(super) fn terminate_checked(pid: u32, expected: u64) -> bool {
        let Some(handle) = Handle::open(pid, true) else { return false; };
        if handle.created() != Some(expected) { return false; }
        if unsafe { TerminateProcess(handle.0, 1) } == 0 { return false; }
        unsafe { WaitForSingleObject(handle.0, 4000) == 0 }
    }
}
#[cfg(windows)]
pub use process_win::proc_created;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn proc_created(_pid: u32) -> Option<u64> { None }


fn proc_stat_fields(stat: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    let end = stat.iter().rposition(|&byte| byte == b')')?;
    Some(stat.get(end + 1..)?.split(|byte| byte.is_ascii_whitespace())
        .filter(|field| !field.is_empty()))
}

/// /proc/PID/stat field 4. Unlike creation-time observation, includes zombies.
pub fn parse_proc_parent(stat: &[u8]) -> Option<u32> {
    let mut fields = proc_stat_fields(stat)?;
    if fields.next()?.len() != 1 { return None; }
    std::str::from_utf8(fields.next()?).ok()?.parse().ok()
}

#[cfg(target_os = "linux")]
pub fn proc_pairs() -> Option<Vec<(u32, u32)>> {
    let mut pairs = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some(pid) = name.to_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u32>().ok()) else { continue; };
        if let Ok(stat) = std::fs::read(entry.path().join("stat")) {
            if let Some(parent) = parse_proc_parent(&stat) { pairs.push((pid, parent)); }
        }
    }
    Some(pairs)
}

#[cfg(windows)]
pub fn proc_pairs() -> Option<Vec<(u32, u32)>> {
    use std::ffi::c_void;
    #[repr(C)]
    struct ProcessEntry {
        size: u32, usage: u32, pid: u32, heap: usize, module: u32,
        threads: u32, parent: u32, priority: i32, flags: u32, exe: [u16; 260],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    struct Snapshot(*mut c_void);
    impl Drop for Snapshot {
        fn drop(&mut self) { unsafe { CloseHandle(self.0); } }
    }
    let raw = unsafe { CreateToolhelp32Snapshot(2, 0) };
    if raw.is_null() || raw as isize == -1 { return None; }
    let snapshot = Snapshot(raw);
    let mut entry: ProcessEntry = unsafe { std::mem::zeroed() };
    entry.size = std::mem::size_of::<ProcessEntry>() as u32;
    let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    let mut pairs = Vec::new();
    while ok != 0 {
        pairs.push((entry.pid, entry.parent));
        ok = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    if unsafe { GetLastError() } == 18 { Some(pairs) } else { None }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn proc_pairs() -> Option<Vec<(u32, u32)>> { None }


#[cfg(all(target_os = "linux", target_pointer_width = "64", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod process_linux {
    use std::ffi::{c_int, c_long, c_ulong, c_void};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    const PIDFD_OPEN: c_long = 434;
    const PIDFD_SEND_SIGNAL: c_long = 424;
    #[repr(C)]
    struct PollFd { fd: c_int, events: i16, revents: i16 }
    extern "C" {
        fn syscall(number: c_long, ...) -> c_long;
        fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int;
    }
    fn send(fd: &OwnedFd, signal: c_int) -> bool {
        unsafe { syscall(PIDFD_SEND_SIGNAL, fd.as_raw_fd(), signal, std::ptr::null::<c_void>(), 0u32) == 0 }
    }
    fn exited(fd: &OwnedFd, timeout: c_int) -> Option<bool> {
        let mut item = PollFd { fd: fd.as_raw_fd(), events: 1, revents: 0 };
        match unsafe { poll(&mut item, 1, timeout) } {
            0 => Some(false),
            1 if item.revents & (1 | 16) != 0 => Some(true),
            _ => None,
        }
    }
    pub(super) fn terminate_checked(pid: u32, expected: u64) -> bool {
        let raw = unsafe { syscall(PIDFD_OPEN, pid as c_int, 0u32) };
        if raw < 0 { return false; }
        // The returned descriptor refers to the original process, not a recycled PID.
        let fd = unsafe { OwnedFd::from_raw_fd(raw as c_int) };
        if super::proc_created(pid) != Some(expected) || exited(&fd, 0) != Some(false) {
            return false;
        }
        if !send(&fd, 15) { return false; }
        match exited(&fd, 3000) {
            Some(true) => true,
            Some(false) => {
                if !send(&fd, 9) { return exited(&fd, 0) == Some(true); }
                exited(&fd, 1000) == Some(true)
            }
            None => false,
        }
    }
}

/// Terminate only the observed process instance, never retry by numeric PID.
pub fn terminate_checked(pid: u32, expected: u64) -> bool {
    if pid <= 1 || pid == std::process::id() || pid > i32::MAX as u32 { return false; }
    #[cfg(windows)]
    { process_win::terminate_checked(pid, expected) }
    #[cfg(all(target_os = "linux", target_pointer_width = "64", any(target_arch = "x86_64", target_arch = "aarch64")))]
    { process_linux::terminate_checked(pid, expected) }
    #[cfg(not(any(windows, all(target_os = "linux", target_pointer_width = "64", any(target_arch = "x86_64", target_arch = "aarch64")))))]
    { let _ = expected; false }
}


#[cfg(unix)]
pub fn restrict(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let mode = if path.is_dir() { 0o700 } else { 0o600 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).is_ok()
}

#[cfg(windows)]
fn acl_grant(user: &str, directory: bool) -> String {
    format!("{user}:{}", if directory { "(OI)(CI)F" } else { "F" })
}

#[cfg(windows)]
pub fn restrict(path: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let Ok(user) = std::env::var("USERNAME") else { return false; };
    if user.is_empty() { return false; }
    std::process::Command::new("icacls")
        .arg(path).args(["/inheritance:r", "/grant:r"])
        .arg(acl_grant(&user, path.is_dir()))
        .creation_flags(0x08000000)
        .output().map(|out| out.status.success()).unwrap_or(false)
}

#[cfg(not(any(unix, windows)))]
pub fn restrict(_path: &Path) -> bool { false }

#[cfg(all(test, windows))]
#[test]
fn reference_acl_grant() {
    assert_eq!(acl_grant("user", true), "user:(OI)(CI)F");
    assert_eq!(acl_grant("user", false), "user:F");
}


/// Request the default browser; success does not imply the page loaded.
pub fn open_url(url: &str) -> bool {
    if !["http://", "https://"].iter().any(|prefix| url.strip_prefix(*prefix).is_some_and(|rest| !rest.is_empty()))
        || url.chars().any(char::is_control) { return false; }
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(hwnd: *mut c_void, operation: *const u16, file: *const u16,
                parameters: *const u16, directory: *const u16, show: i32) -> isize;
        }
        let file: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
        let operation: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
        unsafe { ShellExecuteW(std::ptr::null_mut(), operation.as_ptr(), file.as_ptr(),
            std::ptr::null(), std::ptr::null(), 1) > 32 }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        extern "C" { fn setsid() -> i32; }
        let mut command = Command::new("xdg-open");
        command.arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // setsid is async-signal-safe; no allocation on the successful path.
        unsafe { command.pre_exec(|| {
            if setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        }); }
        command.spawn().is_ok()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    { false }
}
