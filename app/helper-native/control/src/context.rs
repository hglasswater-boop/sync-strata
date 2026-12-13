//! Context and KV policy ported from app/launcher/sync_ctx.py.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context { C32, C64, C128, C256 }
pub const CONTEXTS: [Context; 4] = [Context::C32,Context::C64,Context::C128,Context::C256];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kv { K8v4, Int8, Q4 }
pub const FORMATS: [Kv; 3] = [Kv::K8v4,Kv::Int8,Kv::Q4];
const KV_PREF: [Kv; 3] = [Kv::K8v4,Kv::Q4,Kv::Int8];
const KV_LEXICAL: [Kv; 3] = [Kv::Int8,Kv::K8v4,Kv::Q4];

impl Context {
    pub fn tokens(self) -> u32 { [32768,65536,131072,262144][self as usize] }
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim().to_ascii_lowercase();
        let n = if let Some(k) = input.strip_suffix('k') {
            if k.is_empty() || !k.bytes().all(|b| b.is_ascii_digit()) { return None; }
            k.parse::<u32>().ok()?.checked_mul(1024)?
        } else {
            let n = input.parse::<f64>().ok()?;
            if !n.is_finite() || n < 0.0 || n > u32::MAX as f64 { return None; }
            n.trunc() as u32
        };
        CONTEXTS.into_iter().find(|c| c.tokens() == n)
    }
    pub fn kv_gib(self, kv: Kv) -> f64 {
        // Values are the original Python round(base*factor, 3) results.
        const GIB: [[f64;3];4] = [
            [0.360,0.468,0.234], [0.680,0.884,0.442],
            [1.320,1.716,0.858], [2.650,3.445,1.722],
        ];
        GIB[self as usize][kv as usize]
    }
}
impl Kv {
    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "k8v4" => Some(Self::K8v4),
            "int8" | "k8" => Some(Self::Int8),
            "q4_0" | "k4" => Some(Self::Q4),
            _ => None,
        }
    }
    pub fn engine_name(self) -> &'static str {
        match self { Self::K8v4 => "k8v4", Self::Int8 => "int8", Self::Q4 => "q4_0" }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit { Ok, Warn, Block }
#[derive(Debug, Clone, Copy)]
pub struct Vram { room: Option<f64> }
impl Vram {
    pub fn new(gib: Option<f64>) -> Option<Self> {
        let Some(gib) = gib else { return Some(Self { room: None }); };
        if !gib.is_finite() || gib < 0.0 { return None; }
        let room = if gib == 0.0 { None } else {
            // Formatting preserves decimal rounding of the binary float,
            // including ties; the old policy compares rounded room, not raw VRAM.
            Some(format!("{:.2}", gib - 7.0).parse::<f64>().ok()?)
        };
        Some(Self { room })
    }
    pub fn fit(self, c: Context, k: Kv) -> Fit {
        let Some(room) = self.room else { return Fit::Ok; };
        let g = c.kv_gib(k);
        if g <= 0.6 * room { Fit::Ok }
        else if g <= 0.95 * room { Fit::Warn }
        else { Fit::Block }
    }
}
pub fn resolve(context: Option<Context>, kv: Option<Kv>, vram: Vram) -> (Context,Kv) {
    use Context::*;
    use Kv::*;
    if vram.room.is_none() {
        return (context.unwrap_or(C32),kv.unwrap_or(K8v4));
    }
    let longest = |k, status| CONTEXTS.into_iter().rev().find(|&c| vram.fit(c,k) == status);
    let shortest = |k, status| CONTEXTS.into_iter().find(|&c| vram.fit(c,k) == status);
    match (context,kv) {
        (Some(c),Some(k)) => (c,k),
        (None,Some(k)) => (longest(k,Fit::Ok).or_else(|| shortest(k,Fit::Warn)).unwrap_or(C32),k),
        (Some(c),None) => {
            for status in [Fit::Ok,Fit::Warn] {
                if let Some(k) = KV_PREF.into_iter().find(|&k| vram.fit(c,k) == status) { return (c,k); }
            }
            (c,Q4)
        }
        (None,None) => {
            let k8 = longest(K8v4,Fit::Ok);
            if let Some(c) = k8.filter(|&c| c >= C64) { return (c,K8v4); }
            if vram.fit(C64,Q4) == Fit::Ok { return (C64,Q4); }
            if let Some(c) = k8 { return (c,K8v4); }
            for status in [Fit::Ok,Fit::Warn] {
                for c in CONTEXTS {
                    if let Some(k) = KV_LEXICAL.into_iter().find(|&k| vram.fit(c,k) == status) { return (c,k); }
                }
            }
            (C32,Q4)
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DshNumbers {
    pub max_tokens: u32, pub headroom: u32, pub summary_max: u32, pub compact_at: u32,
}
pub fn dsh_numbers(ctx: u32) -> DshNumbers {
    let (max_tokens,headroom,summary_max) = match ctx {
        32768 => (8192,4096,4096), 65536 => (16384,8192,8192),
        131072 => (32768,8192,16384), 262144 => (65536,8192,32768),
        _ => ((ctx/4).min(65536),(ctx/8).min(8192),(ctx/8).min(32768)),
    };
    let compact_at = ((u64::from(ctx)*9/10) as u32).min(ctx-max_tokens-headroom);
    DshNumbers { max_tokens,headroom,summary_max,compact_at }
}
