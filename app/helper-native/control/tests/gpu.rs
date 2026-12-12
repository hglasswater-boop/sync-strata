use sync_helper_control::gpu::{parse_nvidia, select_nvidia, Engine, Kind, SelectionError};

#[test]
fn physical_index_and_uuid_selection() {
    let cards = parse_nvidia("5, GPU-b, RTX 3070, 8.6, 581.20, 8192\n2, GPU-a, RTX 3060, 8.6, 581.20, 12288\n");
    assert_eq!(cards.len(), 2);
    let auto = select_nvidia(&cards, None).unwrap();
    assert_eq!(auto.gpu.index, 2);
    assert_eq!(auto.engine, Some(Engine::Cuda13));
    assert_eq!(select_nvidia(&cards, Some(" GPU-b ")).unwrap().gpu.index, 5);
    assert_eq!(select_nvidia(&cards, Some("GPU-missing")).unwrap_err(), SelectionError::MissingOrAmbiguous);
}

#[test]
fn support_priority_and_explicit_unsupported() {
    let cards = parse_nvidia("0,GPU-a,P100,6.0,581,16384\n1,GPU-b,RTX 3070,8.6,581,8192\n2,GPU-c,old,5.0,581,24576\n");
    assert_eq!(select_nvidia(&cards, None).unwrap().gpu.index, 1);
    let old = select_nvidia(&cards, Some("GPU-c")).unwrap();
    assert_eq!(old.kind, Kind::TooOld);
    assert_eq!(old.engine, None);
    assert_eq!(select_nvidia(&cards, Some("GPU-a")).unwrap().engine, Some(Engine::Cuda12));
}

#[test]
fn malformed_and_duplicate_rows() {
    let cards = parse_nvidia("bad\n0,GPU-a,one,NaN,581,1024\n1,GPU-a,two,8.6,581,-1\n2,GPU-a,three,8.6,581,1024\n4,GPU-a,four,8.6,581,1024");
    assert_eq!(cards.len(), 2);
    assert_eq!(select_nvidia(&cards, Some("GPU-a")).unwrap_err(), SelectionError::MissingOrAmbiguous);
    assert_eq!(select_nvidia(&cards, None).unwrap().gpu.index, 2);
    assert_eq!(select_nvidia(&[], None).unwrap_err(), SelectionError::MissingOrAmbiguous);
}

#[test]
fn rounded_vram_tie_uses_compute_capability() {
    let cards = parse_nvidia("0,GPU-a,A,8.6,581,8193\n1,GPU-b,B,8.9,581,8192");
    assert_eq!(select_nvidia(&cards, None).unwrap().gpu.index, 1);
}
