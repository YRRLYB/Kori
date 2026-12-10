use crate::desktop_icons::is_desktop_icons_hidden;
use crate::{WM_APP_DESKTOP_RCLICK, WM_APP_GAME_HIDE, WM_APP_HOTCORNER, WM_APP_TOGGLE_PANEL};
use kori_core::HotCorner;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_SHIFT, VK_SPACE,
    VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetAncestor, GetClassNameW, GetClipCursor, GetCursorInfo, GetCursorPos,
    GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, IsZoomed, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    WindowFromPoint, CURSORINFO, CURSOR_SHOWING, GA_PARENT, GA_ROOT, GA_ROOTOWNER, GWL_STYLE,
    HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_CAPTION,
    WS_POPUP,
};

static GAME_SUPPRESSED_GLOBAL: AtomicBool = AtomicBool::new(false);
static STAGE_ICON_RECTS: OnceLock<Mutex<Vec<RECT>>> = OnceLock::new();

pub fn set_stage_icon_screen_rects(rects: Vec<RECT>) {
    let lock = STAGE_ICON_RECTS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = lock.lock() {
        *guard = rects;
    }
}

fn point_hits_stage_icon(pt: POINT) -> bool {
    let Some(lock) = STAGE_ICON_RECTS.get() else {
        return false;
    };
    let Ok(guard) = lock.try_lock() else {
        return false;
    };
    guard
        .iter()
        .any(|r| pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom)
}

/// Zero-hook lightweight hot-corner & game-state watcher: polls cursor every 40ms with strict
/// multi-layer game/fullscreen suppression, 4x4px corner target, 180ms dwell confirmation,
/// automatic closing of an open Kori panel when a game is active, and 1.5s Alt+Tab cooldown.
pub struct HotCornerWatcher {
    stop: Arc<AtomicBool>,
    corner: Arc<AtomicU8>,
    paused: Arc<AtomicBool>,
    auto_suppressed: Arc<AtomicBool>,
}

impl HotCornerWatcher {
    pub fn start(target_hwnd: isize, initial_corner: HotCorner) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let corner = Arc::new(AtomicU8::new(initial_corner.as_u8()));
        let paused = Arc::new(AtomicBool::new(false));
        let auto_suppressed = Arc::new(AtomicBool::new(false));

        let s = stop.clone();
        let c = corner.clone();
        let p = paused.clone();
        let a = auto_suppressed.clone();

        std::thread::Builder::new()
            .name("kori-hotcorner".into())
            .spawn(move || {
                let mut enter_time: Option<Instant> = None;
                let mut armed = true;
                let mut last_bg_check = Instant::now() - Duration::from_secs(1);
                let mut last_game_seen: Option<Instant> = None;
                let mut last_game_state = false;

                while !s.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(40));

                    let now = Instant::now();
                    let mut pt = POINT::default();
                    let have_pt = unsafe { GetCursorPos(&mut pt).is_ok() };

                    if now.duration_since(last_bg_check) >= Duration::from_millis(200) {
                        last_bg_check = now;
                        let mon_rect = if have_pt {
                            unsafe {
                                let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                                let mut mi = MONITORINFO {
                                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                    ..Default::default()
                                };
                                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                                    Some(mi.rcMonitor)
                                } else {
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        if let Some(m) = mon_rect {
                            last_game_state = unsafe { is_game_or_fullscreen_active(m) };
                        } else {
                            last_game_state = false;
                        }
                        if last_game_state {
                            last_game_seen = Some(now);
                            unsafe {
                                let th = HWND(target_hwnd as _);
                                if !th.0.is_null() && IsWindowVisible(th).as_bool() {
                                    let _ = PostMessageW(th, WM_APP_GAME_HIDE, WPARAM(0), LPARAM(0));
                                }
                            }
                        }
                    }

                    let cooldown_active = last_game_seen
                        .map(|t| now.duration_since(t) < Duration::from_millis(1500))
                        .unwrap_or(false);
                    let suppressed = last_game_state || cooldown_active;
                    a.store(suppressed, Ordering::Relaxed);
                    GAME_SUPPRESSED_GLOBAL.store(suppressed, Ordering::Relaxed);

                    let mode = HotCorner::from_u8(c.load(Ordering::Relaxed));
                    if mode == HotCorner::Off || p.load(Ordering::Relaxed) {
                        enter_time = None;
                        armed = true;
                        continue;
                    }

                    if suppressed {
                        enter_time = None;
                        armed = false;
                        continue;
                    }

                    unsafe {
                        if any_active_game_or_mouse_input() || !have_pt {
                            enter_time = None;
                            continue;
                        }

                        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                            continue;
                        }
                        let m = mi.rcMonitor;

                        let (cx, cy) = match mode {
                            HotCorner::TopLeft => (m.left, m.top),
                            HotCorner::TopRight => (m.right - 1, m.top),
                            HotCorner::Off => continue,
                        };

                        let dx = (pt.x - cx).abs();
                        let dy = (pt.y - cy).abs();
                        let in_hotzone = dx <= 4 && dy <= 4;
                        let far_away = dx > 64 || dy > 64;

                        if far_away {
                            armed = true;
                            enter_time = None;
                            continue;
                        }

                        if in_hotzone && armed {
                            if is_game_or_fullscreen_active(m) {
                                last_game_seen = Some(now);
                                last_game_state = true;
                                a.store(true, Ordering::Relaxed);
                                GAME_SUPPRESSED_GLOBAL.store(true, Ordering::Relaxed);
                                enter_time = None;
                                armed = false;
                                continue;
                            }
                            match enter_time {
                                None => enter_time = Some(now),
                                Some(t) if now.duration_since(t) >= Duration::from_millis(180) => {
                                    if is_game_or_fullscreen_active(m) {
                                        last_game_seen = Some(now);
                                        last_game_state = true;
                                        a.store(true, Ordering::Relaxed);
                                        GAME_SUPPRESSED_GLOBAL.store(true, Ordering::Relaxed);
                                        enter_time = None;
                                        armed = false;
                                        continue;
                                    }
                                    armed = false;
                                    enter_time = None;
                                    let _ = PostMessageW(
                                        HWND(target_hwnd as _),
                                        WM_APP_HOTCORNER,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                                _ => {}
                            }
                        } else if !in_hotzone {
                            enter_time = None;
                        }
                    }
                }
                GAME_SUPPRESSED_GLOBAL.store(false, Ordering::Relaxed);
            })
            .ok();

        Self {
            stop,
            corner,
            paused,
            auto_suppressed,
        }
    }

    pub fn set_corner(&self, corner: HotCorner) {
        self.corner.store(corner.as_u8(), Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn is_auto_game_suppressed(&self) -> bool {
        self.auto_suppressed.load(Ordering::Relaxed)
    }
}

impl Drop for HotCornerWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

unsafe fn window_class(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

pub fn is_fullscreen_app_active() -> bool {
    unsafe {
        SHQueryUserNotificationState()
            .map(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
            .unwrap_or(false)
    }
}

/// Returns true if a game or exclusive/borderless fullscreen app is currently
/// occupying the foreground on the monitor where the cursor resides.
pub fn is_game_or_fullscreen_foreground() -> bool {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        is_game_or_fullscreen_active(mi.rcMonitor)
    }
}

#[inline]
unsafe fn key_down(vk: i32) -> bool {
    (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
}

unsafe fn any_active_game_or_mouse_input() -> bool {
    const CHECK_KEYS: &[i32] = &[
        VK_LBUTTON.0 as i32,
        VK_RBUTTON.0 as i32,
        VK_MBUTTON.0 as i32,
        VK_XBUTTON1.0 as i32,
        VK_XBUTTON2.0 as i32,
        b'W' as i32,
        b'A' as i32,
        b'S' as i32,
        b'D' as i32,
        VK_SPACE.0 as i32,
        VK_SHIFT.0 as i32,
        VK_CONTROL.0 as i32,
        VK_MENU.0 as i32,
    ];
    CHECK_KEYS.iter().any(|&vk| key_down(vk))
}

unsafe fn process_exe_path_lower(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 320];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        windows::core::PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok || len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
}

/// Collects `exe_name` and up to 3 ancestor process exe names via ToolHelp snapshot without
/// needing `OpenProcess`, bypassing kernel anti-cheat handle stripping.
unsafe fn process_snapshot_chain(pid: u32) -> (Option<String>, Vec<String>) {
    if pid == 0 {
        return (None, Vec::new());
    }
    let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
        return (None, Vec::new());
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut rows: Vec<(u32, u32, String)> = Vec::with_capacity(256);
    if Process32FirstW(snap, &mut entry).is_ok() {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            if end > 0 {
                rows.push((
                    entry.th32ProcessID,
                    entry.th32ParentProcessID,
                    String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase(),
                ));
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
    }
    let _ = CloseHandle(snap);

    let mut self_exe = None;
    let mut cur_parent = 0u32;
    for &(p, pp, ref name) in &rows {
        if p == pid {
            self_exe = Some(name.clone());
            cur_parent = pp;
            break;
        }
    }
    let mut parents = Vec::with_capacity(3);
    for _ in 0..3 {
        if cur_parent == 0 {
            break;
        }
        let Some(&(_, next_pp, ref name)) = rows.iter().find(|&&(p, _, _)| p == cur_parent) else {
            break;
        };
        if !parents.contains(name) {
            parents.push(name.clone());
        }
        if next_pp == cur_parent {
            break;
        }
        cur_parent = next_pp;
    }
    (self_exe, parents)
}

pub(crate) fn is_spawned_by_game_launcher(exe_name: &str, parents: &[String]) -> bool {
    const GAME_LAUNCHERS: &[&str] = &[
        "steam.exe",
        "wegame.exe",
        "epicgameslauncher.exe",
        "eadesktop.exe",
        "riotclientservices.exe",
        "battle.net.exe",
        "hoyoplay.exe",
        "kr_launcher.exe",
        "plain craft launcher 2.exe",
        "hmcl.exe",
        "lunar client.exe",
        "perfectworldarena.exe",
        "arena.exe",
        "mumuplayer.exe",
        "mumunxmain.exe",
        "appmarket.exe",
        "gameloop.exe",
        "tgp_daemon.exe",
    ];
    const NON_GAME_CHILDREN: &[&str] = &[
        "steam.exe",
        "steamwebhelper.exe",
        "steamservice.exe",
        "epicgameslauncher.exe",
        "epicwebhelper.exe",
        "wegame.exe",
        "tgp_browser.exe",
        "eadesktop.exe",
        "eabackgroundservice.exe",
        "riotclientservices.exe",
        "riotclientux.exe",
        "battle.net.exe",
        "agent.exe",
        "hoyoplay.exe",
        "kr_launcher.exe",
        "explorer.exe",
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "crashpad_handler.exe",
        "ue4prereqsetup_x64.exe",
        "vc_redist.x64.exe",
        "cmd.exe",
        "conhost.exe",
        "powershell.exe",
    ];
    if NON_GAME_CHILDREN.contains(&exe_name) {
        return false;
    }
    parents.iter().any(|p| GAME_LAUNCHERS.contains(&p.as_str()))
}

unsafe fn window_title_lower(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase()
    }
}

pub(crate) fn is_game_window_class(cls: &str) -> bool {
    const GAME_CLASSES: &[&str] = &[
        "UnrealWindow",
        "UnityWndClass",
        "SDL_app",
        "GLFW30",
        "GLFW",
        "WINDOWSCLIENT",
        "CryENGINE",
        "Valve001",
        "RiotWindowClass",
        "TankWindowClass",
        "LaunchUnrealUWindowsClient",
        "Direct3DWindowClass",
        "SDL_Window",
        "GHOST_WindowClass",
        "D3DProxyWindow",
        "LWJGL",
        "RGSS Player",
        "TGameWindow",
        "RenderWindow",
        "OpenGLWindow",
        "grcWindow",
        "Respawn001",
        "GxWindowClass",
        "CrossFire",
        "CoDBlackOps",
        "IW8",
        "IW9",
    ];
    GAME_CLASSES.iter().any(|&g| g.eq_ignore_ascii_case(cls))
}

pub(crate) fn is_borderless_fullscreen_window(
    covers_monitor: bool,
    is_zoomed: bool,
    style: u32,
) -> bool {
    covers_monitor
        && (!is_zoomed || (style & WS_CAPTION.0) == 0 || (style & WS_POPUP.0) != 0)
}

fn is_normal_desktop_app_exe(exe_name: &str) -> bool {
    const NORMAL_APPS: &[&str] = &[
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
        "antigravity.exe",
        "code.exe",
        "cursor.exe",
        "explorer.exe",
        "wechat.exe",
        "weixin.exe",
        "qq.exe",
        "ocs desktop.exe",
    ];
    NORMAL_APPS.contains(&exe_name)
}

pub(crate) fn is_game_process_path(
    full_or_exe_lower: &str,
    covers_monitor: bool,
    title_lower: &str,
) -> bool {
    const GAME_DIR_HINTS: &[&str] = &[
        r"\steamapps\common\",
        r"\steamlibrary\",
        r"\epic games\",
        r"\riot games\",
        r"\wegameapps\",
        r"\wegame\",
        r"\tencentgames\",
        r"\netease\",
        r"\kuro",
        r"\kuro games\",
        r"\wuthering waves",
        r"\overwatch",
        r"\roblox\",
        r"\mihoyo\",
        r"\hoyoverse\",
        r"\battlenet\",
        r"\battle.net\",
        r"\blizzard\",
        r"\ea games\",
        r"\ubisoft\",
        r"\rockstar games\",
        r"\gog galaxy\games\",
        r"\xboxgames\",
        r"\perfect world\",
        r"\mumu\",
        r"\gameloop\",
        r"\txgameassistant\",
        r"\games\",
        r"\game\",
    ];
    if GAME_DIR_HINTS.iter().any(|h| full_or_exe_lower.contains(h)) {
        return true;
    }
    let exe_name = full_or_exe_lower.rsplit('\\').next().unwrap_or(full_or_exe_lower);
    if exe_name.ends_with("-win64-shipping.exe") || exe_name.ends_with("-win32-shipping.exe") {
        return true;
    }
    if exe_name.starts_with("mumu")
        || exe_name.starts_with("androidemulator")
        || exe_name.starts_with("nemu")
    {
        return true;
    }
    const GAME_EXES: &[&str] = &[
        "client-win64-shipping.exe",
        "cs2.exe",
        "csgo.exe",
        "dota2.exe",
        "overwatch.exe",
        "vrchat.exe",
        "robloxplayerbeta.exe",
        "osu!.exe",
        "genshinimpact.exe",
        "yuanshen.exe",
        "starrail.exe",
        "zenlesszonezero.exe",
        "valorant-win64-shipping.exe",
        "league of legends.exe",
        "terratechwin64.exe",
        "mumuplayer.exe",
        "hd-player.exe",
        "dnplayer.exe",
        "ldplayer.exe",
        "bluestacks.exe",
        "nox.exe",
        "aow_exe.exe",
        "cod.exe",
        "cod22-cod.exe",
        "cod23-cod.exe",
        "modernwarfare.exe",
        "blackops6.exe",
        "scrapmechanic.exe",
        "tabletop simulator.exe",
        "djmax respect v.exe",
        "repo.exe",
        "peak.exe",
        "astralparty.exe",
        "jantama_mahjongsoul.exe",
        "drawandguess.exe",
        "draw & guess.exe",
        "meccha chameleon.exe",
        "minecraft.windows.exe",
        "tslgame.exe",
        "r5apex.exe",
        "eldenring.exe",
        "sekiro.exe",
        "cyberpunk2077.exe",
        "gta5.exe",
        "rdr2.exe",
        "narakabladepoint.exe",
        "crossfire.exe",
        "dnf.exe",
        "nikke.exe",
        "honkai3rd.exe",
        "bh3.exe",
        "p5x.exe",
        "pvzrh.exe",
        "plantsvszombies.exe",
        "lunar client.exe",
    ];
    if GAME_EXES.contains(&exe_name) {
        return true;
    }
    if matches!(exe_name, "javaw.exe" | "java.exe") {
        return covers_monitor
            || title_lower.contains("minecraft")
            || title_lower.contains("lunar client");
    }
    false
}

unsafe fn is_game_or_fullscreen_active(mon_rect: RECT) -> bool {
    // Early-out: when Kori itself or the Windows desktop shell is in the foreground,
    // never treat a hidden typing cursor (SPI_SETMOUSEVANISH) or shell clip as a game.
    let fg = GetForegroundWindow();
    if !fg.0.is_null() {
        let fg_cls = window_class(fg);
        if matches!(
            fg_cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "KoriDesktopWindow"
                | "KoriDesktopStage"
        ) {
            return false;
        }
    }

    // Layer 1: Exclusive Direct3D fullscreen (note: QUNS_BUSY occurs on normal Win11 desktop).
    if is_fullscreen_app_active() {
        return true;
    }

    // Layer 2: Hidden cursor (typical in FPS / TPS / 3D action games).
    // Only check when an external non-shell window is foreground.
    if !fg.0.is_null() {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_ok() && (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let exe = process_exe_path_lower(pid)
                .map(|p| p.rsplit('\\').next().unwrap_or(&p).to_string())
                .unwrap_or_default();
            if !is_normal_desktop_app_exe(&exe) {
                return true;
            }
        }
    }

    // Layer 3: Cursor confined strictly smaller than the active monitor.
    let mut clip = RECT::default();
    if GetClipCursor(&mut clip).is_ok() {
        let cw = clip.right - clip.left;
        let ch = clip.bottom - clip.top;
        let mw = mon_rect.right - mon_rect.left;
        let mh = mon_rect.bottom - mon_rect.top;
        if cw > 0 && ch > 0 && (cw + 4 < mw || ch + 4 < mh) {
            return true;
        }
    }

    // Layer 4: Foreground game engine class, borderless fullscreen, or game process path/name.
    if fg.0.is_null() {
        return false;
    }
    let cls = window_class(fg);
    if is_game_window_class(&cls) {
        return true;
    }
    let root_owner = GetAncestor(fg, GA_ROOTOWNER);
    if !root_owner.0.is_null() && root_owner != fg {
        let owner_cls = window_class(root_owner);
        if is_game_window_class(&owner_cls) {
            return true;
        }
    }

    let mut w_rc = RECT::default();
    let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let covers_monitor = GetWindowRect(fg, &mut w_rc).is_ok()
        && GetMonitorInfoW(fg_mon, &mut mi).as_bool()
        && w_rc.left <= mi.rcMonitor.left + 12
        && w_rc.top <= mi.rcMonitor.top + 12
        && w_rc.right >= mi.rcMonitor.right - 12
        && w_rc.bottom >= mi.rcMonitor.bottom - 12;

    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    let is_zoomed = IsZoomed(fg).as_bool();

    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    let title_lower = window_title_lower(fg);
    let full_path = process_exe_path_lower(pid);
    let (snap_exe, parents) = process_snapshot_chain(pid);
    let proc_id_opt = full_path.as_deref().or(snap_exe.as_deref());
    let exe_name = proc_id_opt
        .map(|p| p.rsplit('\\').next().unwrap_or(p))
        .unwrap_or("");

    // Normal desktop browsers/IDEs with a title bar (WS_CAPTION) are never games even if resized
    // close to monitor bounds without clicking Maximize; only true F11/borderless fullscreen counts.
    if is_normal_desktop_app_exe(exe_name) {
        if covers_monitor && (style & WS_CAPTION.0) == 0 {
            return true;
        }
        return false;
    }

    if is_borderless_fullscreen_window(covers_monitor, is_zoomed, style) {
        return true;
    }

    if let Some(proc_id) = proc_id_opt {
        if is_game_process_path(proc_id, covers_monitor, &title_lower) {
            return true;
        }
        if is_spawned_by_game_launcher(exe_name, &parents) {
            return true;
        }
    }

    false
}

static DBLCLK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static DBLCLK_LAST_MS: AtomicU64 = AtomicU64::new(0);
static DBLCLK_LAST_FIRE_MS: AtomicU64 = AtomicU64::new(0);
static DBLCLK_LAST_X: AtomicI32 = AtomicI32::new(i32::MIN);
static DBLCLK_LAST_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static RCLK_DOWN_VALID: AtomicBool = AtomicBool::new(false);
static RCLK_DOWN_X: AtomicI32 = AtomicI32::new(i32::MIN);
static RCLK_DOWN_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static HOOK_EPOCH: OnceLock<Instant> = OnceLock::new();

/// Zero-allocation low-level mouse hook that summons Kori when double-clicking
/// blank wallpaper/desktop space (never touching Kori's own stage icons or other windows).
pub struct DesktopDoubleClickHook {
    hhook: HHOOK,
}

impl DesktopDoubleClickHook {
    pub fn install(target_hwnd: isize) -> Option<Self> {
        DBLCLK_TARGET_HWND.store(target_hwnd, Ordering::Relaxed);
        DBLCLK_LAST_MS.store(0, Ordering::Relaxed);
        let _ = HOOK_EPOCH.get_or_init(Instant::now);
        let hhook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), None, 0).ok()? };
        Some(Self { hhook })
    }
}

impl Drop for DesktopDoubleClickHook {
    fn drop(&mut self) {
        DBLCLK_TARGET_HWND.store(0, Ordering::Relaxed);
        if !self.hhook.0.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.hhook);
            }
        }
    }
}

unsafe fn is_desktop_blank_at(pt: POINT) -> bool {
    if point_hits_stage_icon(pt) {
        return false;
    }
    let w = WindowFromPoint(pt);
    if w.0.is_null() {
        return false;
    }
    let cls = window_class(w);
    if cls == "KoriDesktopWindow" {
        return false;
    }
    if matches!(
        cls.as_str(),
        "KoriDesktopStage" | "Progman" | "WorkerW" | "SHELLDLL_DefView" | "WPWorker"
    ) {
        return true;
    }
    if cls == "SysListView32" {
        let parent = GetAncestor(w, GA_PARENT);
        if window_class(parent) == "SHELLDLL_DefView" {
            return true;
        }
    }
    let root = GetAncestor(w, GA_ROOT);
    matches!(window_class(root).as_str(), "Progman" | "WorkerW" | "WPWorker")
}

unsafe extern "system" fn mouse_ll_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_LBUTTONUP && lparam.0 != 0 {
        if GAME_SUPPRESSED_GLOBAL.load(Ordering::Relaxed) {
            DBLCLK_LAST_MS.store(0, Ordering::Relaxed);
            return CallNextHookEx(None, code, wparam, lparam);
        }
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let pt = info.pt;
        if is_desktop_blank_at(pt) {
            let now_ms = HOOK_EPOCH
                .get_or_init(Instant::now)
                .elapsed()
                .as_millis() as u64;
            let prev_ms = DBLCLK_LAST_MS.swap(now_ms, Ordering::Relaxed);
            let prev_x = DBLCLK_LAST_X.swap(pt.x, Ordering::Relaxed);
            let prev_y = DBLCLK_LAST_Y.swap(pt.y, Ordering::Relaxed);
            if prev_ms > 0
                && now_ms.saturating_sub(prev_ms) <= 480
                && (pt.x - prev_x).abs() <= 14
                && (pt.y - prev_y).abs() <= 14
            {
                DBLCLK_LAST_MS.store(0, Ordering::Relaxed);
                let prev_fire = DBLCLK_LAST_FIRE_MS.load(Ordering::Relaxed);
                if prev_fire > 0 && now_ms.saturating_sub(prev_fire) < 350 {
                    return CallNextHookEx(None, code, wparam, lparam);
                }
                DBLCLK_LAST_FIRE_MS.store(now_ms, Ordering::Relaxed);
                let target = DBLCLK_TARGET_HWND.load(Ordering::Relaxed);
                if target != 0 {
                    let th = HWND(target as _);
                    // Only summon via blank-desktop double-click when Kori is currently hidden.
                    if !IsWindowVisible(th).as_bool() {
                        let _ = PostMessageW(th, WM_APP_TOGGLE_PANEL, WPARAM(0), LPARAM(0));
                    }
                }
            }
        } else {
            DBLCLK_LAST_MS.store(0, Ordering::Relaxed);
        }
    } else if code >= 0 && wparam.0 as u32 == WM_RBUTTONDOWN && lparam.0 != 0 {
        if GAME_SUPPRESSED_GLOBAL.load(Ordering::Relaxed) || !is_desktop_icons_hidden() {
            RCLK_DOWN_VALID.store(false, Ordering::Relaxed);
        } else {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let pt = info.pt;
            let target = DBLCLK_TARGET_HWND.load(Ordering::Relaxed);
            let panel_hidden = target != 0 && !IsWindowVisible(HWND(target as _)).as_bool();
            if panel_hidden && is_desktop_blank_at(pt) {
                RCLK_DOWN_X.store(pt.x, Ordering::Relaxed);
                RCLK_DOWN_Y.store(pt.y, Ordering::Relaxed);
                RCLK_DOWN_VALID.store(true, Ordering::Relaxed);
            } else {
                RCLK_DOWN_VALID.store(false, Ordering::Relaxed);
            }
        }
    } else if code >= 0 && wparam.0 as u32 == WM_RBUTTONUP && lparam.0 != 0 {
        let was_valid = RCLK_DOWN_VALID.swap(false, Ordering::Relaxed);
        if was_valid && !GAME_SUPPRESSED_GLOBAL.load(Ordering::Relaxed) && is_desktop_icons_hidden()
        {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let pt = info.pt;
            let dx = (pt.x - RCLK_DOWN_X.load(Ordering::Relaxed)).abs();
            let dy = (pt.y - RCLK_DOWN_Y.load(Ordering::Relaxed)).abs();
            if dx <= 8 && dy <= 8 && is_desktop_blank_at(pt) {
                let target = DBLCLK_TARGET_HWND.load(Ordering::Relaxed);
                if target != 0 {
                    let th = HWND(target as _);
                    if !IsWindowVisible(th).as_bool() {
                        let _ = PostMessageW(
                            th,
                            WM_APP_DESKTOP_RCLICK,
                            WPARAM(pt.x as i32 as usize),
                            LPARAM(pt.y as isize),
                        );
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME;

    #[test]
    fn game_detection_matches_engines_and_paths_without_blocking_normal_apps() {
        assert!(is_game_window_class("UnrealWindow"));
        assert!(is_game_window_class("UnityWndClass"));
        assert!(is_game_window_class("Valve001"));
        assert!(is_game_window_class("GLFW30"));
        assert!(is_game_window_class("grcWindow"));
        assert!(is_game_window_class("Respawn001"));
        assert!(!is_game_window_class("Chrome_WidgetWin_1"));
        assert!(!is_game_window_class("CabinetWClass"));

        // Borderless fullscreen games have covers_monitor=true && is_zoomed=false even with border bits,
        // while normal maximized apps (Chrome/Antigravity/Explorer) have is_zoomed=true and caption+thickframe.
        assert!(is_borderless_fullscreen_window(
            true,
            false,
            WS_CAPTION.0 | WS_THICKFRAME.0
        ));
        assert!(is_borderless_fullscreen_window(true, true, WS_POPUP.0));
        assert!(is_borderless_fullscreen_window(true, true, 0));
        assert!(!is_borderless_fullscreen_window(
            true,
            true,
            WS_CAPTION.0 | WS_THICKFRAME.0
        ));
        assert!(!is_borderless_fullscreen_window(false, false, 0));

        assert!(is_spawned_by_game_launcher(
            "randomgame.exe",
            &["steam.exe".into()]
        ));
        assert!(is_spawned_by_game_launcher(
            "customclient.exe",
            &["wegame.exe".into()]
        ));
        assert!(!is_spawned_by_game_launcher(
            "steamwebhelper.exe",
            &["steam.exe".into()]
        ));
        assert!(!is_spawned_by_game_launcher(
            "explorer.exe",
            &["epicgameslauncher.exe".into()]
        ));
        assert!(is_game_process_path(r"d:\game\somegame\run.exe", false, ""));

        assert!(is_game_process_path(
            r"f:\steamlibrary\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe",
            false,
            ""
        ));
        assert!(is_game_process_path(
            r"f:\wuthering waves game\wuthering waves\client\binaries\win64\client-win64-shipping.exe",
            false,
            ""
        ));
        // Anti-cheat protected bare exe names (no directory path via ToolHelp snapshot).
        assert!(is_game_process_path("mygame-win64-shipping.exe", false, ""));
        assert!(is_game_process_path("cod.exe", false, ""));
        assert!(is_game_process_path("djmax respect v.exe", false, ""));
        assert!(is_game_process_path("mumuplayer.exe", false, ""));
        assert!(is_game_process_path("androidemulatoren.exe", false, ""));
        assert!(is_game_process_path(
            r"d:\games\overwatch\_retail_\overwatch.exe",
            true,
            ""
        ));
        assert!(is_game_process_path(
            r"c:\users\user\appdata\local\roblox\versions\robloxplayerbeta.exe",
            false,
            ""
        ));
        assert!(is_game_process_path(r"c:\program files\java\bin\javaw.exe", true, ""));
        assert!(is_game_process_path(
            "javaw.exe",
            false,
            "minecraft 1.21.4 - multiplayer"
        ));
        assert!(!is_game_process_path(r"c:\program files\java\bin\javaw.exe", false, "ide"));
        assert!(!is_game_process_path(
            r"c:\users\yrrlyb\appdata\local\programs\antigravity\antigravity.exe",
            true,
            "antigravity"
        ));
        assert!(!is_game_process_path(
            r"c:\program files (x86)\microsoft\edge\application\msedge.exe",
            false,
            "edge"
        ));
        assert!(!is_game_process_path(r"c:\windows\explorer.exe", false, "explorer"));
        assert!(!is_game_process_path("wechat.exe", false, "微信"));
        assert!(!is_game_process_path("qq.exe", false, "qq"));
    }
}
