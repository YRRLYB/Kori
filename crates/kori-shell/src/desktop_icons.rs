use crate::wide_null;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, IsWindow, IsWindowVisible, SetWindowLongPtrW,
    ShowWindow, GWLP_HWNDPARENT, SW_HIDE, SW_SHOWNOACTIVATE,
};

static HIDDEN_BY_KORI: AtomicBool = AtomicBool::new(false);
static DESIRED_HIDDEN: AtomicBool = AtomicBool::new(false);
static SHIELD_RUNNING: AtomicBool = AtomicBool::new(false);
static LAST_LISTVIEW_HWND: AtomicIsize = AtomicIsize::new(0);

pub fn is_desktop_icons_hidden() -> bool {
    HIDDEN_BY_KORI.load(Ordering::Relaxed)
}

pub fn find_desktop_owner() -> Option<HWND> {
    let progman_cls = wide_null("Progman");
    let defview_cls = wide_null("SHELLDLL_DefView");

    unsafe {
        if let Ok(progman) = FindWindowW(PCWSTR(progman_cls.as_ptr()), None) {
            if !progman.0.is_null() {
                if let Ok(defview) =
                    FindWindowExW(progman, None, PCWSTR(defview_cls.as_ptr()), None)
                {
                    if !defview.0.is_null() {
                        return Some(progman);
                    }
                }
                // Windows 11 24H2 / Wallpaper Engine may host SHELLDLL_DefView inside a child WorkerW of Progman.
                // Always return the top-level Progman owner because GWLP_HWNDPARENT requires a top-level HWND.
                let workerw_cls = wide_null("WorkerW");
                let mut child = HWND::default();
                while let Ok(w) = FindWindowExW(progman, child, PCWSTR(workerw_cls.as_ptr()), None) {
                    if w.0.is_null() {
                        break;
                    }
                    if let Ok(defview) = FindWindowExW(w, None, PCWSTR(defview_cls.as_ptr()), None) {
                        if !defview.0.is_null() {
                            return Some(progman);
                        }
                    }
                    child = w;
                }
            }
        }

        struct OwnerSearch {
            defview_cls: Vec<u16>,
            found: HWND,
        }

        unsafe extern "system" fn enum_owner(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut OwnerSearch);
            let mut class_buf = [0u16; 64];
            let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut class_buf);
            if len > 0 {
                let name = String::from_utf16_lossy(&class_buf[..len as usize]);
                if name == "WorkerW" || name == "Progman" {
                    if let Ok(defview) =
                        FindWindowExW(hwnd, None, PCWSTR(ctx.defview_cls.as_ptr()), None)
                    {
                        if !defview.0.is_null() {
                            ctx.found = hwnd;
                            return BOOL(0);
                        }
                    }
                }
            }
            BOOL(1)
        }

        let mut ctx = OwnerSearch {
            defview_cls,
            found: HWND::default(),
        };
        let _ = EnumWindows(Some(enum_owner), LPARAM(&mut ctx as *mut _ as isize));
        if !ctx.found.0.is_null() {
            return Some(ctx.found);
        }

        if let Ok(progman) = FindWindowW(PCWSTR(progman_cls.as_ptr()), None) {
            if !progman.0.is_null() {
                return Some(progman);
            }
        }
    }
    None
}

pub fn find_desktop_listview() -> Option<HWND> {
    let progman_cls = wide_null("Progman");
    let defview_cls = wide_null("SHELLDLL_DefView");
    let listview_cls = wide_null("SysListView32");
    let workerw_cls = wide_null("WorkerW");

    unsafe {
        if let Ok(progman) = FindWindowW(PCWSTR(progman_cls.as_ptr()), None) {
            if !progman.0.is_null() {
                if let Ok(defview) =
                    FindWindowExW(progman, None, PCWSTR(defview_cls.as_ptr()), None)
                {
                    if !defview.0.is_null() {
                        if let Ok(lv) =
                            FindWindowExW(defview, None, PCWSTR(listview_cls.as_ptr()), None)
                        {
                            if !lv.0.is_null() {
                                return Some(lv);
                            }
                        }
                    }
                }
                let mut child = HWND::default();
                while let Ok(w) = FindWindowExW(progman, child, PCWSTR(workerw_cls.as_ptr()), None) {
                    if w.0.is_null() {
                        break;
                    }
                    if let Ok(defview) = FindWindowExW(w, None, PCWSTR(defview_cls.as_ptr()), None) {
                        if !defview.0.is_null() {
                            if let Ok(lv) =
                                FindWindowExW(defview, None, PCWSTR(listview_cls.as_ptr()), None)
                            {
                                if !lv.0.is_null() {
                                    return Some(lv);
                                }
                            }
                        }
                    }
                    child = w;
                }
            }
        }

        // On desktops with active wallpapers/slideshows, SHELLDLL_DefView moves under a WorkerW
        struct SearchCtx {
            defview_cls: Vec<u16>,
            listview_cls: Vec<u16>,
            workerw_cls: Vec<u16>,
            found: HWND,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut SearchCtx);
            let mut class_buf = [0u16; 64];
            let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut class_buf);
            if len > 0 {
                let name = String::from_utf16_lossy(&class_buf[..len as usize]);
                if name == "WorkerW" || name == "Progman" {
                    if let Ok(defview) = FindWindowExW(
                        hwnd,
                        None,
                        PCWSTR(ctx.defview_cls.as_ptr()),
                        None,
                    ) {
                        if !defview.0.is_null() {
                            if let Ok(lv) = FindWindowExW(
                                defview,
                                None,
                                PCWSTR(ctx.listview_cls.as_ptr()),
                                None,
                            ) {
                                if !lv.0.is_null() {
                                    ctx.found = lv;
                                    return BOOL(0);
                                }
                            }
                        }
                    }
                }
            }
            BOOL(1)
        }

        let mut ctx = SearchCtx {
            defview_cls,
            listview_cls,
            workerw_cls,
            found: HWND::default(),
        };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        let _ = &ctx.workerw_cls;
        if !ctx.found.0.is_null() {
            return Some(ctx.found);
        }
    }
    None
}

pub fn set_desktop_icons_hidden(hide: bool) -> bool {
    DESIRED_HIDDEN.store(hide, Ordering::SeqCst);
    if hide {
        start_early_icon_shield();
    }
    let Some(lv) = find_desktop_listview() else {
        return false;
    };
    LAST_LISTVIEW_HWND.store(lv.0 as isize, Ordering::SeqCst);
    unsafe {
        if hide {
            let currently_visible = IsWindowVisible(lv).as_bool();
            if currently_visible {
                let _ = ShowWindow(lv, SW_HIDE);
            }
            HIDDEN_BY_KORI.store(true, Ordering::SeqCst);
        } else {
            let _ = ShowWindow(lv, SW_SHOWNOACTIVATE);
            HIDDEN_BY_KORI.store(false, Ordering::SeqCst);
        }
    }
    true
}

/// Continuously shields against late-appearing Explorer desktop icons during
/// logon/Explorer restart (40ms ticks up to 2.5s while DESIRED_HIDDEN is true).
pub fn start_early_icon_shield() {
    DESIRED_HIDDEN.store(true, Ordering::SeqCst);
    if SHIELD_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    std::thread::spawn(|| {
        for _ in 0..64 {
            if !DESIRED_HIDDEN.load(Ordering::SeqCst) {
                break;
            }
            if let Some(lv) = find_desktop_listview() {
                LAST_LISTVIEW_HWND.store(lv.0 as isize, Ordering::SeqCst);
                unsafe {
                    if IsWindowVisible(lv).as_bool() {
                        let _ = ShowWindow(lv, SW_HIDE);
                    }
                }
                HIDDEN_BY_KORI.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        SHIELD_RUNNING.store(false, Ordering::SeqCst);
    });
}

/// Re-attaches an owned desktop helper window (such as DesktopStage) to the
/// current Progman / WorkerW host after Explorer starts or restarts.
pub fn reattach_desktop_owner(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    if let Some(owner) = find_desktop_owner() {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        }
        return true;
    }
    false
}

pub fn restore_desktop_icons_global() {
    DESIRED_HIDDEN.store(false, Ordering::SeqCst);
    if !HIDDEN_BY_KORI.swap(false, Ordering::SeqCst) {
        return;
    }
    let raw = LAST_LISTVIEW_HWND.load(Ordering::SeqCst);
    let target = if raw != 0 && unsafe { IsWindow(HWND(raw as _)).as_bool() } {
        Some(HWND(raw as _))
    } else {
        find_desktop_listview()
    };
    if let Some(lv) = target {
        unsafe {
            let _ = ShowWindow(lv, SW_SHOWNOACTIVATE);
        }
    }
}

pub struct DesktopIconGuard;

impl DesktopIconGuard {
    pub fn apply(hide: bool) -> Self {
        set_desktop_icons_hidden(hide);
        Self
    }

    pub fn set_hidden(&self, hide: bool) {
        set_desktop_icons_hidden(hide);
    }
}

impl Drop for DesktopIconGuard {
    fn drop(&mut self) {
        restore_desktop_icons_global();
    }
}
