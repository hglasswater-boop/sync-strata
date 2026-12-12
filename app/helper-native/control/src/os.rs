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
