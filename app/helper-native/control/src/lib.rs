//! Native helper protocol and control. No CUDA or external dependencies.
pub mod state;
pub mod gpu;
pub mod context;
pub mod os;
pub mod probe;
pub mod manager;
#[cfg(any(windows, target_os = "linux"))]
pub mod ipc;
#[cfg(windows)]
pub mod windows_job;
pub const HEADER_SIZE: usize = 24;
pub const MAX_PAYLOAD: usize = 64 * 1024 * 1024;
const MAGIC: &[u8; 4] = b"SHP1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub generation: u64,
    pub task_id: u64,
    pub payload: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidFrame;

fn valid(frame: Frame<'_>, limit: usize) -> bool {
    limit <= MAX_PAYLOAD && frame.generation != 0 && frame.task_id != 0
        && frame.payload.len() <= limit
}

pub fn encode(frame: Frame<'_>, limit: usize) -> Result<Vec<u8>, InvalidFrame> {
    if !valid(frame, limit) {
        return Err(InvalidFrame);
    }
    let mut bytes = Vec::with_capacity(HEADER_SIZE + frame.payload.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&frame.generation.to_le_bytes());
    bytes.extend_from_slice(&frame.task_id.to_le_bytes());
    bytes.extend_from_slice(&(frame.payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(frame.payload);
    Ok(bytes)
}

pub fn decode(bytes: &[u8], limit: usize) -> Result<Frame<'_>, InvalidFrame> {
    if bytes.len() < HEADER_SIZE || &bytes[..4] != MAGIC {
        return Err(InvalidFrame);
    }
    let generation = u64::from_le_bytes(bytes[4..12].try_into().map_err(|_| InvalidFrame)?);
    let task_id = u64::from_le_bytes(bytes[12..20].try_into().map_err(|_| InvalidFrame)?);
    let length = u32::from_le_bytes(bytes[20..24].try_into().map_err(|_| InvalidFrame)?) as usize;
    let frame = Frame { generation, task_id, payload: &bytes[HEADER_SIZE..] };
    if length != frame.payload.len() || !valid(frame, limit) {
        return Err(InvalidFrame);
    }
    Ok(frame)
}
