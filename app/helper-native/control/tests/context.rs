use sync_helper_control::context::{Context, Kv, Vram, Fit, resolve, dsh_numbers, CONTEXTS, FORMATS};

#[test]
fn python_reference_matrix() {
    // Captured from sync_ctx.py's pure selection functions under Python.
    let rows = [
        (0.000, "oooooooooooo", "00 00 01 02 00 10 20 30"),
        (6.000, "bbbbbbbbbbbb", "02 00 01 02 02 12 22 32"),
        (7.000, "bbbbbbbbbbbb", "02 00 01 02 02 12 22 32"),
        (7.250, "bbwbbbbbbbbb", "02 00 01 02 02 12 22 32"),
        (7.500, "wwobbwbbbbbb", "02 00 01 02 02 12 22 32"),
        (7.600, "owobbwbbbbbb", "00 00 01 02 00 12 22 32"),
        (7.990, "ooowwobbwbbb", "12 00 01 12 00 12 22 32"),
        (8.000, "ooowwobbwbbb", "12 00 01 12 00 12 22 32"),
        (9.000, "oooooowwobbw", "10 10 11 22 00 10 22 32"),
        (10.000, "ooooooooowbo", "20 20 21 32 00 10 20 32"),
        (12.000, "oooooooooowo", "30 30 21 32 00 10 20 30"),
        (16.000, "oooooooooooo", "30 30 31 32 00 10 20 30"),
        (24.000, "oooooooooooo", "30 30 31 32 00 10 20 30"),
        (7.395, "wbwbbbbbbbbb", "00 00 01 02 00 12 22 32"),
        (7.405, "wbobbbbbbbbb", "02 00 01 02 02 12 22 32"),
        (7.785, "ooowbobbbbbb", "12 00 01 12 00 12 22 32"),
    ];
    for (value, fits, choices) in rows {
        let vram = Vram::new(Some(value)).unwrap();
        let mut actual = String::new();
        for c in CONTEXTS {
            for k in FORMATS {
                actual.push(match vram.fit(c,k) { Fit::Ok => 'o', Fit::Warn => 'w', Fit::Block => 'b' });
                assert_eq!(resolve(Some(c), Some(k), vram), (c,k));
            }
        }
        assert_eq!(actual, fits, "VRAM {value}");
        let mut actual = Vec::new();
        let mut choice = |c,k| {
            let (c,k) = resolve(c,k,vram);
            actual.push(format!("{}{}", CONTEXTS.iter().position(|x| *x == c).unwrap(), FORMATS.iter().position(|x| *x == k).unwrap()));
        };
        choice(None,None);
        for k in FORMATS { choice(None,Some(k)); }
        for c in CONTEXTS { choice(Some(c),None); }
        assert_eq!(actual.join(" "), choices, "VRAM {value}");
    }
}

#[test]
fn aliases_and_invalid_values() {
    assert_eq!(Context::parse(" 32K "), Some(Context::C32));
    assert_eq!(Context::parse("65536.0"), Some(Context::C64));
    assert_eq!(Context::parse("131072"), Some(Context::C128));
    assert_eq!(Context::parse("256k"), Some(Context::C256));
    assert_eq!(Context::parse("64"), None);
    assert_eq!(Context::parse("nan"), None);
    assert_eq!(Kv::parse("K8"), Some(Kv::Int8));
    assert_eq!(Kv::parse("q4_0"), Some(Kv::Q4));
    assert_eq!(Kv::parse("k4"), Some(Kv::Q4));
    assert_eq!(Kv::parse("k8v4"), Some(Kv::K8v4));
    assert!(Vram::new(Some(f64::NAN)).is_none());
    assert!(Vram::new(Some(-1.0)).is_none());
    assert_eq!(resolve(None,None,Vram::new(None).unwrap()), (Context::C32,Kv::K8v4));
}

#[test]
fn kv_and_compaction_values() {
    assert_eq!(Context::C256.kv_gib(Kv::Q4), 1.722);
    let expected = [(8192,4096,4096,20480),(16384,8192,8192,40960),
                    (32768,8192,16384,90112),(65536,8192,32768,188416)];
    for (c, expected) in CONTEXTS.into_iter().zip(expected) {
        let n = dsh_numbers(c.tokens());
        assert_eq!((n.max_tokens,n.headroom,n.summary_max,n.compact_at),expected);
    }
}
