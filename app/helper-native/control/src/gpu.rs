//! NVIDIA inventory and selection, independent of process execution.
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub index: u32,
    pub uuid: String,
    pub name: String,
    pub cc: f64,
    pub driver: String,
    pub vram_mib: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine { Cuda12, Cuda13 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Ok, Untested, Turing, Experimental, TooOld }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection<'a> {
    pub gpu: &'a Gpu,
    pub engine: Option<Engine>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionError { MissingOrAmbiguous }

pub fn parse_nvidia(output: &str) -> Vec<Gpu> {
    output.lines().filter_map(|line| {
        let fields: Vec<_> = line.split(',').map(str::trim).collect();
        let [index, uuid, name, cc, driver, memory] = fields.as_slice() else { return None; };
        let cc: f64 = cc.parse().ok()?;
        if !cc.is_finite() || cc < 0.0 || uuid.is_empty() || name.is_empty() {
            return None;
        }
        Some(Gpu {
            index: index.parse().ok()?,
            uuid: (*uuid).into(),
            name: (*name).into(),
            cc,
            driver: (*driver).into(),
            vram_mib: memory.parse().ok()?,
        })
    }).collect()
}

pub fn classify(cc: f64) -> (Option<Engine>, Kind) {
    use Engine::*;
    use Kind::*;
    if (12.0..99.0).contains(&cc) { (Some(Cuda13), Untested) }
    else if (8.6..12.0).contains(&cc) { (Some(Cuda13), Ok) }
    else if (8.0..8.6).contains(&cc) { (Some(Cuda13), Untested) }
    else if (7.5..7.6).contains(&cc) { (Some(Cuda13), Turing) }
    else if (6.0..7.5).contains(&cc) { (Some(Cuda12), Experimental) }
    else { (None, TooOld) }
}

// Match the old one-decimal GiB ranking using exact integer, ties-to-even arithmetic.
fn vram_rank(mib: u64) -> u128 {
    let n = u128::from(mib) * 10;
    let q = n / 1024;
    let r = n % 1024;
    q + if r > 512 || (r == 512 && q % 2 == 1) { 1 } else { 0 }
}

fn rank(gpu: &Gpu) -> (bool, bool, u128, f64) {
    let (engine, kind) = classify(gpu.cc);
    (engine.is_some(), engine.is_some() && kind != Kind::Experimental, vram_rank(gpu.vram_mib), gpu.cc)
}

pub fn select_nvidia<'a>(cards: &'a [Gpu], primary: Option<&str>) -> Result<Selection<'a>, SelectionError> {
    let gpu = if let Some(uuid) = primary.map(str::trim).filter(|s| !s.is_empty()) {
        let mut matches = cards.iter().filter(|g| g.uuid == uuid);
        let gpu = matches.next().ok_or(SelectionError::MissingOrAmbiguous)?;
        if matches.next().is_some() { return Err(SelectionError::MissingOrAmbiguous); }
        gpu
    } else {
        let mut cards = cards.iter();
        let mut best = cards.next().ok_or(SelectionError::MissingOrAmbiguous)?;
        for candidate in cards {
            if rank(candidate) > rank(best) { best = candidate; }
        }
        best
    };
    let (engine, kind) = classify(gpu.cc);
    Ok(Selection { gpu, engine, kind })
}
