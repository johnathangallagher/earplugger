#![windows_subsystem = "windows"]

#[allow(dead_code)]
#[path = "../voicemeeter.rs"]
mod voicemeeter;

use std::env;
use std::time::Duration;

const DEFAULT_DELAY_MS: u64 = 150;
const DEFAULT_CYCLES: u32 = 4;
const DEFAULT_CYCLE_DELAY_MS: u64 = 2000;

struct RestartArgs {
    delay_ms: u64,
    cycles: u32,
    cycle_delay_ms: u64,
}

fn parse_restart_args(args: &[String]) -> Result<RestartArgs, ()> {
    let mut delay_ms = DEFAULT_DELAY_MS;
    let mut cycles = DEFAULT_CYCLES;
    let mut cycle_delay_ms = DEFAULT_CYCLE_DELAY_MS;

    let mut i = usize::from(args.first().map(String::as_str) == Some("restart"));

    while i < args.len() {
        let arg = &args[i];
        if arg == "--silent" {
            i += 1;
        } else if arg == "--delay-ms" {
            let val = args.get(i + 1).ok_or(())?.parse::<u64>().map_err(|_| ())?;
            if val > 30000 {
                return Err(());
            }
            delay_ms = val;
            i += 2;
        } else if let Some(val_str) = arg.strip_prefix("--delay-ms=") {
            let val = val_str.parse::<u64>().map_err(|_| ())?;
            if val > 30000 {
                return Err(());
            }
            delay_ms = val;
            i += 1;
        } else if arg == "--cycles" || arg == "--retries" {
            let val = args.get(i + 1).ok_or(())?.parse::<u32>().map_err(|_| ())?;
            if val == 0 || val > 10 {
                return Err(());
            }
            cycles = val;
            i += 2;
        } else if let Some(val_str) = arg
            .strip_prefix("--cycles=")
            .or_else(|| arg.strip_prefix("--retries="))
        {
            let val = val_str.parse::<u32>().map_err(|_| ())?;
            if val == 0 || val > 10 {
                return Err(());
            }
            cycles = val;
            i += 1;
        } else if arg == "--cycle-delay-ms" || arg == "--retry-delay-ms" {
            let val = args.get(i + 1).ok_or(())?.parse::<u64>().map_err(|_| ())?;
            if val > 10000 {
                return Err(());
            }
            cycle_delay_ms = val;
            i += 2;
        } else if let Some(val_str) = arg
            .strip_prefix("--cycle-delay-ms=")
            .or_else(|| arg.strip_prefix("--retry-delay-ms="))
        {
            let val = val_str.parse::<u64>().map_err(|_| ())?;
            if val > 10000 {
                return Err(());
            }
            cycle_delay_ms = val;
            i += 1;
        } else {
            return Err(());
        }
    }

    Ok(RestartArgs {
        delay_ms,
        cycles,
        cycle_delay_ms,
    })
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Ok(opts) = parse_restart_args(&args) else {
        std::process::exit(1);
    };

    if !voicemeeter::is_voicemeeter_running() {
        return;
    }

    if opts.delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(opts.delay_ms));
    }

    if let Err(e) = voicemeeter::restart_audio_engine(0, opts.cycles, opts.cycle_delay_ms, true) {
        if e.contains("not running") {
            return;
        }
        std::process::exit(1);
    }
}
