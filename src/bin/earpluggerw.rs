#![windows_subsystem = "windows"]

#[allow(dead_code)]
#[path = "../voicemeeter.rs"]
mod voicemeeter;

use std::env;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const DEFAULT_DELAY_MS: u64 = 150;
const DEFAULT_CYCLES: u32 = 4;
const DEFAULT_CYCLE_DELAY_MS: u64 = 3500;

const WM_DESTROY: u32 = 0x0002;
const WM_TIMER: u32 = 0x0113;
const WM_POWERBROADCAST: u32 = 0x0218;
const WM_DEVICECHANGE: u32 = 0x0219;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;

const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const DBT_DEVNODES_CHANGED: usize = 0x0007;
const WTS_CONSOLE_CONNECT: usize = 0x1;
const WTS_SESSION_UNLOCK: usize = 0x8;
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
const ERROR_ALREADY_EXISTS: u32 = 183;
const DEBOUNCE_TIMER_ID: usize = 1;
const DEBOUNCE_MS: u32 = 1500;

static RESTART_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    fn CreateMutexW(
        lp_mutex_attributes: *mut c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: *mut c_void,
        h_menu: *mut c_void,
        h_instance: *mut c_void,
        lp_param: *mut c_void,
    ) -> *mut c_void;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn GetMessageW(
        lp_msg: *mut Msg,
        hwnd: *mut c_void,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn PostQuitMessage(n_exit_code: i32);
    fn SetTimer(
        hwnd: *mut c_void,
        n_id_event: usize,
        u_elapse: u32,
        lp_timer_func: *const c_void,
    ) -> usize;
    fn KillTimer(hwnd: *mut c_void, u_id_event: usize) -> i32;
}

#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hwnd: *mut c_void, dw_flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: *mut c_void) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn trigger_debounced_restart(hwnd: *mut c_void, reason: &str) {
    voicemeeter::append_log(&format!("watch trigger: {}", reason));
    unsafe {
        SetTimer(hwnd, DEBOUNCE_TIMER_ID, DEBOUNCE_MS, std::ptr::null());
    }
}

unsafe extern "system" fn watch_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    match msg {
        WM_POWERBROADCAST => {
            if w_param == PBT_APMRESUMEAUTOMATIC || w_param == PBT_APMRESUMESUSPEND {
                trigger_debounced_restart(hwnd, "power_resume");
            }
            1
        }
        WM_WTSSESSION_CHANGE => {
            if w_param == WTS_SESSION_UNLOCK || w_param == WTS_CONSOLE_CONNECT {
                trigger_debounced_restart(hwnd, "session_unlock");
            }
            0
        }
        WM_DEVICECHANGE => {
            if w_param == DBT_DEVNODES_CHANGED {
                trigger_debounced_restart(hwnd, "device_change");
            }
            1
        }
        WM_TIMER if w_param == DEBOUNCE_TIMER_ID => {
            unsafe {
                KillTimer(hwnd, DEBOUNCE_TIMER_ID);
            }
            if RESTART_IN_FLIGHT
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                std::thread::spawn(|| {
                    if voicemeeter::is_voicemeeter_running() {
                        let _ = voicemeeter::restart_audio_engine(0, 3, 2500, true);
                    }
                    RESTART_IN_FLIGHT.store(false, Ordering::SeqCst);
                });
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                WTSUnRegisterSessionNotification(hwnd);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn run_watch_daemon() {
    let mutex_name = to_wide("Local\\EarpluggerWatchDaemon");
    unsafe {
        let mutex = CreateMutexW(std::ptr::null_mut(), 0, mutex_name.as_ptr());
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let h_instance = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide("EarpluggerWatchWindow");
        let wc = WndClassW {
            style: 0,
            lpfn_wnd_proc: watch_wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }

        // Top-level hidden window (not HWND_MESSAGE) so Windows delivers WM_POWERBROADCAST and WM_DEVICECHANGE.
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            h_instance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        voicemeeter::append_log("watch daemon started");

        let mut msg = Msg {
            hwnd: std::ptr::null_mut(),
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
        };
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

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
    if args.iter().any(|a| a == "--watch" || a == "watch") {
        run_watch_daemon();
        return;
    }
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
