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


#[test]
fn reference_tcp_ports() {
    use sync_helper_control::os::{parse_proc_tcp, parse_windows_tcp_table};
    use std::collections::BTreeSet;
    let proc = "sl local_address rem_address st\n 0: 0100007F:1F90 00000000:0000 0A\n 1: 00000000:1234 00000000:0000 01\n 2: 00000000000000000000000000000000:1F90 0:0 0A\n 3: 00000000:01BB 0:0 0A\n";
    assert_eq!(parse_proc_tcp(proc), Some(BTreeSet::from([443, 8080])));
    assert_eq!(parse_proc_tcp("header\n0: invalid 0:0 0A\n"), None);
    assert_eq!(parse_proc_tcp("header\n"), Some(BTreeSet::new()));
    for (row, offset) in [(24, 8), (56, 20)] {
        let mut bytes = vec![0; 4 + 2 * row];
        bytes[..4].copy_from_slice(&2u32.to_le_bytes());
        for i in 0..2 {
            let at = 4 + i * row + offset;
            bytes[at..at+2].copy_from_slice(&8080u16.to_be_bytes());
        }
        assert_eq!(parse_windows_tcp_table(&bytes, row == 56), Some(BTreeSet::from([8080])));
        assert_eq!(parse_windows_tcp_table(&bytes[..bytes.len()-1], row == 56), None);
    }
}

#[test]
fn actual_tcp_listener() {
    use std::net::TcpListener;
    use sync_helper_control::os::listen_ports;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    assert!(listen_ports().expect("TCP table observation").contains(&listener.local_addr().unwrap().port()));
    if let Ok(listener6) = TcpListener::bind(("::1", 0)) {
        assert!(listen_ports().expect("IPv6 table observation").contains(&listener6.local_addr().unwrap().port()));
    }
}


#[test]
fn reference_installed_memory_values() {
    use sync_helper_control::os::{installed_override, installed_bytes_gib};
    assert_eq!(installed_override(Some(" 64.125 ")), Some(64.125));
    for value in ["", "bad", "nan", "inf", "-1", "0"] {
        assert_eq!(installed_override(Some(value)), None);
    }
    assert_eq!(installed_override(None), None);
    assert_eq!(installed_bytes_gib(64 * 1024u64.pow(3)), Some(64.0));
    assert_eq!(installed_bytes_gib(5 * 1024u64.pow(3) / 4), Some(1.2));
    assert_eq!(installed_bytes_gib(7 * 1024u64.pow(3) / 4), Some(1.8));
    assert_eq!(installed_bytes_gib(0), None);
}

#[test]
fn reference_sysfs_installed_memory() {
    use sync_helper_control::os::installed_from_sysfs;
    use std::{fs, time::{SystemTime, UNIX_EPOCH}};
    let base = std::env::temp_dir().join(format!("sync-ram-{}-{}", std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&base).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let _cleanup = Cleanup(base.clone());
    fs::write(base.join("block_size_bytes"), "40000000\n").unwrap();
    for name in ["memory0", "memory1", "memory2", "memory3x", "memory"] {
        fs::create_dir(base.join(name)).unwrap();
    }
    fs::write(base.join("memory0/online"), "1\n").unwrap();
    fs::write(base.join("memory1/online"), "0\n").unwrap();
    // memory2 has no online attribute: the reference counts it.
    assert_eq!(installed_from_sysfs(&base), Some(2.0));
    fs::write(base.join("block_size_bytes"), "invalid").unwrap();
    assert_eq!(installed_from_sysfs(&base), None);
    fs::write(base.join("block_size_bytes"), "ffffffffffffffff").unwrap();
    assert_eq!(installed_from_sysfs(&base), None);
}


#[test]
fn reference_process_stat() {
    use sync_helper_control::os::parse_proc_created;
    // Fields 3..22: state, 18 intervening fields, starttime.
    let fields = ["1"; 18].join(" ");
    let stat = format!("123 (worker ) name) S {fields} 987654 0");
    assert_eq!(parse_proc_created(stat.as_bytes()), Some(987654));
    for state in ["Z", "X"] {
        let stat = format!("123 (worker) {state} {fields} 987654");
        assert_eq!(parse_proc_created(stat.as_bytes()), None);
    }
    let mut non_utf8 = b"123 (\xff) R ".to_vec();
    non_utf8.extend_from_slice(format!("{fields} 42").as_bytes());
    assert_eq!(parse_proc_created(&non_utf8), Some(42));
    assert_eq!(parse_proc_created(b"123 (worker) S 1"), None);
    assert_eq!(parse_proc_created(b"invalid"), None);
    let invalid = format!("123 (worker) S {fields} -1");
    assert_eq!(parse_proc_created(invalid.as_bytes()), None);
}

#[test]
fn actual_process_identity() {
    use sync_helper_control::os::proc_created;
    let pid = std::process::id();
    let created = proc_created(pid).expect("current process creation time");
    assert_eq!(proc_created(pid), Some(created));
    assert_eq!(proc_created(0), None);
}


#[test]
fn reference_process_parent() {
    use sync_helper_control::os::parse_proc_parent;
    assert_eq!(parse_proc_parent(b"123 (worker ) name) S 42 1"), Some(42));
    assert_eq!(parse_proc_parent(b"123 (\xff) Z 0 1"), Some(0));
    assert_eq!(parse_proc_parent(b"123 (worker) X 7"), Some(7));
    assert_eq!(parse_proc_parent(b"123 (worker) S"), None);
    assert_eq!(parse_proc_parent(b"123 (worker) S -1"), None);
    assert_eq!(parse_proc_parent(b"123 (worker) S 4294967296"), None);
    assert_eq!(parse_proc_parent(b"invalid"), None);
}

#[test]
fn actual_process_list() {
    let pairs = sync_helper_control::os::proc_pairs().expect("process observation");
    assert!(pairs.iter().any(|&(pid, _)| pid == std::process::id()));
}
