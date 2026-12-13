//! Diagnostic CLI; intentionally not a replacement for the existing sync CLI.
use std::{env, path::PathBuf, process::ExitCode};
use sync_helper_control::{gpu::{select_nvidia, Engine}, probe::{inventory, valid_uuid}};

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    if command.as_deref().and_then(|s| s.to_str()) == Some("ports-v1") {
        if args.next().is_some() { return Err("ports-v1 takes no arguments".into()); }
        let ports = sync_helper_control::os::listen_ports().ok_or("TCP observation unavailable")?;
        println!("ports-v1");
        for port in ports { println!("{port}"); }
        return Ok(());
    }
    match command.as_deref().and_then(|s| s.to_str()) {
        Some("memory-v1") => {
            if args.next().is_some() { return Err("memory-v1 takes no arguments".into()); }
            let (total, available) = sync_helper_control::os::memory_gib().ok_or("memory observation unavailable")?;
            println!("memory-v1\n{total}\n{available}");
            return Ok(());
        }
        Some("cpu-v1") => {
            if args.next().is_some() { return Err("cpu-v1 takes no arguments".into()); }
            let (avx2, avx512f) = sync_helper_control::os::cpu_flags();
            println!("cpu-v1\n{}\n{}", u8::from(avx2), u8::from(avx512f));
            return Ok(());
        }
        _ => {}
    }
    if command.as_deref().and_then(|s| s.to_str()) != Some("gpu") {
        return Err("usage: sync-native ports-v1 | memory-v1 | cpu-v1 | gpu [--primary UUID] --nvidia-smi ABSOLUTE_PATH".into());
    }
    let mut exe = None;
    let mut primary = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--nvidia-smi") if exe.is_none() => {
                exe = Some(PathBuf::from(args.next().ok_or("missing nvidia-smi path")?));
            }
            Some("--primary") if primary.is_none() => {
                let uuid = args.next().ok_or("missing UUID")?.into_string().map_err(|_| "invalid UUID")?;
                if !valid_uuid(&uuid) { return Err("invalid physical GPU UUID".into()); }
                primary = Some(uuid);
            }
            _ => return Err("unknown or duplicate option".into()),
        }
    }
    let exe = exe.ok_or("missing nvidia-smi path")?;
    if !exe.is_absolute() { return Err("absolute nvidia-smi path required".into()); }
    let cards = inventory(&exe).map_err(|e| e.to_string())?;
    let chosen = select_nvidia(&cards, primary.as_deref()).map_err(|_| "GPU missing or ambiguous")?;
    if !valid_uuid(&chosen.gpu.uuid) { return Err("invalid observed GPU UUID".into()); }
    let engine = match chosen.engine {
        Some(Engine::Cuda12) => "cuda12",
        Some(Engine::Cuda13) => "cuda13",
        None => return Err("unsupported GPU".into()),
    };
    println!("{}\t{}\t{}\t{}", chosen.gpu.index, chosen.gpu.uuid, engine, chosen.gpu.vram_mib);
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
    }
}
