//! Diagnostic CLI; intentionally not a replacement for the existing sync CLI.
use std::{env, path::PathBuf, process::ExitCode};
use sync_helper_control::{gpu::{select_nvidia, Engine}, probe::{inventory, valid_uuid}};

fn print_path(command: &str, path: PathBuf) -> Result<(), String> {
    use std::fmt::Write;
    let value = path.to_str().filter(|s| !s.is_empty()).ok_or("path is not UTF-8 or empty")?;
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value.bytes() { write!(&mut encoded, "{byte:02x}").expect("write to String"); }
    println!("{command}\n{encoded}");
    Ok(())
}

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
        Some("restrict-v1") => {
            let path = PathBuf::from(args.next().ok_or("missing path")?);
            if path.as_os_str().is_empty() || args.next().is_some() { return Err("invalid restrict-v1 arguments".into()); }
            println!("restrict-v1\n{}", u8::from(sync_helper_control::os::restrict(&path)));
            return Ok(());
        }
        Some("open-url-v1") => {
            let url = args.next().and_then(|arg| arg.into_string().ok()).ok_or("invalid URL")?;
            if args.next().is_some() { return Err("extra open-url-v1 argument".into()); }
            println!("open-url-v1\n{}", u8::from(sync_helper_control::os::open_url(&url)));
            return Ok(());
        }
        Some("proc-terminate-v1") => {
            let pid = args.next().and_then(|arg| arg.to_str().and_then(|s| s.parse::<u32>().ok()))
                .ok_or("invalid PID")?;
            let created = args.next().and_then(|arg| arg.to_str().and_then(|s| s.parse::<u64>().ok()))
                .ok_or("invalid creation time")?;
            if args.next().is_some() { return Err("extra proc-terminate-v1 argument".into()); }
            let ok = sync_helper_control::os::terminate_checked(pid, created);
            println!("proc-terminate-v1\n{}", u8::from(ok));
            return Ok(());
        }
        Some("proc-pairs-v1") => {
            if args.next().is_some() { return Err("proc-pairs-v1 takes no arguments".into()); }
            let pairs = sync_helper_control::os::proc_pairs().ok_or("process observation unavailable")?;
            println!("proc-pairs-v1");
            for (pid, parent) in pairs { println!("{pid}\t{parent}"); }
            return Ok(());
        }
        Some("proc-created-v1") => {
            let pid = args.next().and_then(|arg| arg.to_str().and_then(|s| s.parse::<u32>().ok()))
                .ok_or("invalid PID")?;
            if args.next().is_some() { return Err("extra proc-created-v1 argument".into()); }
            match sync_helper_control::os::proc_created(pid) {
                Some(value) => println!("proc-created-v1\n{value}"),
                None => println!("proc-created-v1\nunknown"),
            }
            return Ok(());
        }
        Some("installed-memory-v1") => {
            if args.next().is_some() { return Err("installed-memory-v1 takes no arguments".into()); }
            match sync_helper_control::os::installed_mem_gib() {
                Some(value) if value.is_finite() && value > 0.0 => println!("installed-memory-v1\n{value}"),
                _ => println!("installed-memory-v1\nunknown"),
            }
            return Ok(());
        }
        Some("home-v1") => {
            let home = PathBuf::from(args.next().ok_or("missing user home")?);
            if args.next().is_some() { return Err("extra home-v1 argument".into()); }
            let config = env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CONFIG_HOME" }).map(PathBuf::from);
            let path = sync_helper_control::os::default_home(cfg!(windows), Some(&home), config.as_deref())
                .ok_or("home unavailable")?;
            return print_path("home-v1", path);
        }
        Some("models-v1") => {
            let home = PathBuf::from(args.next().ok_or("missing user home")?);
            let sync_home = PathBuf::from(args.next().ok_or("missing sync home")?);
            if args.next().is_some() { return Err("extra models-v1 argument".into()); }
            let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from);
            let path = sync_helper_control::os::default_models(cfg!(windows), &sync_home, Some(&home), data.as_deref())
                .ok_or("models path unavailable")?;
            return print_path("models-v1", path);
        }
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
        return Err("usage: sync-native open-url-v1 URL | restrict-v1 PATH | proc-terminate-v1 PID CREATED | proc-pairs-v1 | proc-created-v1 PID | ports-v1 | memory-v1 | cpu-v1 | installed-memory-v1 | home-v1 USER_HOME | models-v1 USER_HOME SYNC_HOME | gpu [--primary UUID] --nvidia-smi ABSOLUTE_PATH".into());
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
