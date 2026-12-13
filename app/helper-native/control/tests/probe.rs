use sync_helper_control::probe::{free_from_csv, valid_uuid, driver_ok};

const A: &str = "GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const B: &str = "GPU-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";

#[test]
fn physical_uuid_and_free_memory() {
    assert!(valid_uuid(A));
    assert!(!valid_uuid("0"));
    assert!(!valid_uuid("MIG-GPU-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"));
    assert_eq!(free_from_csv(A, &format!("{A}, 8192\n")), Some(8192));
    assert_eq!(free_from_csv(A, &format!("{B}, 8192")), None);
    assert_eq!(free_from_csv(A, &format!("{A}, N/A")), None);
    assert_eq!(free_from_csv(A, &format!("{A}, 0")), Some(0));
    assert_eq!(free_from_csv(A, &format!("{A}, 1\n{A}, 2")), None);
    assert_eq!(free_from_csv(A, &format!("{A}, -1")), None);
}

#[test]
fn driver_versions() {
    assert!(driver_ok("580.95.05", "580.95.5"));
    assert!(driver_ok("580.1", "580"));
    assert!(!driver_ok("580.9", "580.95"));
    assert!(!driver_ok("N/A", "580"));
    assert!(!driver_ok("580", "N/A"));
}
