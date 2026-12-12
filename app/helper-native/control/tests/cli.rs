use std::process::Command;

#[test]
fn rejects_invalid_invocation() {
    let exe = env!("CARGO_BIN_EXE_sync-native");
    for args in [vec![], vec!["gpu"], vec!["gpu", "--nvidia-smi", "relative"], vec!["other"]] {
        assert!(!Command::new(exe).args(args).output().unwrap().status.success());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn native_cli_queries_and_selects_physical_gpu() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("strata-cli-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fake = dir.join("nvidia-smi");
    std::fs::write(&fake, "#!/bin/sh\n[ \"$1\" = '--query-gpu=index,uuid,name,compute_cap,driver_version,memory.total' ] || exit 2\n[ \"$2\" = '--format=csv,noheader,nounits' ] || exit 2\nprintf '%s\\n' '5,GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb,RTX 3070,8.6,581,8192' '2,GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa,RTX 3060,8.6,581,12288'\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    let exe = env!("CARGO_BIN_EXE_sync-native");
    let output = Command::new(exe).arg("gpu").arg("--nvidia-smi").arg(&fake).output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "2\tGPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa\tcuda13\t12288");
    let output = Command::new(exe).args(["gpu", "--primary", "GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb", "--nvidia-smi"]).arg(&fake).output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "5\tGPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb\tcuda13\t8192");
    std::fs::remove_dir_all(dir).unwrap();
}
