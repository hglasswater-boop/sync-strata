use std::process::Command;

#[test]
fn rejects_invalid_invocation() {
    let exe = env!("CARGO_BIN_EXE_sync-native");
    for args in [vec![], vec!["gpu"], vec!["gpu", "--nvidia-smi", "relative"], vec!["other"]] {
        assert!(!Command::new(exe).args(args).output().unwrap().status.success());
    }
}
