use sync_helper_control::{decode, encode, Frame};

const FIXTURE: &[u8] = b"SHP1\x07\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\x03\0\0\0abc";

#[test]
fn wire_fixture() {
    let frame = Frame { generation: 7, task_id: 1, payload: b"abc" };
    assert_eq!(encode(frame, 3).unwrap(), FIXTURE);
    assert_eq!(decode(FIXTURE, 3).unwrap(), frame);
}

#[test]
fn reject_invalid_frames() {
    assert!(decode(&FIXTURE[..23], 3).is_err());
    assert!(decode(FIXTURE, 2).is_err());
    assert!(decode(&FIXTURE[..26], 3).is_err());
    let mut bad = FIXTURE.to_vec();
    bad[4..12].fill(0);
    assert!(decode(&bad, 3).is_err());
    bad.copy_from_slice(FIXTURE);
    bad[0] = 0;
    assert!(decode(&bad, 3).is_err());
    bad = FIXTURE.to_vec();
    bad.push(0);
    assert!(decode(&bad, 4).is_err());
    assert!(encode(Frame { generation: 1, task_id: 0, payload: b"" }, 0).is_err());
}
