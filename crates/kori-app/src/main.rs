#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kori_core::AppState;
use kori_shell::desktop_icons::restore_desktop_icons_global;
use kori_shell::explorer_menu::{normalize_collected_path, send_collect_to_running_instance};
use kori_shell::window_manager::restore_minimized_windows_global;
use kori_shell::WM_APP_TOGGLE_PANEL;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;

fn run_guardian(show_first: bool, early_boot: bool) {
    unsafe {
        let mutex_name = w!("Local\\KoriGuardianSingleInstance");
        let _mutex = CreateMutexW(None, false, mutex_name);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if show_first {
                if let Ok(existing) = FindWindowW(w!("KoriDesktopWindow"), None) {
                    if !existing.0.is_null() {
                        let _ = PostMessageW(existing, WM_APP_TOGGLE_PANEL, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return;
        }
    }

    let Ok(exe) = std::env::current_exe() else {
        return;
    };

    let mut first = true;
    let mut rapid_window_start = Instant::now();
    let mut rapid_restarts = 0u32;

    loop {
        let mut cmd = Command::new(&exe);
        let flags = if early_boot && first {
            CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS
        } else {
            CREATE_NO_WINDOW
        };
        cmd.creation_flags(flags);
        if !(first && show_first) {
            cmd.arg("--background");
        }
        if early_boot && first {
            cmd.arg("--early-boot");
        }
        cmd.arg("--managed");
        first = false;

        match cmd.status() {
            Ok(status) if status.success() => {
                // Clean exit requested by the user (e.g. tray Exit): stop guarding cleanly.
                break;
            }
            Ok(_) | Err(_) => {
                restore_desktop_icons_global();
                restore_minimized_windows_global();

                if rapid_window_start.elapsed() > Duration::from_secs(30) {
                    rapid_window_start = Instant::now();
                    rapid_restarts = 0;
                }
                rapid_restarts += 1;
                let delay = if rapid_restarts >= 5 {
                    Duration::from_secs(10)
                } else {
                    Duration::from_millis(1500)
                };
                std::thread::sleep(delay);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--collect") {
        if let Some(raw) = args.get(pos + 1) {
            if let Some(path) = normalize_collected_path(raw) {
                if path.exists() && !send_collect_to_running_instance(&path) {
                    let state_path = AppState::default_config_path();
                    let mut st = AppState::load(&state_path);
                    if st.add_extra_path(&path) {
                        let _ = st.save(&state_path);
                    }
                }
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--guardian") {
        let show_first = args.iter().any(|a| a == "--show-first");
        let early_boot = args.iter().any(|a| a == "--early-boot");
        run_guardian(show_first, early_boot);
        return;
    }

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_desktop_icons_global();
        restore_minimized_windows_global();
        prev_hook(info);
    }));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = OleInitialize(None);

        let mutex_name = w!("Local\\KoriDesktopSingleInstance");
        let _mutex = CreateMutexW(None, false, mutex_name);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(w!("KoriDesktopWindow"), None) {
                if !existing.0.is_null() {
                    let _ = PostMessageW(existing, WM_APP_TOGGLE_PANEL, WPARAM(0), LPARAM(0));
                }
            }
            OleUninitialize();
            return;
        }
    }

    let start_hidden = args.iter().any(|a| a == "--background");
    let res = kori_ui::run_app(start_hidden);
    restore_desktop_icons_global();
    restore_minimized_windows_global();

    unsafe {
        OleUninitialize();
    }

    if let Err(err) = res {
        eprintln!("Kori failed to start: {err}");
    }
}
