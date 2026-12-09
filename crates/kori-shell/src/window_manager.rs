use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow,
    GetTopWindow, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindowAsync, ASFW_ANY, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, GW_OWNER, HWND_BOTTOM,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SC_MAXIMIZE, SC_MINIMIZE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WM_SYSCOMMAND,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MINIMIZEBOX,
};

static RESTORE_GEN: AtomicU64 = AtomicU64::new(1);
static STAGE_HWND: AtomicIsize = AtomicIsize::new(0);

/// Registers `KoriDesktopStage` so window management always keeps it pinned strictly at `HWND_BOTTOM`.
pub fn register_stage_hwnd(hwnd: HWND) {
    STAGE_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
}

/// Ensures `KoriDesktopStage` stays below every normal application window.
pub fn sink_stage_to_bottom() {
    let raw = STAGE_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let stage = HWND(raw as _);
    unsafe {
        if IsWindow(stage).as_bool() && IsWindowVisible(stage).as_bool() {
            let _ = SetWindowPos(
                stage,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

/// Allows an external process about to be launched from Kori to take foreground focus cleanly.
pub fn allow_external_foreground() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[derive(Debug, Clone, Copy)]
struct SavedWindow {
    hwnd: isize,
    was_maximized: bool,
    was_topmost: bool,
    use_syscommand: bool,
}

#[derive(Debug, Default)]
struct WindowSnapshot {
    saved: Vec<SavedWindow>,
    prev_foreground: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreMode {
    /// User closed/dismissed Kori without launching anything: restore windows and return focus.
    Dismissed,
    /// User opened an item or started a drag: restore windows gently without stealing focus from the launched app.
    ForLaunch,
}

static SNAPSHOT: Mutex<WindowSnapshot> = Mutex::new(WindowSnapshot {
    saved: Vec::new(),
    prev_foreground: 0,
});

struct MinimizeCtx {
    self_pid: u32,
    excludes: Vec<isize>,
    saved: Vec<SavedWindow>,
}

const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TaskListThumbnailWnd",
    "Windows.UI.Core.CoreWindow",
    "ForegroundStaging",
    "MultitaskingViewFrame",
    "TopLevelWindowForOverflowXamlIsland",
    "Xaml_WindowedPopupClass",
    "Shell_InputSwitchTopLevelWindow",
    "EdgeUiInputTopWndClass",
    "OperationStatusWindow",
    "ToastNotification",
    "Windows.UI.Input.InputSite.WindowClass",
    "KoriDesktopWindow",
    "KoriDesktopStage",
];

const SYSTEM_FORCE_MINIMIZE_CLASSES: &[&str] = &[
    "ApplicationFrameWindow",
    "CabinetWClass",
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "TaskManagerWindow",
    "MMCMainFrame",
];

const SYSTEM_OVERLAY_PROCESSES: &[&str] = &[
    "applicationframehost.exe",
    "systemsettings.exe",
    "taskmgr.exe",
    "mmc.exe",
    "windowsterminal.exe",
    "regedit.exe",
    "control.exe",
    "explorer.exe",
];

const IGNORED_PROCESSES: &[&str] = &[
    "wallpaper32.exe",
    "wallpaper64.exe",
    "webwallpaper32.exe",
    "ui32.exe",
    "wallpaperservice32.exe",
    "lively.exe",
    "livelywpf.exe",
    "rainmeter.exe",
    "translucenttb.exe",
    "dwm.exe",
    "kori.exe",
];

const BROWSER_PROCESSES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "360chrome.exe",
    "qqbrowser.exe",
    "quark.exe",
];

/// Minimizes other normal user windows cleanly while keeping live wallpapers, Kori windows,
/// desktop shell hosts, and background utilities untouched.
pub fn minimize_other_windows(exclude_hwnds: &[HWND]) -> usize {
    let my_gen = RESTORE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let Ok(mut snap) = SNAPSHOT.lock() else {
        return 0;
    };
    let is_initial = snap.saved.is_empty();
    let prev_fg = if is_initial {
        unsafe { GetForegroundWindow().0 as isize }
    } else {
        snap.prev_foreground
    };

    let excludes: Vec<isize> = exclude_hwnds
        .iter()
        .map(|h| h.0 as isize)
        .filter(|&v| v != 0)
        .collect();

    let mut ctx = MinimizeCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        excludes: excludes.clone(),
        saved: Vec::with_capacity(24),
    };

    unsafe {
        let _ = EnumWindows(Some(enum_minimize_proc), LPARAM(&mut ctx as *mut _ as isize));
    }

    for sw in &ctx.saved {
        let hwnd = HWND(sw.hwnd as _);
        unsafe {
            if sw.was_topmost {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            let _ = ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
            if sw.use_syscommand {
                let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
            }
        }
    }

    let count = ctx.saved.len();
    for sw in &ctx.saved {
        if !snap.saved.iter().any(|s| s.hwnd == sw.hwnd) {
            snap.saved.push(*sw);
        }
    }
    if count > 0 && is_initial {
        snap.prev_foreground = prev_fg;
    }

    let verify_targets = ctx.saved;
    drop(snap);

    // Verification sweep for Chromium / Playwright / Electron windows that defer or ignore
    // the initial async minimize, or whose sub-windows surface right as Kori opens.
    if !verify_targets.is_empty() {
        std::thread::Builder::new()
            .name("kori-win-min-verify".into())
            .spawn(move || {
                for delay_ms in [70u64, 180u64] {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    if RESTORE_GEN.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    unsafe {
                        for sw in &verify_targets {
                            let hwnd = HWND(sw.hwnd as _);
                            if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                                continue;
                            }
                            if !IsIconic(hwnd).as_bool() {
                                if sw.was_topmost {
                                    let _ = SetWindowPos(
                                        hwnd,
                                        HWND_NOTOPMOST,
                                        0,
                                        0,
                                        0,
                                        0,
                                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                                    );
                                }
                                let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
                                let _ = PostMessageW(
                                    hwnd,
                                    WM_SYSCOMMAND,
                                    WPARAM(SC_MINIMIZE as usize),
                                    LPARAM(0),
                                );
                            }
                        }
                        sink_stage_to_bottom();
                    }
                }
            })
            .ok();
    }

    sink_stage_to_bottom();
    count
}

/// Restores all windows previously minimized by Kori in bottom-to-top Z-order.
pub fn restore_minimized_windows(mode: RestoreMode) -> usize {
    let my_gen = RESTORE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let (saved, prev_fg) = {
        let Ok(mut snap) = SNAPSHOT.lock() else {
            return 0;
        };
        let saved = std::mem::take(&mut snap.saved);
        let prev = std::mem::take(&mut snap.prev_foreground);
        (saved, prev)
    };

    if saved.is_empty() {
        return 0;
    }

    let count = saved.len();
    if mode == RestoreMode::ForLaunch {
        std::thread::Builder::new()
            .name("kori-win-restore".into())
            .spawn(move || {
                restore_for_launch_async(saved, my_gen);
            })
            .ok();
        return count;
    }

    let mut restored = 0usize;
    unsafe {
        let cur_fg = GetForegroundWindow();
        let preserve_cur_fg =
            !cur_fg.0.is_null() && IsWindow(cur_fg).as_bool() && !is_shell_or_kori(cur_fg);
        let anchor = if preserve_cur_fg { Some(cur_fg) } else { None };

        for sw in saved.iter().rev() {
            let hwnd = HWND(sw.hwnd as _);
            if !IsWindow(hwnd).as_bool() {
                continue;
            }
            if IsIconic(hwnd).as_bool() {
                if preserve_cur_fg {
                    let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                    if sw.was_maximized {
                        let _ = PostMessageW(
                            hwnd,
                            WM_SYSCOMMAND,
                            WPARAM(SC_MAXIMIZE as usize),
                            LPARAM(0),
                        );
                    }
                    if sw.was_topmost {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    } else if let Some(a) = anchor {
                        if hwnd != a {
                            let _ = SetWindowPos(
                                hwnd,
                                a,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                } else {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                    if sw.was_topmost {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
                restored += 1;
            }
        }
        if let Some(a) = anchor {
            let _ = SetWindowPos(
                a,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        } else if prev_fg != 0 {
            let fg = HWND(prev_fg as _);
            if IsWindow(fg).as_bool() && !IsIconic(fg).as_bool() {
                let _ = SetForegroundWindow(fg);
            }
        }
    }
    sink_stage_to_bottom();
    restored
}

unsafe fn resolve_launch_anchor(saved: &[SavedWindow]) -> Option<HWND> {
    let cur_fg = GetForegroundWindow();
    if !cur_fg.0.is_null()
        && IsWindow(cur_fg).as_bool()
        && !IsIconic(cur_fg).as_bool()
        && !is_shell_or_kori(cur_fg)
        && !saved.iter().any(|s| s.hwnd == cur_fg.0 as isize)
    {
        return Some(cur_fg);
    }
    find_top_non_saved_window(saved)
}

unsafe fn apply_saved_behind_anchor(saved: &[SavedWindow], anchor: Option<HWND>) {
    // Only reorder saved windows behind a real foreground anchor; never push normal user apps
    // to HWND_BOTTOM because that places them underneath KoriDesktopStage!
    if let Some(a) = anchor {
        if IsWindow(a).as_bool() {
            for sw in saved.iter().rev() {
                let hwnd = HWND(sw.hwnd as _);
                if !IsWindow(hwnd).as_bool() || hwnd == a {
                    continue;
                }
                let _ = SetWindowPos(
                    hwnd,
                    a,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            let _ = SetWindowPos(
                a,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = BringWindowToTop(a);
        }
    }
    sink_stage_to_bottom();
}

fn restore_for_launch_async(saved: Vec<SavedWindow>, my_gen: u64) {
    // Wait up to 600ms for a newly launched window to appear & claim foreground so
    // previously minimized apps (e.g. Electron/Antigravity) restore strictly underneath it.
    let mut anchor = None;
    for _ in 0..20 {
        if RESTORE_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        anchor = unsafe { resolve_launch_anchor(&saved) };
        if anchor.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    if RESTORE_GEN.load(Ordering::SeqCst) != my_gen {
        return;
    }

    unsafe {
        for sw in saved.iter().rev() {
            let hwnd = HWND(sw.hwnd as _);
            if !IsWindow(hwnd).as_bool() {
                continue;
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                if sw.was_maximized {
                    let _ = PostMessageW(
                        hwnd,
                        WM_SYSCOMMAND,
                        WPARAM(SC_MAXIMIZE as usize),
                        LPARAM(0),
                    );
                }
                if sw.was_topmost {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        apply_saved_behind_anchor(&saved, anchor);
    }

    // Two settling passes after Electron/Chromium async SW_SHOWNOACTIVATE completes.
    for delay_ms in [60u64, 160u64] {
        std::thread::sleep(Duration::from_millis(delay_ms));
        if RESTORE_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        unsafe {
            let latest_anchor = resolve_launch_anchor(&saved).or(anchor);
            apply_saved_behind_anchor(&saved, latest_anchor);
        }
    }
}

unsafe fn find_top_non_saved_window(saved: &[SavedWindow]) -> Option<HWND> {
    let mut cur = GetTopWindow(HWND::default()).ok()?;
    for _ in 0..256 {
        if cur.0.is_null() {
            break;
        }
        if IsWindowVisible(cur).as_bool()
            && !IsIconic(cur).as_bool()
            && !is_shell_or_kori(cur)
            && !saved.iter().any(|s| s.hwnd == cur.0 as isize)
        {
            let ex = GetWindowLongW(cur, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOPMOST.0) == 0 && (ex & WS_EX_TOOLWINDOW.0) == 0 {
                let mut rc = RECT::default();
                if GetWindowRect(cur, &mut rc).is_ok()
                    && rc.right - rc.left > 0
                    && rc.bottom - rc.top > 0
                {
                    return Some(cur);
                }
            }
        }
        cur = match GetWindow(cur, GW_HWNDNEXT) {
            Ok(next) => next,
            Err(_) => break,
        };
    }
    None
}

unsafe fn is_shell_or_kori(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return true;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == GetCurrentProcessId() {
        return true;
    }
    let mut class_buf = [0u16; 96];
    let len = GetClassNameW(hwnd, &mut class_buf);
    if len > 0 {
        let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
        const SHELL_OR_KORI_CLASSES: &[&str] = &[
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "KoriDesktopWindow",
            "KoriDesktopStage",
        ];
        if SHELL_OR_KORI_CLASSES
            .iter()
            .any(|&c| c.eq_ignore_ascii_case(&cls))
        {
            return true;
        }
    }
    false
}

/// Global safe restoration hook called on exit or panic.
pub fn restore_minimized_windows_global() {
    let _ = restore_minimized_windows(RestoreMode::Dismissed);
}

struct SnapshotCtx {
    self_pid: u32,
    hwnds: HashSet<isize>,
}

unsafe extern "system" fn enum_snapshot_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut SnapshotCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.self_pid {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return BOOL(1);
    }
    if is_shell_or_kori(hwnd) {
        return BOOL(1);
    }
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_ok()
        && rc.right - rc.left >= 120
        && rc.bottom - rc.top >= 80
    {
        ctx.hwnds.insert(hwnd.0 as isize);
    }
    BOOL(1)
}

/// Captures currently visible, non-cloaked external top-level windows before launching an app.
pub fn snapshot_visible_windows() -> HashSet<isize> {
    let mut ctx = SnapshotCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        hwnds: HashSet::with_capacity(32),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_snapshot_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.hwnds
}

/// Waits briefly in a background thread until a launched app opens a visible window or takes
/// foreground focus, then posts `WM_APP_LAUNCH_READY` back to Kori so the panel closes seamlessly.
pub fn wait_for_launched_window(
    kori_hwnd: isize,
    stage_hwnd: isize,
    before: HashSet<isize>,
    launch_gen: usize,
) {
    std::thread::Builder::new()
        .name("kori-launch-handoff".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            let deadline = Instant::now() + Duration::from_millis(1800);
            let mut appeared: isize = 0;
            while Instant::now() < deadline {
                unsafe {
                    let fg = GetForegroundWindow();
                    let fg_raw = fg.0 as isize;
                    if !fg.0.is_null()
                        && fg_raw != kori_hwnd
                        && fg_raw != stage_hwnd
                        && IsWindow(fg).as_bool()
                        && IsWindowVisible(fg).as_bool()
                        && !IsIconic(fg).as_bool()
                        && !is_shell_or_kori(fg)
                    {
                        appeared = 1;
                        break;
                    }
                    let current = snapshot_visible_windows();
                    if current
                        .iter()
                        .any(|&h| h != kori_hwnd && h != stage_hwnd && !before.contains(&h))
                    {
                        appeared = 1;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(kori_hwnd as _),
                    crate::WM_APP_LAUNCH_READY,
                    WPARAM(launch_gen),
                    LPARAM(appeared),
                );
            }
        })
        .ok();
}

unsafe extern "system" fn enum_minimize_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut MinimizeCtx);
    let raw = hwnd.0 as isize;
    if ctx.excludes.contains(&raw) {
        return BOOL(1);
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.self_pid {
        return BOOL(1);
    }

    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 96];
    let len = GetClassNameW(hwnd, &mut class_buf);
    let cls = if len > 0 {
        String::from_utf16_lossy(&class_buf[..len as usize])
    } else {
        String::new()
    };
    if !cls.is_empty() && IGNORED_CLASSES.iter().any(|&c| c.eq_ignore_ascii_case(&cls)) {
        return BOOL(1);
    }

    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let has_min_box = (style & WS_MINIMIZEBOX.0) != 0;
    if cls == "#32770" && !has_min_box {
        return BOOL(1);
    }

    let proc_name = process_exe_name(pid);
    if let Some(ref exe) = proc_name {
        if IGNORED_PROCESSES.iter().any(|&p| p.eq_ignore_ascii_case(exe)) {
            return BOOL(1);
        }
    }

    let is_sys_class = !cls.is_empty()
        && SYSTEM_FORCE_MINIMIZE_CLASSES
            .iter()
            .any(|&c| c.eq_ignore_ascii_case(&cls));
    let is_sys_proc = proc_name
        .as_deref()
        .is_some_and(|exe| SYSTEM_OVERLAY_PROCESSES.iter().any(|&p| p.eq_ignore_ascii_case(exe)));
    let is_browser = proc_name
        .as_deref()
        .is_some_and(|exe| BROWSER_PROCESSES.iter().any(|&p| p.eq_ignore_ascii_case(exe)))
        || cls.eq_ignore_ascii_case("Chrome_WidgetWin_1");

    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err()
        || rc.right - rc.left <= 0
        || rc.bottom - rc.top <= 0
    {
        return BOOL(1);
    }
    let w_px = rc.right - rc.left;
    let h_px = rc.bottom - rc.top;

    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let is_topmost = (ex & WS_EX_TOPMOST.0) != 0;
    let is_substantial_browser = is_browser && w_px >= 100 && h_px >= 60;

    if is_topmost && !(is_sys_class && has_min_box) && !is_substantial_browser {
        return BOOL(1);
    }
    let is_appwindow = (ex & WS_EX_APPWINDOW.0) != 0;
    if !is_appwindow
        && !is_sys_class
        && !is_substantial_browser
        && ((ex & WS_EX_TOOLWINDOW.0) != 0 || (ex & WS_EX_NOACTIVATE.0) != 0)
    {
        return BOOL(1);
    }
    if is_substantial_browser && (ex & WS_EX_NOACTIVATE.0) != 0 && (w_px < 260 || h_px < 160) {
        return BOOL(1);
    }

    if !is_appwindow && !is_sys_class && !is_substantial_browser && cls != "#32770" {
        if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
            if !owner.0.is_null() {
                return BOOL(1);
            }
        }
    }

    ctx.saved.push(SavedWindow {
        hwnd: raw,
        was_maximized: IsZoomed(hwnd).as_bool(),
        was_topmost: is_topmost,
        use_syscommand: is_sys_class || is_sys_proc,
    });
    BOOL(1)
}

unsafe fn process_exe_name(pid: u32) -> Option<String> {
    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        proc_handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(proc_handle);
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    let exe_name = full.rsplit('\\').next().unwrap_or(&full);
    Some(exe_name.to_string())
}
