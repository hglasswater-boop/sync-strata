use std::path::Path;
use sync_helper_control::os::{default_home, default_models, parse_meminfo, parse_cpu_flags, memory_gib, cpu_flags};

#[test]
fn reference_paths() {
    let home = Path::new("/user");
    let custom = Path::new("/custom");
    let empty = Path::new("");
    assert_eq!(default_home(false, Some(home), None).unwrap(), home.join(".config/SyncStrata"));
    assert_eq!(default_home(false, Some(home), Some(empty)).unwrap(), home.join(".config/SyncStrata"));
    assert_eq!(default_home(true, Some(home), None).unwrap(), home.join("SyncStrata"));
    for windows in [false,true] {
        assert_eq!(default_home(windows, None, Some(custom)).unwrap(), custom.join("SyncStrata"));
        assert!(default_home(windows,None,None).is_none());
    }
    assert_eq!(default_models(true,custom,None,None).unwrap(), custom.join("models"));
    assert_eq!(default_models(false,custom,Some(home),None).unwrap(), home.join(".local/share/SyncStrata/models"));
    assert_eq!(default_models(false,home,None,Some(custom)).unwrap(), custom.join("SyncStrata/models"));
}
#[test]
fn reference_memory_and_cpu() {
    assert_eq!(parse_meminfo("MemTotal: 67108864 kB\nMemFree: 1048576 kB\nMemAvailable: 33554432 kB\n"),Some((64.0,32.0)));
    assert_eq!(parse_meminfo("MemTotal: 8388608 kB\nMemFree: 1048576 kB\n"),Some((8.0,1.0)));
    assert_eq!(parse_meminfo("MemTotal: invalid kB\n"),None);
    assert_eq!(parse_meminfo(""),None);
    assert_eq!(parse_cpu_flags("processor: 0\nflags : avx2 avx512f\nflags : sse\n"),(true,true));
    assert_eq!(parse_cpu_flags("flags : avx2x\nflags : avx2\n"),(false,false));
}
#[test]
fn actual_os_observation() {
    let (total, available) = memory_gib().expect("OS memory observation");
    assert!(total > 0.0 && available >= 0.0 && available <= total);
    let _ = cpu_flags();
}
