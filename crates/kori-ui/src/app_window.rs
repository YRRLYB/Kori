use crate::d2d::D2dContext;
use crate::desktop_stage::DesktopStage;
use crate::layout::{
    compute_layout, hit_test, FloatClusterInput, FloatFilter, FloatSourceItem, HitTarget, RectF,
    UiLayout,
};
use crate::motion::Spring;
use crate::paint::{
    render_frame, AnimatedItemPose, DragOverlayState, ExitingItemPose, PaintModel,
};
use kori_core::{
    build_veil_bgra, classify_column, friendly_parent_path, AppState, ColumnKind,
    DefaultRuleEngine, DesktopItem, FastDocInput, FastSearchIndex, HotCorner, ItemCategory,
    RuleEngine, SearchFilter, Theme, ThemeMode, UsageMemory,
};
use kori_shell::actions::{
    copy_text_to_clipboard, move_to_recycle_bin, open_item, pick_external_files,
    pick_external_folder, read_clipboard_payload, reveal_in_explorer, show_native_context_menu,
    show_native_desktop_background_menu, start_file_drag, ClipboardPayload, ContextMenuResult,
    DesktopBgMenuResult,
};
use kori_shell::autostart::{ensure_autostart_enforced, is_autostart_enabled, set_autostart_enabled};
use kori_shell::desktop::{item_from_path, now_unix, scan_desktop, DesktopWatcher};
use kori_shell::desktop_icons::DesktopIconGuard;
use kori_shell::explorer_menu::{
    decode_collect_copydata, ensure_explorer_menu_synced, is_explorer_menu_enabled,
    set_explorer_menu_enabled,
};
use kori_shell::hooks::{
    is_game_or_fullscreen_foreground, DesktopDoubleClickHook, HotCornerWatcher,
};
use kori_shell::icons::IconLoader;
use kori_shell::metrics::trim_working_set;
use kori_shell::pc_search::{PcSearchHit, PcSearchIndex};
use kori_shell::tray::{
    show_tray_menu, TrayIcon, TRAY_CMD_AUTOSTART, TRAY_CMD_AUTO_MINIMIZE, TRAY_CMD_CLEAN_DESKTOP,
    TRAY_CMD_EXIT, TRAY_CMD_EXPLORER_MENU, TRAY_CMD_GAME_MODE, TRAY_CMD_HOTCORNER,
    TRAY_CMD_REFRESH, TRAY_CMD_REINDEX, TRAY_CMD_THEME, TRAY_CMD_TOGGLE,
};
use kori_shell::wallpaper::{current_wallpaper_path, sample_wallpaper_palette, WallpaperPalette};
use kori_shell::window_manager::{
    allow_external_foreground, minimize_other_windows, restore_minimized_windows,
    restore_minimized_windows_global, snapshot_visible_windows, wait_for_launched_window,
    RestoreMode,
};
use kori_shell::{
    WM_APP_DESKTOP_CHANGED, WM_APP_DESKTOP_RCLICK, WM_APP_GAME_HIDE, WM_APP_HOTCORNER,
    WM_APP_ICON_READY, WM_APP_LAUNCH_READY, WM_APP_PREVIEW_READY, WM_APP_SEARCH_READY,
    WM_APP_STAGE_SYNC, WM_APP_TOGGLE_PANEL, WM_APP_TRAY_EVENT,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, TME_LEAVE,
    TRACKMOUSEEVENT, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, KillTimer, LoadCursorW, PeekMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS, HMENU, HWND_NOTOPMOST, HWND_TOP,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, MSG, PM_NOREMOVE, PM_REMOVE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_ACTIVATE,
    WM_CAPTURECHANGED, WM_CHAR, WM_COPYDATA, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES,
    WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_POPUP,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const HOTKEY_ID: i32 = 100;
const TIMER_LONG_PRESS: usize = 9001;
const LONG_PRESS_MS: u32 = 320;
const TIMER_CARET: usize = 9003;
const CARET_BLINK_MS: u32 = 530;
const TIMER_PREWARM: usize = 9004;
const PREWARM_DELAY_MS: u32 = 850;
const TIMER_TOAST: usize = 9005;
const TOAST_DURATION_MS: u32 = 2200;

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

fn load_all_items(app_state: &AppState) -> (Vec<DesktopItem>, HashSet<String>, HashSet<String>) {
    let pinned = app_state.pinned_set();
    let mut items = scan_desktop(&pinned);
    let desktop_path_set: HashSet<String> = items.iter().map(|i| i.path_key()).collect();
    let mut extra_path_set = HashSet::new();

    for raw in &app_state.extra_paths {
        let key = raw.to_ascii_lowercase();
        if desktop_path_set.contains(&key) || extra_path_set.contains(&key) {
            continue;
        }
        if let Some(item) = item_from_path(Path::new(raw), &pinned) {
            extra_path_set.insert(item.path_key());
            items.push(item);
        }
    }
    (items, desktop_path_set, extra_path_set)
}

enum WindowOp {
    Hide {
        restore_mode: Option<RestoreMode>,
    },
    Show {
        wx: i32,
        wy: i32,
        ww: i32,
        wh: i32,
        minimize_others: bool,
        stage_hwnd: isize,
    },
    MoveResize {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    Destroy,
}

unsafe fn is_desktop_shell_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        return false;
    }
    let cls = String::from_utf16_lossy(&buf[..len as usize]);
    matches!(
        cls.as_str(),
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32" | "KoriDesktopStage"
    )
}

unsafe fn ensure_not_topmost(hwnd: HWND) {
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

unsafe fn force_foreground(hwnd: HWND) {
    let fg = GetForegroundWindow();
    if fg == hwnd {
        let _ = SetFocus(hwnd);
        return;
    }
    let fg_tid = if !fg.0.is_null() {
        GetWindowThreadProcessId(fg, None)
    } else {
        0
    };
    let cur_tid = GetCurrentThreadId();
    let attached =
        fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
    let _ = BringWindowToTop(hwnd);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    if attached {
        let _ = AttachThreadInput(cur_tid, fg_tid, false);
    }
}

fn apply_window_op(hwnd: HWND, op: WindowOp) {
    match op {
        WindowOp::Hide { restore_mode } => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_CARET);
                ensure_not_topmost(hwnd);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            if let Some(mode) = restore_mode {
                let _ = restore_minimized_windows(mode);
            }
        }
        WindowOp::Show {
            wx,
            wy,
            ww,
            wh,
            minimize_others,
            stage_hwnd,
        } => {
            if minimize_others {
                let _ = minimize_other_windows(&[hwnd, HWND(stage_hwnd as _)]);
            }
            unsafe {
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, wx, wy, ww, wh, SWP_NOACTIVATE);
                let _ = ShowWindow(hwnd, SW_SHOW);
                force_foreground(hwnd);
                let _ = SetTimer(hwnd, TIMER_CARET, CARET_BLINK_MS, None);
            }
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.paint();
                        if let Some(d2d) = &ctrl.d2d {
                            d2d.commit();
                        }
                    }
                }
            });
        }
        WindowOp::MoveResize { x, y, w, h } => {
            unsafe {
                let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if let Some(d2d) = &mut ctrl.d2d {
                            d2d.resize(w.max(1) as u32, h.max(1) as u32, ctrl.dpi);
                        }
                        ctrl.sync_desktop_stage();
                        ctrl.rebuild_layout();
                    }
                }
            });
        }
        WindowOp::Destroy => {
            restore_minimized_windows_global();
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

fn execute_launch_with_handoff(
    hwnd: HWND,
    path: &Path,
    reveal: bool,
    launch_gen: usize,
    stage_hwnd: isize,
) {
    let before = snapshot_visible_windows();
    unsafe {
        ensure_not_topmost(hwnd);
    }
    allow_external_foreground();
    if reveal {
        reveal_in_explorer(path);
    } else if open_item(path).is_err() && !path.exists() {
        let key = path.to_string_lossy().to_ascii_lowercase();
        CTRL.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(ctrl) = guard.as_mut() {
                    ctrl.pc_index.remove_path(&key);
                }
            }
        });
    }
    wait_for_launched_window(hwnd.0 as isize, stage_hwnd, before, launch_gen);
}

struct ItemAnim {
    x: Spring,
    y: Spring,
    scale: Spring,
    alpha: Spring,
    stagger_delay: f32,
}

struct ExitingItemAnim {
    item: DesktopItem,
    is_hero: bool,
    x: Spring,
    y: Spring,
    icon_w: f32,
    label_w: f32,
    label_h: f32,
    scale: Spring,
    alpha: Spring,
}

enum DragInteraction {
    None,
    Pending {
        idx: usize,
        key: String,
        sx: f32,
        sy: f32,
    },
    Reordering {
        key: String,
        item: DesktopItem,
        is_hero: bool,
        icon_size: f32,
        cursor_x: f32,
        cursor_y: f32,
        drop_slot_rect: Option<RectF>,
        last_swap: Instant,
    },
}

struct Controller {
    hwnd: HWND,
    state_path: PathBuf,
    app_state: AppState,
    desktop_visible_set: HashSet<String>,
    theme: Theme,
    palette: Option<WallpaperPalette>,
    veil_dirty: bool,
    last_veil_sig: (u32, u32, bool, bool),
    desktop_dirty: bool,
    last_wallpaper_check: Instant,
    launching_active: bool,
    launch_gen: usize,
    d2d: Option<D2dContext>,
    items: Vec<DesktopItem>,
    desktop_path_set: HashSet<String>,
    extra_path_set: HashSet<String>,
    desktop_index: FastSearchIndex,
    usage_path: PathBuf,
    usage: UsageMemory,
    filter: FloatFilter,
    query: String,
    search_focused: bool,
    caret_visible: bool,
    select_all: bool,
    search_elapsed_us: u64,
    search_pruned_pct: u8,
    search_gen: usize,
    last_dispatched_search: (String, FloatFilter),
    async_pc_query: String,
    async_pc_filter: FloatFilter,
    async_pc_hits: Vec<PcSearchHit>,
    async_pc_elapsed_us: u64,
    async_pc_pruned_pct: u8,
    layout: UiLayout,
    search_w_spring: Spring,
    entrance_spring: Spring,
    press_spring: Spring,
    hovered_lift_spring: Spring,
    prev_hovered: Option<usize>,
    prev_hovered_lift_spring: Spring,
    block_x_spring: Spring,
    block_y_spring: Spring,
    bloom_x_spring: Spring,
    bloom_y_spring: Spring,
    bloom_alpha_spring: Spring,
    chip_ind_x: Spring,
    chip_ind_w: Spring,
    focus_x: Spring,
    focus_y: Spring,
    focus_alpha: Spring,
    toast_text: String,
    toast_alpha: Spring,
    item_anims: HashMap<String, ItemAnim>,
    exiting_items: Vec<ExitingItemAnim>,
    frame_poses: Vec<AnimatedItemPose>,
    summon_origin: (f32, f32),
    panel_visible: bool,
    animating_out: bool,
    pending_restore_mode: Option<RestoreMode>,
    hover: HitTarget,
    pressed: HitTarget,
    lbutton_down_on_panel: bool,
    last_down_pos: Option<(f32, f32)>,
    last_item_click: Option<(Instant, String)>,
    drag: DragInteraction,
    selected_item: Option<usize>,
    explicit_selection: bool,
    preview_item: Option<DesktopItem>,
    preview_text: Option<String>,
    context_menu_open: bool,
    tracking_mouse: bool,
    last_frame: Instant,
    shown_at: Instant,
    dpi: f32,
    icon_guard: DesktopIconGuard,
    icon_loader: Option<IconLoader>,
    pc_index: PcSearchIndex,
    desktop_stage: Option<DesktopStage>,
    _watcher: Option<DesktopWatcher>,
    hot_corner: Option<HotCornerWatcher>,
    game_mode: bool,
    _dblclk_hook: Option<DesktopDoubleClickHook>,
    tray: Option<TrayIcon>,
}

thread_local! {
    static CTRL: RefCell<Option<Box<Controller>>> = const { RefCell::new(None) };
}

pub fn run_app(start_hidden: bool) -> Result<(), String> {
    let state_path = AppState::default_config_path();
    let app_state = AppState::load(&state_path);
    let usage_path = UsageMemory::default_path();
    let usage = UsageMemory::load(&usage_path);
    let desktop_visible_set = app_state.desktop_visible_set();
    let icon_guard = DesktopIconGuard::apply(app_state.clean_desktop);

    let palette = sample_wallpaper_palette();
    let theme = resolve_theme(app_state.theme_mode, palette.as_ref());
    let d2d = if start_hidden {
        None
    } else {
        Some(D2dContext::new()?)
    };

    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        TASKBAR_CREATED_MSG.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let class_name = w!("KoriDesktopWindow");
        let app_icon_lg = kori_shell::tray::create_app_large_icon().unwrap_or_default();
        let app_icon_sm = kori_shell::tray::create_glacial_icon().unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: app_icon_lg,
            hIconSm: app_icon_sm,
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            )
            .unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (wx, wy, ww, wh, dpi) = compute_workarea_rect();
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            class_name,
            w!("Kori"),
            WS_POPUP,
            wx,
            wy,
            ww,
            wh,
            None,
            HMENU::default(),
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        DragAcceptFiles(hwnd, true);

        let registered = RegisterHotKey(hwnd, HOTKEY_ID, MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32)
            .is_ok();
        if !registered {
            let _ = RegisterHotKey(
                hwnd,
                HOTKEY_ID,
                HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_CONTROL.0 | MOD_NOREPEAT.0),
                VK_SPACE.0 as u32,
            );
        }

        let (items, desktop_path_set, extra_path_set) = load_all_items(&app_state);
        let icon_loader = IconLoader::start(hwnd.0 as isize);

        let stage_paths: Vec<PathBuf> = items
            .iter()
            .filter(|i| desktop_visible_set.contains(&i.path_key()))
            .map(|i| i.path.clone())
            .collect();
        if !start_hidden {
            let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
            icon_loader.request_icons(&paths, 128);
        } else if !stage_paths.is_empty() {
            icon_loader.request_icons(&stage_paths, 128);
        }

        let pc_index = PcSearchIndex::start();
        let desktop_stage = DesktopStage::create(hwnd, theme, dpi);
        let watcher = DesktopWatcher::start(hwnd.0 as isize);
        let hot_corner = HotCornerWatcher::start(hwnd.0 as isize, app_state.hot_corner);
        let dblclk_hook = DesktopDoubleClickHook::install(hwnd.0 as isize);
        let tray = TrayIcon::create(hwnd);
        let dip_w = ww as f32 * 96.0 / dpi;
        let dip_h = wh as f32 * 96.0 / dpi;
        let enforced_autostart = app_state.autostart_enforced;
        let explorer_menu_enabled = app_state.explorer_menu_enabled;
        let initial_minimize = !start_hidden && app_state.auto_minimize_others;
        let stage_hwnd_val = desktop_stage.as_ref().map(|s| s.hwnd()).unwrap_or_default();

        if enforced_autostart {
            std::thread::Builder::new()
                .name("kori-autostart-enforce".into())
                .spawn(move || ensure_autostart_enforced(true))
                .ok();
        }
        std::thread::Builder::new()
            .name("kori-explorer-menu-sync".into())
            .spawn(move || ensure_explorer_menu_synced(explorer_menu_enabled))
            .ok();

        let mut ctrl = Box::new(Controller {
            hwnd,
            state_path,
            app_state,
            desktop_visible_set,
            theme,
            palette,
            veil_dirty: true,
            last_veil_sig: (0, 0, false, false),
            desktop_dirty: false,
            last_wallpaper_check: Instant::now(),
            launching_active: false,
            launch_gen: 0,
            d2d,
            items,
            desktop_path_set,
            extra_path_set,
            desktop_index: FastSearchIndex::build(Vec::new()),
            usage_path,
            usage,
            filter: FloatFilter::All,
            query: String::new(),
            search_focused: true,
            caret_visible: true,
            select_all: false,
            search_elapsed_us: 0,
            search_pruned_pct: 0,
            search_gen: 0,
            last_dispatched_search: (String::new(), FloatFilter::All),
            async_pc_query: String::new(),
            async_pc_filter: FloatFilter::All,
            async_pc_hits: Vec::new(),
            async_pc_elapsed_us: 0,
            async_pc_pruned_pct: 0,
            layout: compute_layout(dip_w, dip_h, 420.0, false, &[], &[], false, None, false),
            search_w_spring: Spring::new_px(420.0, 1.0, 0.28),
            entrance_spring: Spring::new(if start_hidden { 0.0 } else { 1.0 }, 1.0, 0.28),
            press_spring: Spring::new(1.0, 1.0, 0.09),
            hovered_lift_spring: Spring::new(0.0, 0.90, 0.18),
            prev_hovered: None,
            prev_hovered_lift_spring: Spring::new(0.0, 0.90, 0.16),
            block_x_spring: Spring::new_px(0.0, 1.0, 0.55),
            block_y_spring: Spring::new_px(0.0, 1.0, 0.55),
            bloom_x_spring: Spring::new_px(dip_w * 0.5, 1.0, 0.12),
            bloom_y_spring: Spring::new_px(dip_h * 0.4, 1.0, 0.12),
            bloom_alpha_spring: Spring::new(0.0, 1.0, 0.26),
            chip_ind_x: Spring::new_px(0.0, 1.0, 0.22),
            chip_ind_w: Spring::new_px(0.0, 1.0, 0.22),
            focus_x: Spring::new_px(dip_w * 0.5, 1.0, 0.18),
            focus_y: Spring::new_px(dip_h * 0.5, 1.0, 0.18),
            focus_alpha: Spring::new(0.0, 1.0, 0.14),
            toast_text: String::new(),
            toast_alpha: Spring::new(0.0, 1.0, 0.14),
            item_anims: HashMap::new(),
            exiting_items: Vec::new(),
            frame_poses: Vec::with_capacity(128),
            summon_origin: (dip_w * 0.5, dip_h * 0.45),
            panel_visible: !start_hidden,
            animating_out: false,
            pending_restore_mode: None,
            hover: HitTarget::None,
            pressed: HitTarget::None,
            lbutton_down_on_panel: false,
            last_down_pos: None,
            last_item_click: None,
            drag: DragInteraction::None,
            selected_item: None,
            explicit_selection: false,
            preview_item: None,
            preview_text: None,
            context_menu_open: false,
            tracking_mouse: false,
            last_frame: Instant::now(),
            shown_at: Instant::now(),
            dpi,
            icon_guard,
            icon_loader: Some(icon_loader),
            pc_index,
            desktop_stage,
            _watcher: Some(watcher),
            hot_corner: Some(hot_corner),
            game_mode: false,
            _dblclk_hook: dblclk_hook,
            tray,
        });

        ctrl.rebuild_desktop_index();
        ctrl.sync_desktop_stage();
        ctrl.rebuild_layout();
        if !start_hidden {
            ctrl.entrance_spring.snap(0.0);
            ctrl.entrance_spring.set_target(1.0);
        } else {
            trim_working_set();
        }

        CTRL.with(|slot| {
            *slot.borrow_mut() = Some(ctrl);
        });

        if !start_hidden {
            if initial_minimize {
                let _ = minimize_other_windows(&[hwnd, stage_hwnd_val]);
            }
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, wx, wy, ww, wh, SWP_NOACTIVATE);
            let _ = ShowWindow(hwnd, SW_SHOW);
            force_foreground(hwnd);
            ensure_not_topmost(hwnd);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = SetTimer(hwnd, TIMER_CARET, CARET_BLINK_MS, None);
        } else {
            let _ = SetTimer(hwnd, TIMER_PREWARM, PREWARM_DELAY_MS, None);
        }

        let mut msg = MSG::default();
        'outer: loop {
            let animating = CTRL.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|c| c.needs_animation()))
                    .unwrap_or(false)
            });
            if animating {
                let frame_start = Instant::now();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break 'outer;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let (alive, win_op) = CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            return (true, ctrl.step_and_render_vsync());
                        }
                        return (false, None);
                    }
                    (true, None)
                });
                if !alive {
                    break;
                }
                if let Some(op) = win_op {
                    apply_window_op(hwnd, op);
                } else {
                    let flush_ok = DwmFlush().is_ok();
                    if !flush_ok || frame_start.elapsed() < Duration::from_millis(1) {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
            } else {
                let ret = GetMessageW(&mut msg, None, 0, 0);
                if ret.0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        CTRL.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                *guard = None;
            }
        });
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }

    Ok(())
}

fn resolve_theme(mode: ThemeMode, pal: Option<&WallpaperPalette>) -> Theme {
    match (mode, pal) {
        (ThemeMode::Auto, Some(w)) => Theme::from_wallpaper(w.is_dark, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Light, Some(w)) => Theme::from_wallpaper(false, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Dark, Some(w)) => Theme::from_wallpaper(true, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Light, None) => Theme::glacial_light(),
        (ThemeMode::Dark, None) | (ThemeMode::Auto, None) => Theme::nordic_dark(),
    }
}

impl Controller {
    fn needs_animation(&self) -> bool {
        if !self.panel_visible && !self.animating_out {
            return false;
        }
        !self.search_w_spring.is_settled()
            || !self.entrance_spring.is_settled()
            || !self.press_spring.is_settled()
            || !self.hovered_lift_spring.is_settled()
            || !self.prev_hovered_lift_spring.is_settled()
            || !self.block_x_spring.is_settled()
            || !self.block_y_spring.is_settled()
            || !self.bloom_x_spring.is_settled()
            || !self.bloom_y_spring.is_settled()
            || !self.bloom_alpha_spring.is_settled()
            || !self.chip_ind_x.is_settled()
            || !self.chip_ind_w.is_settled()
            || !self.focus_x.is_settled()
            || !self.focus_y.is_settled()
            || !self.focus_alpha.is_settled()
            || !self.toast_alpha.is_settled()
            || !self.exiting_items.is_empty()
            || self.item_anims.values().any(|a| {
                a.stagger_delay > 0.0
                    || !a.x.is_settled()
                    || !a.y.is_settled()
                    || !a.scale.is_settled()
                    || !a.alpha.is_settled()
            })
    }

    fn client_dip_size(&self) -> (f32, f32, u32, u32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let pw = (rc.right - rc.left).max(1) as u32;
        let ph = (rc.bottom - rc.top).max(1) as u32;
        let scale = self.dpi / 96.0;
        (pw as f32 / scale, ph as f32 / scale, pw, ph)
    }

    fn refresh_wallpaper_if_needed(&mut self, force: bool) {
        self.last_wallpaper_check = Instant::now();
        let cur_path = current_wallpaper_path();
        let needs = force
            || self.palette.is_none()
            || self.palette.as_ref().map(|w| &w.path) != cur_path.as_ref();
        if needs {
            if let Some(p) = sample_wallpaper_palette() {
                self.palette = Some(p);
            }
            self.theme = resolve_theme(self.app_state.theme_mode, self.palette.as_ref());
            self.veil_dirty = true;
            self.sync_desktop_stage();
        }
    }

    fn sync_desktop_stage(&mut self) {
        self.desktop_visible_set = self.app_state.desktop_visible_set();
        let engine = DefaultRuleEngine;
        let mut curated: Vec<DesktopItem> = Vec::new();
        let mut seen = HashSet::new();
        let mut missing_icons: Vec<PathBuf> = Vec::new();

        for raw in &self.app_state.desktop_visible_paths {
            let key = raw.to_ascii_lowercase();
            if !seen.insert(key.clone()) {
                continue;
            }
            let stage_has_icon = self
                .desktop_stage
                .as_ref()
                .map(|s| s.has_icon(&key))
                .unwrap_or(false);

            if let Some(found) = self.items.iter().find(|i| i.path_key() == key) {
                if !stage_has_icon {
                    missing_icons.push(found.path.clone());
                }
                curated.push(found.clone());
                continue;
            }
            let p = Path::new(raw);
            if !p.exists() {
                continue;
            }
            let is_dir = p.is_dir();
            let ext = if is_dir {
                String::new()
            } else {
                p.extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_default()
            };
            let fname = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| raw.clone());
            let name =
                if !is_dir && (ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url"))
                {
                    p.file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or(fname)
                } else {
                    fname
                };
            let (size_bytes, modified_unix) = std::fs::metadata(p)
                .map(|m| {
                    let sz = if is_dir { 0 } else { m.len() };
                    let ts = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    (sz, ts)
                })
                .unwrap_or((0, 0));

            let has_icon = stage_has_icon
                || self
                    .d2d
                    .as_ref()
                    .map(|d| d.icons.contains_key(&key))
                    .unwrap_or(false);
            if !has_icon {
                missing_icons.push(p.to_path_buf());
            }

            curated.push(DesktopItem {
                id: key,
                name,
                path: p.to_path_buf(),
                ext: ext.clone(),
                category: engine.categorize(&ext, is_dir),
                size_bytes,
                modified_unix,
                is_dir,
                is_public: false,
                pinned: false,
            });
        }

        if !missing_icons.is_empty() {
            if let Some(loader) = &self.icon_loader {
                loader.request_icons(&missing_icons, 128);
            }
        }
        if let Some(stage) = &self.desktop_stage {
            stage.sync(
                curated,
                self.theme,
                self.app_state.clean_desktop,
                self.dpi,
                &self.app_state.stage_positions,
            );
        }
    }

    fn rebuild_desktop_index(&mut self) {
        let inputs: Vec<FastDocInput> = self
            .items
            .iter()
            .map(|it| FastDocInput {
                name: it.name.clone(),
                ext: it.ext.clone(),
                path: it.path.clone(),
                is_dir: it.is_dir,
                size_bytes: it.size_bytes,
                modified_unix: it.modified_unix,
                vec: None,
            })
            .collect();
        self.desktop_index = FastSearchIndex::build(inputs);
    }

    fn record_launch_usage(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.usage.record_open(&self.query, &key, now_unix());
        let _ = self.usage.save(&self.usage_path);
    }

    fn effective_col(&self, item: &DesktopItem) -> ColumnKind {
        self.app_state
            .column_override(&item.path_key())
            .unwrap_or_else(|| classify_column(item))
    }

    fn pass_filter(&self, item: &DesktopItem, now: u64) -> bool {
        match self.filter {
            FloatFilter::All => true,
            FloatFilter::Tools => self.effective_col(item) == ColumnKind::Tools,
            FloatFilter::Games => self.effective_col(item) == ColumnKind::Games,
            FloatFilter::Files => self.effective_col(item) == ColumnKind::Files,
            FloatFilter::Recent => {
                item.modified_unix > 0 && now.saturating_sub(item.modified_unix) <= 48 * 3600
            }
        }
    }

    fn category_rank(cat: ItemCategory) -> u8 {
        match cat {
            ItemCategory::App => 0,
            ItemCategory::Folder => 1,
            ItemCategory::Document => 2,
            ItemCategory::Image => 3,
            ItemCategory::Archive => 4,
            ItemCategory::Other => 5,
            ItemCategory::Recent | ItemCategory::All => 6,
        }
    }

    fn sort_float_items(&self, list: &mut [FloatSourceItem]) {
        list.sort_by(|a, b| {
            let ak = a.item.path_key();
            let bk = b.item.path_key();
            let ao = self.app_state.custom_order_index(&ak);
            let bo = self.app_state.custom_order_index(&bk);
            let ord_custom = match (ao, bo) {
                (Some(ia), Some(ib)) => ia.cmp(&ib),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            let a_vis = self.desktop_visible_set.contains(&ak);
            let b_vis = self.desktop_visible_set.contains(&bk);
            ord_custom
                .then_with(|| b_vis.cmp(&a_vis))
                .then_with(|| b.item.pinned.cmp(&a.item.pinned))
                .then_with(|| {
                    if self.filter == FloatFilter::Recent {
                        b.item.modified_unix.cmp(&a.item.modified_unix)
                    } else {
                        Self::category_rank(a.item.category)
                            .cmp(&Self::category_rank(b.item.category))
                    }
                })
                .then_with(|| a.item.name.to_lowercase().cmp(&b.item.name.to_lowercase()))
        });
    }

    fn hero_priority(&self, it: &DesktopItem) -> (u8, usize, usize, u8, String) {
        let key = it.path_key();
        let hero_idx = self
            .app_state
            .hero_paths
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&key));
        let custom_idx = self.app_state.custom_order_index(&key).unwrap_or(usize::MAX);
        let tier = if hero_idx.is_some() {
            0
        } else if self.desktop_visible_set.contains(&key) {
            1
        } else if it.pinned {
            2
        } else if self.effective_col(it) == ColumnKind::Tools {
            3
        } else {
            4
        };
        (
            tier,
            hero_idx.unwrap_or(usize::MAX),
            custom_idx,
            Self::category_rank(it.category),
            it.name.to_lowercase(),
        )
    }

    fn seed_custom_order_from_layout(&mut self) {
        for it in &self.layout.items {
            let k = it.item.path_key();
            if !self
                .app_state
                .custom_order
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&k))
            {
                self.app_state.custom_order.push(k);
            }
        }
    }

    fn seed_hero_paths_from_layout(&mut self) {
        if self.filter == FloatFilter::All {
            let live_keys: HashSet<String> = self.items.iter().map(|i| i.path_key()).collect();
            self.app_state
                .hero_paths
                .retain(|hk| live_keys.contains(&hk.to_ascii_lowercase()));
            if self.app_state.hero_paths.is_empty() {
                for it in &self.layout.items {
                    if it.is_hero {
                        let k = it.item.path_key();
                        if !self
                            .app_state
                            .hero_paths
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(&k))
                        {
                            self.app_state.hero_paths.push(k);
                        }
                    }
                }
            }
        }
    }

    fn rebuild_layout(&mut self) {
        self.rebuild_layout_inner(true);
    }

    fn rebuild_layout_inner(&mut self, allow_async_dispatch: bool) {
        let old_items = std::mem::take(&mut self.layout.items);
        let now = now_unix();
        let trimmed = self.query.trim().to_string();
        let is_searching = !trimmed.is_empty();
        let (dw, dh, _, _) = self.client_dip_size();
        let s = (dw / 2560.0).clamp(0.66, 1.0);
        self.search_w_spring
            .set_target((if is_searching { 640.0 } else { 420.0 }) * s);

        let mut filtered_desktop: Vec<DesktopItem> = self
            .items
            .iter()
            .filter(|it| self.pass_filter(it, now))
            .cloned()
            .collect();
        if self.filter == FloatFilter::Recent && filtered_desktop.is_empty() {
            filtered_desktop = self.items.clone();
            filtered_desktop.sort_by(|a, b| b.modified_unix.cmp(&a.modified_unix));
            filtered_desktop.truncate(16);
        }

        let mut hero_items: Vec<FloatSourceItem> = Vec::new();
        let mut pc_extra: Vec<FloatSourceItem> = Vec::new();
        let mut tools_items: Vec<FloatSourceItem> = Vec::new();
        let mut games_items: Vec<FloatSourceItem> = Vec::new();
        let mut files_items: Vec<FloatSourceItem> = Vec::new();

        if !is_searching {
            self.search_elapsed_us = 0;
            self.search_pruned_pct = 0;
            self.search_gen = self.search_gen.wrapping_add(1);
            self.last_dispatched_search = (String::new(), self.filter);
            self.async_pc_query.clear();
            self.async_pc_hits.clear();
            self.async_pc_elapsed_us = 0;
            self.async_pc_pruned_pct = 0;
            if self.filter == FloatFilter::All && !self.app_state.hero_paths.is_empty() {
                let mut picked = Vec::new();
                for hk in &self.app_state.hero_paths {
                    if let Some(found) = filtered_desktop
                        .iter()
                        .find(|it| it.path_key().eq_ignore_ascii_case(hk))
                    {
                        picked.push(FloatSourceItem::desktop(found.clone(), false, false));
                        if picked.len() >= 8 {
                            break;
                        }
                    }
                }
                if !picked.is_empty() {
                    hero_items = picked;
                } else {
                    let mut hero_cands: Vec<FloatSourceItem> = filtered_desktop
                        .iter()
                        .map(|it| FloatSourceItem::desktop(it.clone(), false, false))
                        .collect();
                    hero_cands.sort_by(|a, b| self.hero_priority(&a.item).cmp(&self.hero_priority(&b.item)));
                    hero_items = hero_cands.into_iter().take(8).collect();
                }
            } else {
                let mut hero_cands: Vec<FloatSourceItem> = filtered_desktop
                    .iter()
                    .map(|it| FloatSourceItem::desktop(it.clone(), false, false))
                    .collect();
                if self.filter == FloatFilter::All {
                    hero_cands.sort_by(|a, b| self.hero_priority(&a.item).cmp(&self.hero_priority(&b.item)));
                } else {
                    self.sort_float_items(&mut hero_cands);
                }
                hero_items = hero_cands.into_iter().take(8).collect();
            }
            let hero_keys: HashSet<String> =
                hero_items.iter().map(|x| x.item.path_key()).collect();

            for it in &filtered_desktop {
                if hero_keys.contains(&it.path_key()) {
                    continue;
                }
                let src = FloatSourceItem::desktop(it.clone(), false, false);
                match self.effective_col(it) {
                    ColumnKind::Tools | ColumnKind::Frequent => tools_items.push(src),
                    ColumnKind::Games => games_items.push(src),
                    ColumnKind::Files => files_items.push(src),
                }
            }
        } else {
            let sf = match self.filter {
                FloatFilter::Tools => SearchFilter::Apps,
                FloatFilter::All | FloatFilter::Games | FloatFilter::Files | FloatFilter::Recent => {
                    SearchFilter::All
                }
            };
            let filtered_map: HashMap<String, DesktopItem> = filtered_desktop
                .iter()
                .map(|it| (it.path_key(), it.clone()))
                .collect();
            let use_semantic = !(trimmed.chars().count() == 1 && trimmed.is_ascii());
            let desk_report = self.desktop_index.search_smart(
                &trimmed,
                sf,
                use_semantic,
                true,
                Some(&self.usage),
                now,
                24,
            );
            let desktop_keys: HashSet<String> = self.items.iter().map(|i| i.path_key()).collect();
            if allow_async_dispatch
                && (self.last_dispatched_search.0 != trimmed
                    || self.last_dispatched_search.1 != self.filter)
            {
                self.search_gen = self.search_gen.wrapping_add(1).max(1);
                self.last_dispatched_search = (trimmed.clone(), self.filter);
                self.pc_index.request_search_async(
                    self.hwnd.0 as isize,
                    self.search_gen,
                    trimmed.clone(),
                    sf,
                    desktop_keys.clone(),
                    self.usage.clone(),
                    now,
                    32,
                );
            }

            let trimmed_lower = trimmed.to_ascii_lowercase();
            let cached_pc_hits: Vec<PcSearchHit> = if self.async_pc_filter == self.filter {
                if self.async_pc_query.eq_ignore_ascii_case(&trimmed) {
                    self.async_pc_hits
                        .iter()
                        .filter(|h| !desktop_keys.contains(&h.item.path_key()))
                        .cloned()
                        .collect()
                } else if !self.async_pc_query.is_empty()
                    && trimmed_lower.starts_with(&self.async_pc_query.to_ascii_lowercase())
                {
                    // Keep matching cached hits visible during the 28 ms debounce so the list never flashes empty.
                    self.async_pc_hits
                        .iter()
                        .filter(|h| {
                            !desktop_keys.contains(&h.item.path_key())
                                && h.item.name.to_ascii_lowercase().contains(&trimmed_lower)
                        })
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let pc_ready_for_query = self.async_pc_filter == self.filter
                && self.async_pc_query.eq_ignore_ascii_case(&trimmed);
            self.search_elapsed_us = if pc_ready_for_query {
                desk_report.elapsed_us.saturating_add(self.async_pc_elapsed_us)
            } else {
                desk_report.elapsed_us
            };
            self.search_pruned_pct = if pc_ready_for_query {
                self.async_pc_pruned_pct
                    .max(desk_report.pruned_pct.round().clamp(0.0, 100.0) as u8)
            } else {
                desk_report.pruned_pct.round().clamp(0.0, 100.0) as u8
            };

            struct MergedHit {
                score: i32,
                src: FloatSourceItem,
            }
            let mut merged: Vec<MergedHit> = Vec::with_capacity(48);
            let mut by_name: HashMap<String, usize> = HashMap::new();

            for h in desk_report.hits {
                let Some(doc) = self.desktop_index.doc(h.doc_id) else {
                    continue;
                };
                let Some(it) = filtered_map.get(&doc.path_lower).cloned() else {
                    continue;
                };
                let pin_bonus = if it.pinned { 35 } else { 0 };
                let score = h.score + 45 + pin_bonus;
                let parent_hint = friendly_parent_path(&doc.path);
                let is_extra = self.extra_path_set.contains(&doc.path_lower);
                let sub_hint = if is_extra {
                    if parent_hint.is_empty() || parent_hint == "根目录" {
                        "Kori 收藏".to_string()
                    } else {
                        format!("Kori 收藏 · {parent_hint}")
                    }
                } else if parent_hint.is_empty()
                    || parent_hint == "根目录"
                    || parent_hint == "桌面"
                {
                    "桌面".to_string()
                } else {
                    format!("桌面 · {parent_hint}")
                };
                let norm = it.name.trim().to_ascii_lowercase();
                if let Some(&existing_idx) = by_name.get(&norm) {
                    let prev = &mut merged[existing_idx];
                    prev.src.alt_count = prev.src.alt_count.saturating_add(h.alt_count.saturating_add(1));
                    if score > prev.score {
                        let carried = prev.src.alt_count;
                        *prev = MergedHit {
                            score,
                            src: FloatSourceItem {
                                item: it,
                                is_desktop_item: true,
                                dim: false,
                                matched: true,
                                recommended_tag: h.reason_tag,
                                alt_count: carried,
                                sub_hint,
                            },
                        };
                    }
                } else {
                    by_name.insert(norm, merged.len());
                    merged.push(MergedHit {
                        score,
                        src: FloatSourceItem {
                            item: it,
                            is_desktop_item: true,
                            dim: false,
                            matched: true,
                            recommended_tag: h.reason_tag,
                            alt_count: h.alt_count,
                            sub_hint,
                        },
                    });
                }
            }

            for h in cached_pc_hits {
                let norm = h.item.name.trim().to_ascii_lowercase();
                if let Some(&existing_idx) = by_name.get(&norm) {
                    let prev = &mut merged[existing_idx];
                    prev.src.alt_count = prev.src.alt_count.saturating_add(h.alt_count.saturating_add(1));
                    if h.score > prev.score {
                        let carried = prev.src.alt_count;
                        *prev = MergedHit {
                            score: h.score,
                            src: FloatSourceItem {
                                item: h.item,
                                is_desktop_item: false,
                                dim: false,
                                matched: true,
                                recommended_tag: h.recommended_tag,
                                alt_count: carried,
                                sub_hint: h.sub_hint,
                            },
                        };
                    }
                } else {
                    by_name.insert(norm, merged.len());
                    merged.push(MergedHit {
                        score: h.score,
                        src: FloatSourceItem {
                            item: h.item,
                            is_desktop_item: false,
                            dim: false,
                            matched: true,
                            recommended_tag: h.recommended_tag,
                            alt_count: h.alt_count,
                            sub_hint: h.sub_hint,
                        },
                    });
                }
            }

            merged.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| b.src.is_desktop_item.cmp(&a.src.is_desktop_item))
                    .then_with(|| b.src.item.modified_unix.cmp(&a.src.item.modified_unix))
            });

            if let Some(first) = merged.first_mut() {
                if first.src.recommended_tag.is_empty() {
                    first.src.recommended_tag = "最佳匹配";
                }
            }
            for item in merged.iter_mut().skip(1) {
                if item.src.recommended_tag == "最佳匹配" {
                    item.src.recommended_tag = "";
                }
            }

            for entry in merged {
                if hero_items.len() < 6 {
                    hero_items.push(entry.src);
                } else if !entry.src.is_desktop_item {
                    if pc_extra.len() < 18 {
                        pc_extra.push(entry.src);
                    }
                } else {
                    match self.effective_col(&entry.src.item) {
                        ColumnKind::Tools | ColumnKind::Frequent => tools_items.push(entry.src),
                        ColumnKind::Games => games_items.push(entry.src),
                        ColumnKind::Files => files_items.push(entry.src),
                    }
                }
            }
        }

        self.sort_float_items(&mut tools_items);
        self.sort_float_items(&mut games_items);
        self.sort_float_items(&mut files_items);

        let mut clusters: Vec<FloatClusterInput<'_>> = Vec::new();
        if !pc_extra.is_empty() {
            clusters.push(FloatClusterInput {
                title: "全电脑",
                items: &pc_extra,
            });
        }
        clusters.push(FloatClusterInput {
            title: "工具",
            items: &tools_items,
        });
        clusters.push(FloatClusterInput {
            title: "游戏",
            items: &games_items,
        });
        clusters.push(FloatClusterInput {
            title: "文件",
            items: &files_items,
        });

        let preview_idx = self.preview_item.as_ref().and_then(|pv| {
            let pk = pv.path_key();
            hero_items
                .iter()
                .chain(pc_extra.iter())
                .chain(tools_items.iter())
                .chain(games_items.iter())
                .chain(files_items.iter())
                .position(|x| x.item.path_key() == pk)
        });
        let preview_is_desk = self
            .preview_item
            .as_ref()
            .map(|pv| self.items.iter().any(|i| i.path_key() == pv.path_key()))
            .unwrap_or(true);

        self.layout = compute_layout(
            dw,
            dh,
            self.search_w_spring.value,
            is_searching,
            &hero_items,
            &clusters,
            is_searching,
            preview_idx,
            preview_is_desk,
        );

        if let Some(sel) = self.selected_item {
            if sel >= self.layout.items.len() {
                self.selected_item = if self.layout.items.is_empty() {
                    None
                } else {
                    Some(0)
                };
            }
        }

        // Sync sliding chip indicator spring
        if let Some(active_chip) = self.layout.chips.iter().find(|c| c.filter == self.filter) {
            if self.chip_ind_w.value <= 1.0 {
                self.chip_ind_x.snap(active_chip.rect.x);
                self.chip_ind_w.snap(active_chip.rect.w);
            } else {
                self.chip_ind_x.set_target(active_chip.rect.x);
                self.chip_ind_w.set_target(active_chip.rect.w);
            }
        }

        // Update FLIP per-item springs & emit exiting ghosts
        let snap_immediately = !self.panel_visible && !self.animating_out;
        let mut seen_new = HashSet::with_capacity(self.layout.items.len());
        for it in &self.layout.items {
            let key = it.item.path_key();
            seen_new.insert(key.clone());
            if let Some(anim) = self.item_anims.get_mut(&key) {
                if snap_immediately {
                    anim.x.snap(it.icon_rect.x);
                    anim.y.snap(it.icon_rect.y);
                    anim.scale.snap(1.0);
                    anim.alpha.snap(1.0);
                    anim.stagger_delay = 0.0;
                } else {
                    anim.x.set_target(it.icon_rect.x);
                    anim.y.set_target(it.icon_rect.y);
                    anim.scale.set_target(1.0);
                    anim.alpha.set_target(1.0);
                    anim.stagger_delay = 0.0;
                }
            } else {
                let mut x = Spring::new_px(it.icon_rect.x, 0.92, 0.22);
                let mut y = Spring::new_px(
                    if snap_immediately {
                        it.icon_rect.y
                    } else {
                        it.icon_rect.y + 18.0
                    },
                    0.92,
                    0.22,
                );
                let mut scale = Spring::new(if snap_immediately { 1.0 } else { 0.84 }, 0.90, 0.20);
                let mut alpha = Spring::new(if snap_immediately { 1.0 } else { 0.0 }, 1.0, 0.18);
                x.set_target(it.icon_rect.x);
                y.set_target(it.icon_rect.y);
                scale.set_target(1.0);
                alpha.set_target(1.0);
                let stagger = if snap_immediately {
                    0.0
                } else {
                    ((it.col as f32 * 0.005) + (it.row as f32 * 0.009)).min(0.05)
                };
                self.item_anims.insert(
                    key,
                    ItemAnim {
                        x,
                        y,
                        scale,
                        alpha,
                        stagger_delay: stagger,
                    },
                );
            }
        }

        if !snap_immediately {
            for old in &old_items {
                let key = old.item.path_key();
                if !seen_new.contains(&key) {
                    if self.exiting_items.len() < 48 {
                        let (sx, sy, ss, sa) = self
                            .item_anims
                            .get(&key)
                            .map(|a| (a.x.value, a.y.value, a.scale.value, a.alpha.value))
                            .unwrap_or((old.icon_rect.x, old.icon_rect.y, 1.0, 1.0));
                        if sa > 0.05 {
                            let x = Spring::new_px(sx, 1.0, 0.16);
                            let mut y = Spring::new_px(sy, 1.0, 0.16);
                            y.set_target(sy + 14.0);
                            let mut scale = Spring::new(ss, 1.0, 0.16);
                            scale.set_target(0.84);
                            let mut alpha = Spring::new(sa, 1.0, 0.14);
                            alpha.set_target(0.0);
                            self.exiting_items.push(ExitingItemAnim {
                                item: old.item.clone(),
                                is_hero: old.is_hero,
                                x,
                                y,
                                icon_w: old.icon_rect.w,
                                label_w: old.label_rect.w,
                                label_h: old.label_rect.h,
                                scale,
                                alpha,
                            });
                        }
                    }
                }
            }
        }
        self.item_anims.retain(|k, _| seen_new.contains(k));
        let (_, _, pw, ph) = self.client_dip_size();
        let sig = (pw, ph, self.theme.is_dark, self.layout.items.is_empty());
        if sig != self.last_veil_sig {
            self.last_veil_sig = sig;
            self.veil_dirty = true;
        }
    }

    fn sync_veil_if_needed(&mut self) {
        if !self.veil_dirty {
            return;
        }
        let (dw, dh, _, _) = self.client_dip_size();
        let Some(pal) = &self.palette else {
            return;
        };
        let Some(d2d) = &mut self.d2d else {
            return;
        };
        let pr = self.layout.protect_rect;
        let protect = [(pr.x, pr.y, pr.w, pr.h)];
        let mut text_rects = Vec::with_capacity(self.layout.items.len() + 2);
        let sb = self.layout.search_box;
        text_rects.push((sb.x, sb.y, sb.w, sb.h));
        for it in &self.layout.items {
            let r = it.hit_rect;
            text_rects.push((r.x, r.y, r.w, r.h));
        }
        let bgra = build_veil_bgra(
            pal.grid.cols,
            pal.grid.rows,
            &pal.grid.rgb,
            &pal.grid.luma,
            &protect,
            &text_rects,
            self.theme,
            dw,
            dh,
        );
        d2d.upload_veil(pal.grid.cols, pal.grid.rows, &bgra);
        self.veil_dirty = false;
    }

    fn reload_desktop(&mut self) {
        let (items, desktop_path_set, extra_path_set) = load_all_items(&self.app_state);
        self.items = items;
        self.desktop_path_set = desktop_path_set;
        self.extra_path_set = extra_path_set;
        self.rebuild_desktop_index();
        if let Some(loader) = &self.icon_loader {
            let missing: Vec<PathBuf> = self
                .items
                .iter()
                .filter(|i| {
                    self.d2d
                        .as_ref()
                        .map(|d| !d.icons.contains_key(&i.path_key()))
                        .unwrap_or(true)
                })
                .map(|i| i.path.clone())
                .collect();
            if !missing.is_empty() {
                loader.request_icons(&missing, 128);
            }
        }
        self.sync_desktop_stage();
        self.desktop_dirty = false;
        self.rebuild_layout();
        self.invalidate();
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = msg.into();
        self.toast_alpha.set_target(1.0);
        self.last_frame = Instant::now();
        unsafe {
            let _ = SetTimer(self.hwnd, TIMER_TOAST, TOAST_DURATION_MS, None);
        }
        if self.panel_visible {
            self.invalidate();
        }
    }

    fn collect_external_paths(&mut self, paths: &[PathBuf]) {
        let mut added_names: Vec<String> = Vec::new();
        let mut already_in = false;
        for p in paths {
            if !p.exists() {
                continue;
            }
            let key = p.to_string_lossy().to_ascii_lowercase();
            if self.desktop_path_set.contains(&key) || self.extra_path_set.contains(&key) {
                already_in = true;
                continue;
            }
            if self.app_state.add_extra_path(p) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| p.to_string_lossy().to_string());
                added_names.push(name);
            }
        }
        if !added_names.is_empty() {
            let _ = self.app_state.save(&self.state_path);
            self.reload_desktop();
            if self.panel_visible {
                if added_names.len() == 1 {
                    self.show_toast(format!("已收到 Kori：{}（保留原位置）", added_names[0]));
                } else {
                    self.show_toast(format!("已收到 Kori：{} 项（保留原位置）", added_names.len()));
                }
            }
        } else if already_in && self.panel_visible {
            self.show_toast("已在 Kori 中，无需重复添加");
        }
    }

    fn reset_search_state(&mut self) {
        let (dw, _, _, _) = self.client_dip_size();
        let s = (dw / 2560.0).clamp(0.66, 1.0);
        self.query.clear();
        self.select_all = false;
        self.search_elapsed_us = 0;
        self.search_pruned_pct = 0;
        self.search_gen = self.search_gen.wrapping_add(1);
        self.last_dispatched_search = (String::new(), self.filter);
        self.async_pc_query.clear();
        self.async_pc_hits.clear();
        self.async_pc_elapsed_us = 0;
        self.async_pc_pruned_pct = 0;
        self.selected_item = None;
        self.explicit_selection = false;
        self.last_item_click = None;
        self.exiting_items.clear();
        self.search_w_spring.snap(420.0 * s);
    }

    fn show_panel_from(&mut self, from_hotcorner: bool) -> WindowOp {
        let (wx, wy, ww, wh, dpi) = compute_workarea_rect();
        let size_changed = (self.dpi - dpi).abs() > 0.5
            || self.layout.width <= 1.0
            || self.last_veil_sig.0 != ww as u32
            || self.last_veil_sig.1 != wh as u32;
        self.dpi = dpi;
        let dip_w = ww as f32 * 96.0 / dpi;
        let dip_h = wh as f32 * 96.0 / dpi;
        if let Some(d2d) = &mut self.d2d {
            d2d.resize(ww as u32, wh as u32, dpi);
        }
        self.pending_restore_mode = None;
        self.animating_out = false;
        self.launching_active = false;
        self.lbutton_down_on_panel = false;
        self.pressed = HitTarget::None;
        self.last_down_pos = None;
        self.panel_visible = false;
        self.reset_search_state();
        if self.last_wallpaper_check.elapsed() >= Duration::from_secs(30) || self.palette.is_none() {
            self.refresh_wallpaper_if_needed(false);
        }
        if self.desktop_dirty {
            self.reload_desktop();
        } else if size_changed || self.layout.items.is_empty() {
            self.rebuild_layout();
        }
        self.summon_origin = if from_hotcorner {
            match self.app_state.hot_corner {
                HotCorner::TopLeft => (24.0, 24.0),
                HotCorner::TopRight => (dip_w - 24.0, 24.0),
                HotCorner::Off => (dip_w * 0.5, dip_h * 0.45),
            }
        } else {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            let scale = dpi / 96.0;
            (
                ((pt.x - wx) as f32 / scale).clamp(0.0, dip_w),
                ((pt.y - wy) as f32 / scale).clamp(0.0, dip_h),
            )
        };

        if let Some(active_chip) = self.layout.chips.iter().find(|c| c.filter == self.filter) {
            self.chip_ind_x.snap(active_chip.rect.x);
            self.chip_ind_w.snap(active_chip.rect.w);
        }
        self.panel_visible = true;
        self.search_focused = true;
        self.caret_visible = true;
        self.select_all = false;
        self.shown_at = Instant::now();
        self.last_frame = Instant::now();
        if self.entrance_spring.value <= 0.02 {
            self.entrance_spring.snap(0.0);
        }
        self.entrance_spring.configure(1.0, 0.17);
        self.entrance_spring.set_target(1.0);
        WindowOp::Show {
            wx,
            wy,
            ww,
            wh,
            minimize_others: self.app_state.auto_minimize_others,
            stage_hwnd: self
                .desktop_stage
                .as_ref()
                .map(|s| s.hwnd().0 as isize)
                .unwrap_or(0),
        }
    }

    fn begin_launch_handoff(&mut self, path: &Path) -> (usize, isize) {
        self.record_launch_usage(path);
        self.launch_gen = self.launch_gen.wrapping_add(1).max(1);
        self.launching_active = true;
        self.drag = DragInteraction::None;
        self.pressed = HitTarget::None;
        self.last_item_click = None;
        self.preview_item = None;
        self.preview_text = None;
        let stage_hwnd = self
            .desktop_stage
            .as_ref()
            .map(|s| s.hwnd().0 as isize)
            .unwrap_or(0);
        (self.launch_gen, stage_hwnd)
    }

    fn hide_panel(&mut self) {
        self.hide_panel_with(RestoreMode::Dismissed);
    }

    fn hide_panel_with(&mut self, mode: RestoreMode) {
        self.hide_panel_with_speed(mode, 0.11);
    }

    fn hide_panel_with_speed(&mut self, mode: RestoreMode, half_time: f32) {
        if !self.panel_visible || self.animating_out {
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_LONG_PRESS);
            let _ = KillTimer(self.hwnd, TIMER_CARET);
        }
        self.launching_active = false;
        self.lbutton_down_on_panel = false;
        self.pressed = HitTarget::None;
        self.last_down_pos = None;
        self.select_all = false;
        self.preview_item = None;
        self.preview_text = None;
        self.drag = DragInteraction::None;
        self.last_item_click = None;
        self.hover = HitTarget::None;
        self.hovered_lift_spring.set_target(0.0);
        self.prev_hovered_lift_spring.set_target(0.0);
        self.focus_alpha.set_target(0.0);
        self.block_x_spring.set_target(0.0);
        self.block_y_spring.set_target(0.0);
        self.bloom_alpha_spring.set_target(0.0);
        self.pending_restore_mode = Some(mode);
        self.animating_out = true;
        self.last_frame = Instant::now();
        self.entrance_spring.configure(1.0, half_time);
        self.entrance_spring.set_target(0.0);
    }

    fn hide_immediately_for_drag(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_LONG_PRESS);
            let _ = KillTimer(self.hwnd, TIMER_CARET);
        }
        self.lbutton_down_on_panel = false;
        self.pressed = HitTarget::None;
        self.last_down_pos = None;
        self.select_all = false;
        self.preview_item = None;
        self.preview_text = None;
        self.drag = DragInteraction::None;
        self.last_item_click = None;
        self.animating_out = false;
        self.pending_restore_mode = None;
        self.panel_visible = false;
        self.focus_alpha.snap(0.0);
        self.entrance_spring.snap(0.0);
        self.bloom_alpha_spring.snap(0.0);
    }

    fn toggle_panel(&mut self, from_hotcorner: bool) -> Option<WindowOp> {
        if self.panel_visible && !self.animating_out {
            self.hide_panel();
            None
        } else {
            Some(self.show_panel_from(from_hotcorner))
        }
    }

    fn cycle_filter(&mut self, delta: isize) {
        let len = FloatFilter::ALL.len() as isize;
        let cur = FloatFilter::ALL
            .iter()
            .position(|&f| f == self.filter)
            .unwrap_or(0) as isize;
        let next = ((cur + delta).rem_euclid(len)) as usize;
        self.filter = FloatFilter::ALL[next];
        self.selected_item = None;
        self.explicit_selection = false;
        self.last_item_click = None;
        self.rebuild_layout();
        self.last_frame = Instant::now();
        self.invalidate();
    }

    fn update_hover(&mut self, new_hover: HitTarget) {
        if new_hover == self.hover {
            return;
        }
        if let HitTarget::Item(old_idx) = self.hover {
            self.prev_hovered = Some(old_idx);
            self.prev_hovered_lift_spring
                .snap(self.hovered_lift_spring.value);
            self.prev_hovered_lift_spring.set_target(0.0);
        }
        self.hover = new_hover;
        if let HitTarget::Item(idx) = new_hover {
            self.hovered_lift_spring.snap(0.0);
            self.hovered_lift_spring.set_target(1.0);
            if let Some(it) = self.layout.items.get(idx) {
                let tx = it.cx;
                let ty = it.hit_rect.y + it.hit_rect.h;
                if self.focus_alpha.value < 0.08 {
                    self.focus_x.snap(tx);
                    self.focus_y.snap(ty);
                } else {
                    self.focus_x.set_target(tx);
                    self.focus_y.set_target(ty);
                }
                self.focus_alpha.set_target(1.0);
            }
        } else {
            self.hovered_lift_spring.set_target(0.0);
            self.focus_alpha.set_target(0.0);
        }
        self.last_frame = Instant::now();
        self.invalidate();
    }

    fn handle_reorder_move(&mut self, x: f32, y: f32, force_swap: bool) {
        let DragInteraction::Reordering {
            ref key,
            ref item,
            is_hero: drag_is_hero,
            cursor_x,
            cursor_y,
            drop_slot_rect,
            last_swap,
            ..
        } = self.drag
        else {
            return;
        };

        let _ = (cursor_x, cursor_y, drop_slot_rect);
        let drag_key = key.clone();
        let drag_item = item.clone();
        let drag_path = item.path.clone();
        let can_swap = force_swap || last_swap.elapsed() >= Duration::from_millis(85);

        // Determine target zone (Hero vs Tools / Games / Files) with vertical hysteresis when already in Hero.
        let hero_bottom = if drag_is_hero {
            self.layout.hero_zone_bottom + 14.0
        } else {
            self.layout.hero_zone_bottom
        };
        let target_in_hero = y < hero_bottom && self.query.trim().is_empty();
        let mut target_col: Option<ColumnKind> = None;
        let mut matched_cluster_idx: Option<i32> = None;
        if !target_in_hero {
            let mut matched_cluster: Option<(i32, &'static str)> = None;
            for &(cidx, title, rect) in &self.layout.cluster_zones {
                if rect.contains(x, y) {
                    matched_cluster = Some((cidx, title));
                    break;
                }
            }
            // If cursor is in blank margin below Hero (e.g. bottom edge below last cluster), pick nearest cluster.
            if matched_cluster.is_none() {
                let mut best_d = f32::MAX;
                for &(cidx, title, rect) in &self.layout.cluster_zones {
                    let cy_z = rect.y + rect.h * 0.5;
                    let cx_z = rect.x + rect.w * 0.5;
                    let d = (y - cy_z).abs() + (x - cx_z).abs() * 0.25;
                    if d < best_d {
                        best_d = d;
                        matched_cluster = Some((cidx, title));
                    }
                }
            }
            if let Some((cidx, title)) = matched_cluster {
                matched_cluster_idx = Some(cidx);
                target_col = match title {
                    "工具" => Some(ColumnKind::Tools),
                    "游戏" => Some(ColumnKind::Games),
                    "文件" => Some(ColumnKind::Files),
                    _ => None,
                };
            }
        }

        // Find target slot for magnetic live-reorder.
        // In the Hero band, map cursor X across the entire horizontal Hero span so dragging to the far
        // right edge always targets the rightmost Hero slot without radial distance cutoff.
        let mut best_target: Option<(usize, f32)> = None;
        if target_in_hero {
            let mut first_hero: Option<(usize, f32)> = None;
            let mut last_hero: Option<(usize, f32)> = None;
            let mut nearest_hero: Option<(usize, f32)> = None;
            for it in &self.layout.items {
                if !it.is_hero {
                    continue;
                }
                if first_hero.map(|(_, cx)| it.cx < cx).unwrap_or(true) {
                    first_hero = Some((it.item_index, it.cx));
                }
                if last_hero.map(|(_, cx)| it.cx > cx).unwrap_or(true) {
                    last_hero = Some((it.item_index, it.cx));
                }
                let dx = (it.cx - x).abs();
                if nearest_hero.map(|(_, bd)| dx < bd).unwrap_or(true) {
                    nearest_hero = Some((it.item_index, dx));
                }
            }
            let chosen = match (first_hero, last_hero, nearest_hero) {
                (Some((f_idx, f_cx)), Some((l_idx, l_cx)), Some((n_idx, _))) => {
                    if x <= f_cx {
                        Some((f_idx, (f_cx - x).abs()))
                    } else if x >= l_cx {
                        Some((l_idx, (l_cx - x).abs()))
                    } else {
                        Some((n_idx, (self.layout.items[n_idx].cx - x).abs()))
                    }
                }
                _ => None,
            };
            if let Some((c_idx, dist)) = chosen {
                if self.layout.items[c_idx].item.path_key() != drag_key {
                    best_target = Some((c_idx, dist));
                }
            }
        } else {
            for it in &self.layout.items {
                if it.item.path_key() == drag_key {
                    continue;
                }
                let d = (it.cx - x).hypot(it.cy - y);
                let threshold = if it.is_hero { 92.0 } else { 58.0 };
                if d <= threshold && best_target.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best_target = Some((it.item_index, d));
                }
            }
            // Blank-space cluster drag snapping: if cursor is in blank margin / row-end inside
            // a cluster without touching neighbor icons, snap cleanly to that row's start/end or
            // cluster start/end instead of leaving the drag unreactive.
            if best_target.is_none() {
                if let Some(target_cidx) = matched_cluster_idx {
                    let cluster_items: Vec<&crate::layout::FloatItemLayout> = self
                        .layout
                        .items
                        .iter()
                        .filter(|it| {
                            !it.is_hero
                                && it.cluster_idx == target_cidx
                                && it.item.path_key() != drag_key
                        })
                        .collect();
                    if !cluster_items.is_empty() {
                        let row_items: Vec<&crate::layout::FloatItemLayout> = cluster_items
                            .iter()
                            .copied()
                            .filter(|it| (it.cy - y).abs() <= 52.0)
                            .collect();
                        let picked = if !row_items.is_empty() {
                            let leftmost = row_items.iter().min_by(|a, b| a.cx.total_cmp(&b.cx)).copied();
                            let rightmost = row_items.iter().max_by(|a, b| a.cx.total_cmp(&b.cx)).copied();
                            match (leftmost, rightmost) {
                                (Some(l), Some(_r)) if x <= l.cx => Some(l),
                                (Some(_), Some(r)) if x >= r.cx => Some(r),
                                _ => row_items
                                    .iter()
                                    .min_by(|a, b| (a.cx - x).abs().total_cmp(&(b.cx - x).abs()))
                                    .copied(),
                            }
                        } else {
                            let min_cy = cluster_items.iter().map(|it| it.cy).fold(f32::MAX, f32::min);
                            let max_cy = cluster_items.iter().map(|it| it.cy).fold(f32::MIN, f32::max);
                            if y > max_cy {
                                cluster_items.last().copied()
                            } else if y < min_cy {
                                cluster_items.first().copied()
                            } else {
                                cluster_items
                                    .iter()
                                    .min_by(|a, b| {
                                        (a.cx - x)
                                            .hypot(a.cy - y)
                                            .total_cmp(&(b.cx - x).hypot(b.cy - y))
                                    })
                                    .copied()
                            }
                        };
                        if let Some(t) = picked {
                            best_target = Some((t.item_index, (t.cx - x).hypot(t.cy - y)));
                        }
                    }
                }
            }
        }

        let new_drop_rect = best_target
            .and_then(|(i, _)| self.layout.items.get(i).map(|t| t.hit_rect))
            .or_else(|| {
                self.layout
                    .items
                    .iter()
                    .find(|t| t.item.path_key() == drag_key)
                    .map(|t| t.hit_rect)
            });
        if let DragInteraction::Reordering {
            cursor_x,
            cursor_y,
            drop_slot_rect,
            ..
        } = &mut self.drag
        {
            *cursor_x = x;
            *cursor_y = y;
            *drop_slot_rect = new_drop_rect;
        }

        let mut layout_changed = false;
        if can_swap && self.query.trim().is_empty() {
            if target_in_hero
                && best_target.is_none()
                && !self.app_state.is_hero_pinned(&drag_key)
                && self.filter == FloatFilter::All
            {
                self.seed_custom_order_from_layout();
                self.seed_hero_paths_from_layout();
                self.app_state.set_hero_pinned(&drag_path, true);
                if self.app_state.hero_paths.len() > 8 {
                    self.app_state.hero_paths.truncate(8);
                }
                layout_changed = true;
            }
            if let Some(col) = target_col {
                if self.app_state.is_hero_pinned(&drag_key) || self.effective_col(&drag_item) != col {
                    self.seed_custom_order_from_layout();
                    self.seed_hero_paths_from_layout();
                    self.app_state.set_hero_pinned(&drag_path, false);
                    self.app_state.set_column_override(&drag_path, col);
                    layout_changed = true;
                }
            }

            if let Some((t_idx, _)) = best_target {
                if let Some(target_it) = self.layout.items.get(t_idx).cloned() {
                    let target_key = target_it.item.path_key();
                    if target_key != drag_key {
                        self.seed_custom_order_from_layout();
                        self.seed_hero_paths_from_layout();
                        move_key_to_target(&mut self.app_state.custom_order, &drag_key, &target_key);
                        if target_it.is_hero && self.filter == FloatFilter::All {
                            if !self.app_state.is_hero_pinned(&drag_key) {
                                self.app_state.set_hero_pinned(&drag_path, true);
                            }
                            move_key_to_target(&mut self.app_state.hero_paths, &drag_key, &target_key);
                            if self.app_state.hero_paths.len() > 8 {
                                self.app_state.hero_paths.truncate(8);
                            }
                        }
                        layout_changed = true;
                    }
                }
            }
        }

        if layout_changed {
            if let DragInteraction::Reordering {
                last_swap, is_hero, ..
            } = &mut self.drag
            {
                *last_swap = Instant::now();
                *is_hero = target_in_hero;
            }
            self.rebuild_layout();
            if let Some(new_idx) = self
                .layout
                .items
                .iter()
                .position(|it| it.item.path_key() == drag_key)
            {
                self.selected_item = Some(new_idx);
                self.explicit_selection = true;
            }
        }
        self.last_frame = Instant::now();
        self.invalidate();
    }

    fn step_and_render_vsync(&mut self) -> Option<WindowOp> {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        let sw_moving = self.search_w_spring.step(dt);
        self.entrance_spring.step(dt);
        self.press_spring.step(dt);
        self.hovered_lift_spring.step(dt);
        self.prev_hovered_lift_spring.step(dt);
        self.block_x_spring.step(dt);
        self.block_y_spring.step(dt);
        self.bloom_x_spring.step(dt);
        self.bloom_y_spring.step(dt);
        self.bloom_alpha_spring.step(dt);
        self.chip_ind_x.step(dt);
        self.chip_ind_w.step(dt);
        self.focus_x.step(dt);
        self.focus_y.step(dt);
        self.focus_alpha.step(dt);
        self.toast_alpha.step(dt);

        for anim in self.item_anims.values_mut() {
            if anim.stagger_delay > 0.0 {
                anim.stagger_delay = (anim.stagger_delay - dt).max(0.0);
                continue;
            }
            anim.x.step(dt);
            anim.y.step(dt);
            anim.scale.step(dt);
            anim.alpha.step(dt);
        }

        for ex in &mut self.exiting_items {
            ex.x.step(dt);
            ex.y.step(dt);
            ex.scale.step(dt);
            ex.alpha.step(dt);
        }
        self.exiting_items.retain(|ex| ex.alpha.value > 0.02);

        if sw_moving {
            let (dw, _, _, _) = self.client_dip_size();
            let s = (dw / 2560.0).clamp(0.66, 1.0);
            let max_sw = ((dw - 120.0) * 0.56).max(360.0);
            let sw = self.search_w_spring.value.clamp(320.0, max_sw);
            let sx = ((dw - sw) * 0.5).round();
            let sb = &mut self.layout.search_box;
            sb.x = sx;
            sb.w = sw;
            if !self.query.trim().is_empty() {
                let clear_s = (24.0 * s).clamp(20.0, 26.0);
                self.layout.search_clear_btn.x = sb.x + sb.w - clear_s - 14.0;
            }
            if (self.layout.chips_box.y - sb.y).abs() < sb.h {
                let target_chips_x = sb.x + sb.w + 24.0 * s;
                let dx_chips = target_chips_x - self.layout.chips_box.x;
                self.layout.chips_box.x = target_chips_x;
                for chip in &mut self.layout.chips {
                    chip.rect.x += dx_chips;
                }
                if let Some(active_chip) = self.layout.chips.iter().find(|c| c.filter == self.filter) {
                    self.chip_ind_x.snap(active_chip.rect.x);
                }
            }
        }

        if self.animating_out
            && self.entrance_spring.is_settled()
            && self.entrance_spring.value <= 0.01
        {
            self.animating_out = false;
            self.panel_visible = false;
            if !self.query.is_empty() || !self.exiting_items.is_empty() {
                self.reset_search_state();
                self.rebuild_layout();
            }
            return Some(WindowOp::Hide {
                restore_mode: self.pending_restore_mode.take(),
            });
        }

        self.paint();
        None
    }

    fn invalidate(&self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd, None, false);
        }
    }

    fn paint(&mut self) {
        if self.d2d.is_none() {
            match D2dContext::new() {
                Ok(mut ctx) => {
                    let (_, _, pw, ph) = self.client_dip_size();
                    let _ = ctx.ensure_target(self.hwnd, pw, ph, self.dpi);
                    self.d2d = Some(ctx);
                }
                Err(_) => return,
            }
        }
        let (_, _, pw, ph) = self.client_dip_size();
        let ready = self
            .d2d
            .as_mut()
            .map(|d| d.ensure_target(self.hwnd, pw, ph, self.dpi))
            .unwrap_or(false);
        if !ready {
            return;
        }
        self.drain_icons();
        self.sync_veil_if_needed();
        if let Some(d2d) = &mut self.d2d {
            d2d.sync_theme_bitmaps(self.theme);
        }

        self.frame_poses.clear();
        for it in &self.layout.items {
            if let Some(a) = self.item_anims.get(&it.item.path_key()) {
                self.frame_poses.push(AnimatedItemPose {
                    x: a.x.value,
                    y: a.y.value,
                    scale: a.scale.value,
                    alpha: a.alpha.value,
                });
            } else {
                self.frame_poses.push(AnimatedItemPose {
                    x: it.icon_rect.x,
                    y: it.icon_rect.y,
                    scale: 1.0,
                    alpha: 1.0,
                });
            }
        }

        let exiting_poses: Vec<ExitingItemPose> = self
            .exiting_items
            .iter()
            .map(|ex| ExitingItemPose {
                item: ex.item.clone(),
                is_hero: ex.is_hero,
                x: ex.x.value,
                y: ex.y.value,
                icon_w: ex.icon_w,
                label_w: ex.label_w,
                label_h: ex.label_h,
                scale: ex.scale.value,
                alpha: ex.alpha.value,
            })
            .collect();

        let drag_overlay = match &self.drag {
            DragInteraction::Reordering {
                key,
                item,
                is_hero,
                icon_size,
                cursor_x,
                cursor_y,
                drop_slot_rect,
                ..
            } => Some(DragOverlayState {
                item_key: key.clone(),
                item: item.clone(),
                is_hero: *is_hero,
                cursor_x: *cursor_x,
                cursor_y: *cursor_y,
                icon_size: *icon_size,
                drop_slot_rect: *drop_slot_rect,
            }),
            _ => None,
        };

        let model = PaintModel {
            theme: self.theme,
            theme_mode: self.app_state.theme_mode,
            layout: &self.layout,
            active_filter: self.filter,
            desktop_count: self.items.len(),
            pc_indexed_count: self.pc_index.indexed_count(),
            pc_scan_done: self.pc_index.is_scan_done(),
            query: &self.query,
            search_focused: self.search_focused,
            caret_visible: self.caret_visible,
            select_all: self.select_all,
            search_elapsed_us: self.search_elapsed_us,
            search_pruned_pct: self.search_pruned_pct,
            hover: self.hover,
            pressed: self.pressed,
            press_scale: self.press_spring.value,
            hovered_lift: self.hovered_lift_spring.value,
            prev_hovered: self.prev_hovered,
            prev_hovered_lift: self.prev_hovered_lift_spring.value,
            selected_item: self.selected_item,
            clean_desktop: self.app_state.clean_desktop,
            desktop_visible_set: &self.desktop_visible_set,
            now_unix: now_unix(),
            preview_item: self.preview_item.as_ref(),
            preview_text: self.preview_text.as_deref(),
            entrance_raw: self.entrance_spring.value,
            animating_out: self.animating_out,
            summon_origin: self.summon_origin,
            block_offset: (self.block_x_spring.value, self.block_y_spring.value),
            bloom_pos: (self.bloom_x_spring.value, self.bloom_y_spring.value),
            bloom_alpha: self.bloom_alpha_spring.value,
            item_poses: &self.frame_poses,
            exiting_items: &exiting_poses,
            chip_indicator: (self.chip_ind_x.value, self.chip_ind_w.value),
            focus_label_pose: (
                self.focus_x.value,
                self.focus_y.value,
                self.focus_alpha.value,
            ),
            drag_state: drag_overlay.as_ref(),
            toast: if self.toast_alpha.value > 0.01 && !self.toast_text.is_empty() {
                Some((self.toast_text.as_str(), self.toast_alpha.value))
            } else {
                None
            },
        };
        if let Some(d2d) = &self.d2d {
            render_frame(d2d, &model);
        }
    }

    fn drain_icons(&mut self) {
        let Some(loader) = &self.icon_loader else {
            return;
        };
        let icons = loader.take_icons();
        let previews = loader.take_previews();

        for img in &icons {
            if let Some(stage) = &self.desktop_stage {
                stage.upload_icon(img);
            }
        }
        if let Some(d2d) = &mut self.d2d {
            for img in &icons {
                d2d.upload_icon(img);
            }
            for img in &previews {
                d2d.upload_preview(img);
            }
        }
    }

    fn toggle_clean_desktop(&mut self) {
        self.app_state.clean_desktop = !self.app_state.clean_desktop;
        self.icon_guard.set_hidden(self.app_state.clean_desktop);
        let _ = self.app_state.save(&self.state_path);
        self.sync_desktop_stage();
        self.invalidate();
    }

    fn toggle_auto_minimize(&mut self) {
        self.app_state.auto_minimize_others = !self.app_state.auto_minimize_others;
        let _ = self.app_state.save(&self.state_path);
    }

    fn cycle_theme_mode(&mut self) {
        self.app_state.theme_mode = self.app_state.theme_mode.next();
        self.theme = resolve_theme(self.app_state.theme_mode, self.palette.as_ref());
        self.veil_dirty = true;
        let _ = self.app_state.save(&self.state_path);
        self.sync_desktop_stage();
        self.invalidate();
    }

    fn cycle_hot_corner(&mut self) {
        self.app_state.hot_corner = match self.app_state.hot_corner {
            HotCorner::TopLeft => HotCorner::TopRight,
            HotCorner::TopRight => HotCorner::Off,
            HotCorner::Off => HotCorner::TopLeft,
        };
        if let Some(hc) = &self.hot_corner {
            hc.set_corner(self.app_state.hot_corner);
        }
        let _ = self.app_state.save(&self.state_path);
    }

    fn toggle_pin(&mut self, item: &DesktopItem) {
        self.app_state.toggle_pin(&item.path);
        let _ = self.app_state.save(&self.state_path);
        self.reload_desktop();
    }

    fn toggle_desktop_visible(&mut self, path: &std::path::Path) {
        self.app_state.toggle_desktop_visible(path);
        let _ = self.app_state.save(&self.state_path);
        self.sync_desktop_stage();
        self.desktop_dirty = false;
        self.rebuild_layout();
        self.invalidate();
    }

    fn open_preview(&mut self, item: DesktopItem) {
        self.preview_text = None;
        if let Some(d2d) = &mut self.d2d {
            d2d.preview_bitmap = None;
        }
        if !item.is_dir && item.category == ItemCategory::Document && item.size_bytes <= 256 * 1024 {
            if let Ok(bytes) = std::fs::read(&item.path) {
                if let Ok(txt) = std::str::from_utf8(&bytes) {
                    let snippet: String = txt.chars().take(1200).collect();
                    self.preview_text = Some(snippet);
                }
            }
        }
        if self.preview_text.is_none() {
            if let Some(loader) = &self.icon_loader {
                loader.request_preview(item.path.clone(), 512);
            }
        }
        self.preview_item = Some(item);
        self.rebuild_layout();
        self.invalidate();
    }

    fn dip_from_lparam(&self, lparam: LPARAM) -> (f32, f32) {
        let px = (lparam.0 & 0xFFFF) as i16 as f32;
        let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi / 96.0;
        (px / scale, py / scale)
    }

    fn navigate_arrow(&mut self, vk: u16) {
        if self.layout.items.is_empty() || self.preview_item.is_some() {
            return;
        }
        let Some(cur_idx) = self.selected_item else {
            self.selected_item = Some(0);
            self.explicit_selection = true;
            self.last_frame = Instant::now();
            self.invalidate();
            return;
        };
        self.explicit_selection = true;
        let Some(cur) = self.layout.items.get(cur_idx) else {
            return;
        };

        let mut best: Option<usize> = None;
        let mut best_score = f32::MAX;
        for it in &self.layout.items {
            if it.item_index == cur_idx {
                continue;
            }
            let dx = it.cx - cur.cx;
            let dy = it.cy - cur.cy;
            let in_dir = match vk {
                x if x == VK_LEFT.0 => dx < -8.0 && dy.abs() < 86.0,
                x if x == VK_RIGHT.0 => dx > 8.0 && dy.abs() < 86.0,
                x if x == VK_UP.0 => dy < -14.0,
                x if x == VK_DOWN.0 => dy > 14.0,
                _ => false,
            };
            if !in_dir {
                continue;
            }
            let score = if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                dx.abs() + dy.abs() * 2.4
            } else {
                dy.abs() + dx.abs() * 1.45
            };
            if score < best_score {
                best_score = score;
                best = Some(it.item_index);
            }
        }

        // Fall back to previous/next sequential item when Left/Right hits row edge
        if best.is_none() && (vk == VK_LEFT.0 || vk == VK_RIGHT.0) {
            if vk == VK_LEFT.0 && cur_idx > 0 {
                best = Some(cur_idx - 1);
            } else if vk == VK_RIGHT.0 && cur_idx + 1 < self.layout.items.len() {
                best = Some(cur_idx + 1);
            }
        }

        if let Some(next) = best {
            self.selected_item = Some(next);
            self.explicit_selection = true;
            self.last_frame = Instant::now();
            self.invalidate();
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => LRESULT(0),
        WM_PAINT => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if !ctrl.needs_animation() {
                            ctrl.paint();
                        }
                    }
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if let Some(d2d) = &mut ctrl.d2d {
                            d2d.resize(w, h, ctrl.dpi);
                        }
                        ctrl.rebuild_layout();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = &*(lparam.0 as *const RECT);
            let op = WindowOp::MoveResize {
                x: suggested.left,
                y: suggested.top,
                w: suggested.right - suggested.left,
                h: suggested.bottom - suggested.top,
            };
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.dpi = new_dpi.max(96.0);
                    }
                }
            });
            apply_window_op(hwnd, op);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.refresh_wallpaper_if_needed(true);
                        if ctrl.panel_visible {
                            ctrl.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID {
                let op = CTRL.with(|slot| {
                    slot.try_borrow_mut()
                        .ok()
                        .and_then(|mut g| g.as_mut().and_then(|c| c.toggle_panel(false)))
                });
                if let Some(op) = op {
                    apply_window_op(hwnd, op);
                }
            }
            LRESULT(0)
        }
        WM_APP_DESKTOP_RCLICK => {
            let sx = wparam.0 as i32;
            let sy = lparam.0 as i32;
            let menu_info = CTRL.with(|slot| {
                slot.try_borrow_mut().ok().and_then(|mut guard| {
                    guard.as_mut().and_then(|ctrl| {
                        if ctrl.panel_visible || ctrl.context_menu_open {
                            return None;
                        }
                        ctrl.context_menu_open = true;
                        Some((
                            ctrl.app_state.theme_mode.label(),
                            ctrl.app_state.clean_desktop,
                            ctrl.app_state.has_custom_order(),
                            ctrl.app_state.has_reset_backup(),
                        ))
                    })
                })
            });
            if let Some((theme_label, clean, has_custom, can_undo)) = menu_info {
                let res = show_native_desktop_background_menu(
                    hwnd,
                    sx,
                    sy,
                    theme_label,
                    clean,
                    has_custom,
                    can_undo,
                    true,
                );
                let picked_paths: Vec<PathBuf> = match res {
                    DesktopBgMenuResult::AddFiles => pick_external_files(hwnd),
                    DesktopBgMenuResult::AddFolder => {
                        pick_external_folder(hwnd).into_iter().collect()
                    }
                    _ => Vec::new(),
                };
                let op = CTRL.with(|slot| {
                    let Ok(mut guard) = slot.try_borrow_mut() else {
                        return None;
                    };
                    let ctrl = guard.as_mut()?;
                    ctrl.context_menu_open = false;
                    match res {
                        DesktopBgMenuResult::OpenKori => ctrl.toggle_panel(false),
                        DesktopBgMenuResult::AddFiles | DesktopBgMenuResult::AddFolder => {
                            ctrl.collect_external_paths(&picked_paths);
                            None
                        }
                        DesktopBgMenuResult::ToggleTheme => {
                            ctrl.cycle_theme_mode();
                            None
                        }
                        DesktopBgMenuResult::ToggleCleanDesktop => {
                            ctrl.toggle_clean_desktop();
                            None
                        }
                        DesktopBgMenuResult::ResetOrder => {
                            ctrl.app_state.reset_custom_order();
                            let _ = ctrl.app_state.save(&ctrl.state_path);
                            ctrl.sync_desktop_stage();
                            ctrl.rebuild_layout();
                            None
                        }
                        DesktopBgMenuResult::UndoResetOrder => {
                            if ctrl.app_state.undo_reset_custom_order() {
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                ctrl.sync_desktop_stage();
                                ctrl.rebuild_layout();
                            }
                            None
                        }
                        DesktopBgMenuResult::ExecutedNative => {
                            ctrl.refresh_wallpaper_if_needed(false);
                            ctrl.reload_desktop();
                            None
                        }
                        DesktopBgMenuResult::None => None,
                    }
                });
                if let Some(op) = op {
                    apply_window_op(hwnd, op);
                }
            }
            LRESULT(0)
        }
        WM_APP_TOGGLE_PANEL => {
            let op = CTRL.with(|slot| {
                slot.try_borrow_mut()
                    .ok()
                    .and_then(|mut g| g.as_mut().and_then(|c| c.toggle_panel(false)))
            });
            if let Some(op) = op {
                apply_window_op(hwnd, op);
            }
            LRESULT(0)
        }
        WM_APP_HOTCORNER => {
            let op = CTRL.with(|slot| {
                slot.try_borrow_mut().ok().and_then(|mut g| {
                    g.as_mut().and_then(|c| {
                        if !c.panel_visible && (c.game_mode || is_game_or_fullscreen_foreground()) {
                            return None;
                        }
                        c.toggle_panel(true)
                    })
                })
            });
            if let Some(op) = op {
                apply_window_op(hwnd, op);
            }
            LRESULT(0)
        }
        WM_APP_STAGE_SYNC => {
            if wparam.0 == 1 {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.reload_desktop();
                        }
                    }
                });
            } else if wparam.0 == 2 && lparam.0 != 0 {
                let boxed = Box::from_raw(lparam.0 as *mut (i32, i32));
                let (nx, ny) = *boxed;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.app_state.stage_origin = Some((nx, ny));
                            let _ = ctrl.app_state.save(&ctrl.state_path);
                        }
                    }
                });
            } else if wparam.0 == 3 && lparam.0 != 0 {
                let boxed = Box::from_raw(lparam.0 as *mut (PathBuf, PathBuf));
                let (path_a, path_b) = *boxed;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            let ka = path_a.to_string_lossy();
                            let kb = path_b.to_string_lossy();
                            let pos_a = ctrl
                                .app_state
                                .desktop_visible_paths
                                .iter()
                                .position(|p| p.eq_ignore_ascii_case(&ka));
                            let pos_b = ctrl
                                .app_state
                                .desktop_visible_paths
                                .iter()
                                .position(|p| p.eq_ignore_ascii_case(&kb));
                            if let (Some(ia), Some(ib)) = (pos_a, pos_b) {
                                ctrl.app_state.desktop_visible_paths.swap(ia, ib);
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                            }
                        }
                    }
                });
            } else if wparam.0 == 5 && lparam.0 != 0 {
                let boxed = Box::from_raw(lparam.0 as *mut Vec<(String, i32, i32)>);
                let pairs = *boxed;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.app_state.stage_positions.clear();
                            for (k, c, r) in pairs {
                                ctrl.app_state.stage_positions.insert(k, (c, r));
                            }
                            let _ = ctrl.app_state.save(&ctrl.state_path);
                        }
                    }
                });
            } else if wparam.0 == 4 && lparam.0 != 0 {
                let boxed = Box::from_raw(lparam.0 as *mut PathBuf);
                let path = *boxed;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.app_state.remove_path(&path);
                            let _ = ctrl.app_state.save(&ctrl.state_path);
                            ctrl.pc_index
                                .remove_path(&path.to_string_lossy().to_ascii_lowercase());
                            ctrl.reload_desktop();
                        }
                    }
                });
            } else if lparam.0 != 0 {
                let boxed = Box::from_raw(lparam.0 as *mut (bool, PathBuf));
                let (is_vis_toggle, path) = *boxed;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if wparam.0 >= 10 {
                                if let Some(&col) = ColumnKind::ALL.get(wparam.0 - 10) {
                                    ctrl.app_state.set_column_override(&path, col);
                                    let _ = ctrl.app_state.save(&ctrl.state_path);
                                    ctrl.reload_desktop();
                                }
                            } else if is_vis_toggle {
                                ctrl.toggle_desktop_visible(&path);
                            } else {
                                ctrl.app_state.toggle_pin(&path);
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                ctrl.reload_desktop();
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_DESKTOP_CHANGED => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if ctrl.panel_visible {
                            ctrl.reload_desktop();
                        } else {
                            ctrl.desktop_dirty = true;
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_LAUNCH_READY => {
            let gen = wparam.0;
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if ctrl.panel_visible
                            && !ctrl.animating_out
                            && ctrl.launching_active
                            && ctrl.launch_gen == gen
                        {
                            ctrl.hide_panel_with_speed(RestoreMode::ForLaunch, 0.09);
                        } else {
                            ctrl.launching_active = false;
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_GAME_HIDE => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if ctrl.panel_visible && !ctrl.animating_out {
                            ctrl.hide_panel_with_speed(RestoreMode::ForLaunch, 0.08);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_ICON_READY | WM_APP_PREVIEW_READY => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.drain_icons();
                        if ctrl.panel_visible {
                            ctrl.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_SEARCH_READY => {
            let gen = wparam.0;
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if gen == ctrl.search_gen && !ctrl.query.trim().is_empty() {
                            if let Some((q, pc_out)) = ctrl.pc_index.take_async_result(gen) {
                                if !pc_out.hits.is_empty() {
                                    if let Some(loader) = &ctrl.icon_loader {
                                        let missing: Vec<PathBuf> = pc_out
                                            .hits
                                            .iter()
                                            .filter(|h| {
                                                ctrl.d2d
                                                    .as_ref()
                                                    .map(|d| !d.icons.contains_key(&h.item.path_key()))
                                                    .unwrap_or(true)
                                            })
                                            .map(|h| h.item.path.clone())
                                            .collect();
                                        if !missing.is_empty() {
                                            loader.request_icons(&missing, 128);
                                        }
                                    }
                                }
                                ctrl.async_pc_query = q;
                                ctrl.async_pc_filter = ctrl.filter;
                                ctrl.async_pc_hits = pc_out.hits;
                                ctrl.async_pc_elapsed_us = pc_out.elapsed_us;
                                ctrl.async_pc_pruned_pct = pc_out.pruned_pct;
                                ctrl.rebuild_layout_inner(false);
                                if !ctrl.explicit_selection {
                                    ctrl.selected_item = if ctrl.layout.items.is_empty() {
                                        None
                                    } else {
                                        Some(0)
                                    };
                                } else if let Some(sel) = ctrl.selected_item {
                                    if sel >= ctrl.layout.items.len() {
                                        ctrl.selected_item =
                                            (!ctrl.layout.items.is_empty()).then_some(0);
                                    }
                                }
                                ctrl.last_frame = Instant::now();
                                if ctrl.panel_visible {
                                    ctrl.invalidate();
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_COPYDATA => {
            if let Some(path) = decode_collect_copydata(lparam) {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.collect_external_paths(&[path]);
                        }
                    }
                });
                return LRESULT(1);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as _);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            let mut dropped = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if written > 0 {
                        let s = String::from_utf16_lossy(&buf[..written as usize]);
                        dropped.push(PathBuf::from(s));
                    }
                }
            }
            DragFinish(hdrop);
            if !dropped.is_empty() {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.collect_external_paths(&dropped);
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_TRAY_EVENT => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            const WM_LBUTTONUP_EV: u32 = 0x0202;
            const WM_RBUTTONUP_EV: u32 = 0x0205;
            if ev == WM_LBUTTONUP_EV {
                let op = CTRL.with(|slot| {
                    slot.try_borrow_mut()
                        .ok()
                        .and_then(|mut g| g.as_mut().and_then(|c| c.toggle_panel(false)))
                });
                if let Some(op) = op {
                    apply_window_op(hwnd, op);
                }
            } else if ev == WM_RBUTTONUP_EV {
                let menu_state = CTRL.with(|slot| {
                    slot.try_borrow_mut().ok().and_then(|mut g| {
                        g.as_mut().map(|c| {
                            c.context_menu_open = true;
                            let auto_game = c
                                .hot_corner
                                .as_ref()
                                .map(|h| h.is_auto_game_suppressed())
                                .unwrap_or(false);
                            (
                                c.app_state.hot_corner,
                                c.game_mode,
                                auto_game,
                                c.app_state.clean_desktop,
                                c.app_state.auto_minimize_others,
                                c.app_state.theme_mode,
                            )
                        })
                    })
                });
                if let Some((hc, game_mode, auto_game, clean, auto_min, tm)) = menu_state {
                    let cmd = show_tray_menu(
                        hwnd,
                        hc,
                        game_mode,
                        auto_game,
                        clean,
                        auto_min,
                        tm,
                        is_autostart_enabled(),
                        is_explorer_menu_enabled(),
                    );
                    let op = CTRL.with(|slot| {
                        let Ok(mut guard) = slot.try_borrow_mut() else {
                            return None;
                        };
                        let ctrl = guard.as_mut()?;
                        ctrl.context_menu_open = false;
                        match cmd {
                            Some(TRAY_CMD_TOGGLE) => ctrl.toggle_panel(false),
                            Some(TRAY_CMD_HOTCORNER) => {
                                ctrl.cycle_hot_corner();
                                None
                            }
                            Some(TRAY_CMD_GAME_MODE) => {
                                ctrl.game_mode = !ctrl.game_mode;
                                if let Some(hc_watch) = &ctrl.hot_corner {
                                    hc_watch.set_paused(ctrl.game_mode);
                                }
                                None
                            }
                            Some(TRAY_CMD_CLEAN_DESKTOP) => {
                                ctrl.toggle_clean_desktop();
                                None
                            }
                            Some(TRAY_CMD_AUTO_MINIMIZE) => {
                                ctrl.toggle_auto_minimize();
                                None
                            }
                            Some(TRAY_CMD_THEME) => {
                                ctrl.cycle_theme_mode();
                                None
                            }
                            Some(TRAY_CMD_EXPLORER_MENU) => {
                                let next = !is_explorer_menu_enabled();
                                ctrl.app_state.explorer_menu_enabled = next;
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                let _ = set_explorer_menu_enabled(next);
                                None
                            }
                            Some(TRAY_CMD_AUTOSTART) => {
                                let next = !is_autostart_enabled();
                                ctrl.app_state.autostart_enforced = next;
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                let _ = set_autostart_enabled(next);
                                None
                            }
                            Some(TRAY_CMD_REFRESH) => {
                                ctrl.refresh_wallpaper_if_needed(true);
                                ctrl.reload_desktop();
                                ctrl.pc_index.sweep_roots_async();
                                None
                            }
                            Some(TRAY_CMD_REINDEX) => {
                                ctrl.pc_index.trigger_rebuild();
                                None
                            }
                            Some(TRAY_CMD_EXIT) => Some(WindowOp::Destroy),
                            _ => None,
                        }
                    });
                    if let Some(op) = op {
                        apply_window_op(hwnd, op);
                    }
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let cur_id = CTRL.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|c| {
                            if matches!(c.drag, DragInteraction::Reordering { .. }) {
                                IDC_SIZEALL
                            } else {
                                match c.hover {
                                    HitTarget::SearchBox => IDC_IBEAM,
                                    HitTarget::SearchClear
                                    | HitTarget::Chip(_)
                                    | HitTarget::StatusClean
                                    | HitTarget::StatusTheme
                                    | HitTarget::Item(_)
                                    | HitTarget::PreviewOpen
                                    | HitTarget::PreviewReveal
                                    | HitTarget::PreviewDesktopPin
                                    | HitTarget::PreviewPin
                                    | HitTarget::PreviewClose => IDC_HAND,
                                    HitTarget::None | HitTarget::PreviewBackdrop => IDC_ARROW,
                                }
                            }
                        })
                    })
                    .unwrap_or(IDC_ARROW)
            });
            if let Ok(hcur) = LoadCursorW(None, cur_id) {
                let _ = SetCursor(hcur);
            }
            LRESULT(1)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_LONG_PRESS {
                let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if let DragInteraction::Pending { idx, ref key, sx, sy } = ctrl.drag {
                                let drag_key = key.clone();
                                ctrl.last_item_click = None;
                                if let Some(it) = ctrl.layout.items.get(idx).cloned() {
                                    ctrl.drag = DragInteraction::Reordering {
                                        key: drag_key,
                                        item: it.item,
                                        is_hero: it.is_hero,
                                        icon_size: it.icon_rect.w,
                                        cursor_x: sx,
                                        cursor_y: sy,
                                        drop_slot_rect: Some(it.hit_rect),
                                        last_swap: Instant::now() - Duration::from_secs(1),
                                    };
                                    ctrl.press_spring.snap(1.0);
                                    ctrl.focus_alpha.set_target(0.0);
                                    ctrl.last_frame = Instant::now();
                                    ctrl.invalidate();
                                } else {
                                    ctrl.drag = DragInteraction::None;
                                }
                            }
                        }
                    }
                });
            } else if wparam.0 == TIMER_CARET {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if ctrl.panel_visible
                                && !ctrl.animating_out
                                && ctrl.search_focused
                                && ctrl.preview_item.is_none()
                            {
                                ctrl.caret_visible = !ctrl.caret_visible;
                                ctrl.invalidate();
                            }
                        }
                    }
                });
            } else if wparam.0 == TIMER_TOAST {
                let _ = KillTimer(hwnd, TIMER_TOAST);
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.toast_alpha.set_target(0.0);
                            ctrl.last_frame = Instant::now();
                            if ctrl.panel_visible {
                                ctrl.invalidate();
                            }
                        }
                    }
                });
            } else if wparam.0 == TIMER_PREWARM {
                let _ = KillTimer(hwnd, TIMER_PREWARM);
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if ctrl.d2d.is_none() {
                                if let Ok(mut ctx) = D2dContext::new() {
                                    let (_, _, pw, ph) = ctrl.client_dip_size();
                                    let _ = ctx.ensure_target(hwnd, pw, ph, ctrl.dpi);
                                    ctrl.d2d = Some(ctx);
                                    ctrl.sync_veil_if_needed();
                                    if let Some(loader) = &ctrl.icon_loader {
                                        let missing: Vec<PathBuf> =
                                            ctrl.items.iter().map(|i| i.path.clone()).collect();
                                        if !missing.is_empty() {
                                            loader.request_icons(&missing, 128);
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.lbutton_down_on_panel = false;
                        if !matches!(ctrl.drag, DragInteraction::None) {
                            ctrl.drag = DragInteraction::None;
                            ctrl.pressed = HitTarget::None;
                            ctrl.press_spring.set_target(1.0);
                            ctrl.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            if delta != 0 {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if ctrl.preview_item.is_none()
                                && matches!(ctrl.drag, DragInteraction::None)
                            {
                                ctrl.cycle_filter(if delta > 0 { -1 } else { 1 });
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let drag_path: Option<PathBuf> = CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if !ctrl.tracking_mouse {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            ctrl.tracking_mouse = true;
                        }
                        let (x, y) = ctrl.dip_from_lparam(lparam);
                        let dw = ctrl.layout.width.max(1.0);
                        let dh = ctrl.layout.height.max(1.0);
                        let alt_held = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;

                        match ctrl.drag {
                            DragInteraction::Pending { idx, ref key, sx, sy } => {
                                if (x - sx).abs() + (y - sy).abs() > 12.0 {
                                    let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
                                    ctrl.last_item_click = None;
                                    if alt_held {
                                        ctrl.drag = DragInteraction::None;
                                        ctrl.pressed = HitTarget::None;
                                        ctrl.press_spring.snap(1.0);
                                        if let Some(it) = ctrl.layout.items.get(idx) {
                                            let p = it.item.path.clone();
                                            ctrl.hide_immediately_for_drag();
                                            return Some(p);
                                        }
                                    } else {
                                        let drag_key = key.clone();
                                        if let Some(it) = ctrl.layout.items.get(idx).cloned() {
                                            ctrl.drag = DragInteraction::Reordering {
                                                key: drag_key,
                                                item: it.item,
                                                is_hero: it.is_hero,
                                                icon_size: it.icon_rect.w,
                                                cursor_x: x,
                                                cursor_y: y,
                                                drop_slot_rect: Some(it.hit_rect),
                                                last_swap: Instant::now() - Duration::from_secs(1),
                                            };
                                            ctrl.press_spring.snap(1.0);
                                            ctrl.focus_alpha.set_target(0.0);
                                            ctrl.handle_reorder_move(x, y, false);
                                            return None;
                                        } else {
                                            ctrl.drag = DragInteraction::None;
                                        }
                                    }
                                }
                            }
                            DragInteraction::Reordering { .. } => {
                                ctrl.handle_reorder_move(x, y, false);
                                return None;
                            }
                            DragInteraction::None => {}
                        }

                        // Subtle parallax + cursor cold-light bloom
                        ctrl.block_x_spring
                            .set_target(((x - dw * 0.5) * 0.016).clamp(-12.0, 12.0));
                        ctrl.block_y_spring
                            .set_target(((y - dh * 0.5) * 0.016).clamp(-9.0, 9.0));
                        ctrl.bloom_x_spring.set_target(x);
                        ctrl.bloom_y_spring.set_target(y);
                        ctrl.bloom_alpha_spring.set_target(1.0);
                        ctrl.last_frame = Instant::now();

                        let hit = hit_test(&ctrl.layout, x, y);
                        ctrl.update_hover(hit);
                    }
                }
                None
            });
            if let Some(path) = drag_path {
                ensure_not_topmost(hwnd);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = restore_minimized_windows(RestoreMode::ForLaunch);
                let _ = ReleaseCapture();
                start_file_drag(hwnd, &path);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.tracking_mouse = false;
                        ctrl.pressed = HitTarget::None;
                        ctrl.press_spring.set_target(1.0);
                        ctrl.block_x_spring.set_target(0.0);
                        ctrl.block_y_spring.set_target(0.0);
                        ctrl.bloom_alpha_spring.set_target(0.0);
                        ctrl.update_hover(HitTarget::None);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let launch_info = CTRL.with(|slot| {
                let mut out: Option<(PathBuf, usize, isize)> = None;
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        let (x, y) = ctrl.dip_from_lparam(lparam);
                        let hit = hit_test(&ctrl.layout, x, y);
                        ctrl.lbutton_down_on_panel = true;
                        ctrl.pressed = hit;
                        ctrl.last_down_pos = Some((x, y));
                        if let HitTarget::Item(idx) = hit {
                            ctrl.selected_item = Some(idx);
                            ctrl.explicit_selection = true;
                            if let Some(it) = ctrl.layout.items.get(idx).cloned() {
                                let key = it.item.path_key();
                                let is_manual_dbl = ctrl
                                    .last_item_click
                                    .as_ref()
                                    .map(|(prev_t, prev_key)| {
                                        prev_key == &key
                                            && prev_t.elapsed() <= Duration::from_millis(500)
                                    })
                                    .unwrap_or(false);
                                if is_manual_dbl {
                                    let p = it.item.path.clone();
                                    let (lgen, stage_hwnd) = ctrl.begin_launch_handoff(&p);
                                    out = Some((p, lgen, stage_hwnd));
                                } else {
                                    ctrl.last_item_click = Some((Instant::now(), key.clone()));
                                    ctrl.drag = DragInteraction::Pending {
                                        idx,
                                        key,
                                        sx: x,
                                        sy: y,
                                    };
                                    SetCapture(hwnd);
                                    let _ = SetTimer(hwnd, TIMER_LONG_PRESS, LONG_PRESS_MS, None);
                                    ctrl.press_spring.set_target(0.955);
                                    ctrl.last_frame = Instant::now();
                                }
                            }
                        } else if hit == HitTarget::SearchBox {
                            ctrl.last_item_click = None;
                            ctrl.search_focused = true;
                            ctrl.caret_visible = true;
                            ctrl.select_all = false;
                            ctrl.explicit_selection = false;
                        } else {
                            ctrl.last_item_click = None;
                            ctrl.select_all = false;
                        }
                        ctrl.invalidate();
                    }
                }
                out
            });
            if let Some((path, lgen, stage_hwnd)) = launch_info {
                let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
                let _ = ReleaseCapture();
                execute_launch_with_handoff(hwnd, &path, false, lgen, stage_hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
            enum UpLaunch {
                None,
                Open(PathBuf, usize, isize),
                Reveal(PathBuf, usize, isize),
            }
            let action = CTRL.with(|slot| {
                let mut out = UpLaunch::None;
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        let had_down = std::mem::replace(&mut ctrl.lbutton_down_on_panel, false);
                        if matches!(ctrl.drag, DragInteraction::Reordering { .. }) {
                            let (x, y) = ctrl.dip_from_lparam(lparam);
                            ctrl.handle_reorder_move(x, y, true);
                            ctrl.drag = DragInteraction::None;
                            ctrl.pressed = HitTarget::None;
                            ctrl.press_spring.set_target(1.0);
                            let _ = ctrl.app_state.save(&ctrl.state_path);
                            ctrl.invalidate();
                            return UpLaunch::None;
                        }
                        ctrl.drag = DragInteraction::None;
                        let (x, y) = ctrl.dip_from_lparam(lparam);
                        let moved_far = ctrl
                            .last_down_pos
                            .take()
                            .map(|(dx, dy)| (x - dx).abs() + (y - dy).abs() > 10.0)
                            .unwrap_or(false);
                        let hit = hit_test(&ctrl.layout, x, y);
                        let was_pressed = ctrl.pressed;
                        ctrl.pressed = HitTarget::None;
                        ctrl.press_spring.set_target(1.0);
                        ctrl.last_frame = Instant::now();

                        if had_down && hit == was_pressed {
                            match hit {
                                HitTarget::None
                                    if !moved_far
                                        && ctrl.shown_at.elapsed()
                                            >= Duration::from_millis(200) =>
                                {
                                    ctrl.hide_panel()
                                }
                                HitTarget::None => {}
                                HitTarget::StatusClean => ctrl.toggle_clean_desktop(),
                                HitTarget::StatusTheme => ctrl.cycle_theme_mode(),
                                HitTarget::SearchClear => {
                                    ctrl.query.clear();
                                    ctrl.select_all = false;
                                    ctrl.caret_visible = true;
                                    ctrl.selected_item = None;
                                    ctrl.explicit_selection = false;
                                    ctrl.rebuild_layout();
                                }
                                HitTarget::SearchBox => {
                                    ctrl.search_focused = true;
                                    ctrl.caret_visible = true;
                                    ctrl.select_all = false;
                                    ctrl.explicit_selection = false;
                                }
                                HitTarget::Chip(idx) => {
                                    if let Some(&flt) = FloatFilter::ALL.get(idx) {
                                        ctrl.filter = flt;
                                        ctrl.selected_item = None;
                                        ctrl.explicit_selection = false;
                                        ctrl.rebuild_layout();
                                    }
                                }
                                HitTarget::PreviewClose | HitTarget::PreviewBackdrop => {
                                    if let Some(sheet) = &ctrl.layout.preview_sheet {
                                        if !sheet.panel.contains(x, y) || hit == HitTarget::PreviewClose {
                                            ctrl.preview_item = None;
                                            ctrl.preview_text = None;
                                            ctrl.rebuild_layout();
                                        }
                                    }
                                }
                                HitTarget::PreviewOpen => {
                                    if let Some(item) = ctrl.preview_item.clone() {
                                        let (lgen, stage_hwnd) = ctrl.begin_launch_handoff(&item.path);
                                        out = UpLaunch::Open(item.path, lgen, stage_hwnd);
                                    }
                                }
                                HitTarget::PreviewReveal => {
                                    if let Some(item) = ctrl.preview_item.clone() {
                                        let (lgen, stage_hwnd) = ctrl.begin_launch_handoff(&item.path);
                                        out = UpLaunch::Reveal(item.path, lgen, stage_hwnd);
                                    }
                                }
                                HitTarget::PreviewDesktopPin => {
                                    if let Some(item) = ctrl.preview_item.clone() {
                                        ctrl.toggle_desktop_visible(&item.path);
                                    }
                                }
                                HitTarget::PreviewPin => {
                                    if let Some(mut item) = ctrl.preview_item.clone() {
                                        ctrl.toggle_pin(&item);
                                        item.pinned = !item.pinned;
                                        ctrl.preview_item = Some(item);
                                    }
                                }
                                _ => {}
                            }
                        }
                        ctrl.invalidate();
                    }
                }
                out
            });
            // ReleaseCapture fires WM_CAPTURECHANGED synchronously, so call it strictly AFTER handling drag/click state.
            let _ = ReleaseCapture();
            match action {
                UpLaunch::Open(path, lgen, stage_hwnd) => {
                    execute_launch_with_handoff(hwnd, &path, false, lgen, stage_hwnd);
                }
                UpLaunch::Reveal(path, lgen, stage_hwnd) => {
                    execute_launch_with_handoff(hwnd, &path, true, lgen, stage_hwnd);
                }
                UpLaunch::None => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
            let launch_info = CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.drag = DragInteraction::None;
                        ctrl.last_item_click = None;
                        ctrl.pressed = HitTarget::None;
                        let (x, y) = ctrl.dip_from_lparam(lparam);
                        if let HitTarget::Item(idx) = hit_test(&ctrl.layout, x, y) {
                            if let Some(p) = ctrl.layout.items.get(idx).map(|it| it.item.path.clone()) {
                                let (lgen, stage_hwnd) = ctrl.begin_launch_handoff(&p);
                                return Some((p, lgen, stage_hwnd));
                            }
                        }
                    }
                }
                None
            });
            let _ = ReleaseCapture();
            if let Some((path, lgen, stage_hwnd)) = launch_info {
                execute_launch_with_handoff(hwnd, &path, false, lgen, stage_hwnd);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        if ctrl.preview_item.is_some() {
                            ctrl.preview_item = None;
                            ctrl.preview_text = None;
                            ctrl.rebuild_layout();
                            ctrl.invalidate();
                        } else {
                            let (x, y) = ctrl.dip_from_lparam(lparam);
                            if let HitTarget::Item(idx) = hit_test(&ctrl.layout, x, y) {
                                ctrl.selected_item = Some(idx);
                                ctrl.explicit_selection = true;
                                if let Some(item) = ctrl.layout.items.get(idx).map(|i| i.item.clone())
                                {
                                    ctrl.open_preview(item);
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let info = CTRL.with(|slot| {
                slot.try_borrow_mut().ok().and_then(|mut guard| {
                    guard.as_mut().map(|ctrl| {
                        let (x, y) = ctrl.dip_from_lparam(lparam);
                        let hit = hit_test(&ctrl.layout, x, y);
                        ctrl.context_menu_open = true;
                        let has_custom = ctrl.app_state.has_custom_order();
                        let can_undo = ctrl.app_state.has_reset_backup();
                        let theme_label = ctrl.app_state.theme_mode.label();
                        match hit {
                            HitTarget::Item(idx) => {
                                ctrl.selected_item = Some(idx);
                                ctrl.explicit_selection = true;
                                let item_tup = ctrl.layout.items.get(idx).map(|it| {
                                    let key = it.item.path_key();
                                    let is_desk = ctrl.desktop_path_set.contains(&key);
                                    let is_extra = ctrl.extra_path_set.contains(&key);
                                    let is_vis = ctrl.desktop_visible_set.contains(&key);
                                    (it.item.clone(), is_desk, is_extra, is_vis)
                                });
                                (
                                    item_tup,
                                    theme_label,
                                    ctrl.app_state.clean_desktop,
                                    has_custom,
                                    can_undo,
                                )
                            }
                            _ => (
                                None,
                                theme_label,
                                ctrl.app_state.clean_desktop,
                                has_custom,
                                can_undo,
                            ),
                        }
                    })
                })
            });
            if let Some((Some((item, is_desk, is_extra, is_vis)), _, _, _, _)) = info {
                ensure_not_topmost(hwnd);
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let res = show_native_context_menu(
                    hwnd,
                    &item.path,
                    pt.x,
                    pt.y,
                    item.pinned,
                    is_desk,
                    is_extra,
                    is_vis,
                );
                let mut refocus = false;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.context_menu_open = false;
                            match res {
                                ContextMenuResult::AddToKori => {
                                    ctrl.collect_external_paths(&[item.path.clone()]);
                                    refocus = ctrl.panel_visible;
                                }
                                ContextMenuResult::RemoveFromKori => {
                                    if ctrl
                                        .preview_item
                                        .as_ref()
                                        .map(|p| p.path_key() == item.path_key())
                                        .unwrap_or(false)
                                    {
                                        ctrl.preview_item = None;
                                        ctrl.preview_text = None;
                                    }
                                    ctrl.app_state.remove_path(&item.path);
                                    let _ = ctrl.app_state.save(&ctrl.state_path);
                                    ctrl.reload_desktop();
                                    ctrl.show_toast("已从 Kori 移除（原文件未删除）");
                                    refocus = ctrl.panel_visible;
                                }
                                ContextMenuResult::ToggleDesktopVisible => {
                                    ctrl.toggle_desktop_visible(&item.path);
                                    refocus = ctrl.panel_visible;
                                }
                                ContextMenuResult::TogglePin => {
                                    ctrl.toggle_pin(&item);
                                    refocus = ctrl.panel_visible;
                                }
                                ContextMenuResult::MoveToColumn(col) => {
                                    ctrl.app_state.set_hero_pinned(&item.path, false);
                                    ctrl.app_state.set_column_override(&item.path, col);
                                    let _ = ctrl.app_state.save(&ctrl.state_path);
                                    ctrl.reload_desktop();
                                    refocus = ctrl.panel_visible;
                                }
                                ContextMenuResult::ExecutedNative => ctrl.reload_desktop(),
                                ContextMenuResult::None => {
                                    refocus = ctrl.panel_visible;
                                }
                            }
                        }
                    }
                });
                if refocus {
                    force_foreground(hwnd);
                }
            } else if let Some((None, theme_label, clean, has_custom, can_undo)) = info {
                ensure_not_topmost(hwnd);
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let res = show_native_desktop_background_menu(
                    hwnd,
                    pt.x,
                    pt.y,
                    theme_label,
                    clean,
                    has_custom,
                    can_undo,
                    false,
                );
                let picked_paths: Vec<PathBuf> = match res {
                    DesktopBgMenuResult::AddFiles => pick_external_files(hwnd),
                    DesktopBgMenuResult::AddFolder => {
                        pick_external_folder(hwnd).into_iter().collect()
                    }
                    _ => Vec::new(),
                };
                let mut refocus = false;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.context_menu_open = false;
                            match res {
                                DesktopBgMenuResult::OpenKori => {
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::AddFiles | DesktopBgMenuResult::AddFolder => {
                                    ctrl.collect_external_paths(&picked_paths);
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::ToggleTheme => {
                                    ctrl.cycle_theme_mode();
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::ToggleCleanDesktop => {
                                    ctrl.toggle_clean_desktop();
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::ResetOrder => {
                                    ctrl.app_state.reset_custom_order();
                                    let _ = ctrl.app_state.save(&ctrl.state_path);
                                    ctrl.sync_desktop_stage();
                                    ctrl.rebuild_layout();
                                    ctrl.show_toast("已恢复默认排列 · 按 Ctrl+Z 可撤销");
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::UndoResetOrder => {
                                    if ctrl.app_state.undo_reset_custom_order() {
                                        let _ = ctrl.app_state.save(&ctrl.state_path);
                                        ctrl.sync_desktop_stage();
                                        ctrl.rebuild_layout();
                                        ctrl.show_toast("已撤销，恢复之前的排列");
                                    }
                                    refocus = ctrl.panel_visible;
                                }
                                DesktopBgMenuResult::ExecutedNative => {
                                    ctrl.refresh_wallpaper_if_needed(false);
                                    ctrl.reload_desktop();
                                }
                                DesktopBgMenuResult::None => {
                                    refocus = ctrl.panel_visible;
                                }
                            }
                        }
                    }
                });
                if refocus {
                    force_foreground(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let ch_u16 = (wparam.0 & 0xFFFF) as u16;
            if let Some(ch) = char::from_u32(ch_u16 as u32) {
                let mut next_msg = MSG::default();
                let more_chars = PeekMessageW(&mut next_msg, hwnd, WM_CHAR, WM_CHAR, PM_NOREMOVE).as_bool();
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if ctrl.preview_item.is_some() {
                                return;
                            }
                            if !ch.is_control() {
                                if ch == ' ' && ctrl.query.is_empty() {
                                    return;
                                }
                                if ctrl.select_all {
                                    ctrl.query.clear();
                                    ctrl.select_all = false;
                                }
                                ctrl.search_focused = true;
                                ctrl.caret_visible = true;
                                ctrl.explicit_selection = false;
                                ctrl.query.push(ch);
                                if !more_chars {
                                    ctrl.rebuild_layout();
                                    ctrl.selected_item = if ctrl.layout.items.is_empty() {
                                        None
                                    } else {
                                        Some(0)
                                    };
                                    ctrl.explicit_selection = false;
                                    ctrl.last_frame = Instant::now();
                                    ctrl.invalidate();
                                }
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            if (b'1' as u16..=b'5' as u16).contains(&vk) {
                let idx = (vk - b'1' as u16) as usize;
                let handled = CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if ctrl.preview_item.is_none() {
                                if let Some(&flt) = FloatFilter::ALL.get(idx) {
                                    ctrl.filter = flt;
                                    ctrl.selected_item = None;
                                    ctrl.explicit_selection = false;
                                    ctrl.rebuild_layout();
                                    ctrl.last_frame = Instant::now();
                                    ctrl.invalidate();
                                    return true;
                                }
                            }
                        }
                    }
                    false
                });
                if handled {
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let mut delete_target: Option<(DesktopItem, Option<usize>, bool)> = None;
            let launch_info = CTRL.with(|slot| {
                let mut launch: Option<(PathBuf, bool, usize, isize)> = None;
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(ctrl) = guard.as_mut() {
                        let ctrl_held = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                        let shift_held = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                        if ctrl_held && vk == b'F' as u16 {
                            ctrl.search_focused = true;
                            ctrl.caret_visible = true;
                            ctrl.explicit_selection = false;
                            ctrl.invalidate();
                            return None;
                        }
                        if ctrl_held && vk == b'A' as u16 && ctrl.preview_item.is_none() {
                            if !ctrl.query.is_empty() {
                                ctrl.search_focused = true;
                                ctrl.select_all = true;
                                ctrl.caret_visible = true;
                                ctrl.invalidate();
                            }
                            return None;
                        }
                        if ctrl_held && vk == b'C' as u16 {
                            let target_item = ctrl.preview_item.clone().or_else(|| {
                                let idx = ctrl.selected_item.or_else(|| match ctrl.hover {
                                    HitTarget::Item(i) => Some(i),
                                    _ => (!ctrl.query.trim().is_empty()
                                        && !ctrl.layout.items.is_empty())
                                    .then_some(0),
                                })?;
                                ctrl.layout.items.get(idx).map(|it| it.item.clone())
                            });
                            if let Some(it) = target_item {
                                let p_str = it.path.to_string_lossy().to_string();
                                if copy_text_to_clipboard(hwnd, &p_str) {
                                    ctrl.show_toast(format!("已复制路径：{}", it.name));
                                }
                            }
                            return None;
                        }
                        if ctrl_held && vk == b'V' as u16 && ctrl.preview_item.is_none() {
                            match read_clipboard_payload(hwnd) {
                                ClipboardPayload::Files(paths) => {
                                    ctrl.collect_external_paths(&paths);
                                }
                                ClipboardPayload::Text(raw_txt) => {
                                    let cleaned: String = raw_txt
                                        .chars()
                                        .filter(|c| !c.is_control())
                                        .take(120)
                                        .collect();
                                    let trimmed_paste = cleaned.trim();
                                    if !trimmed_paste.is_empty() {
                                        if ctrl.select_all {
                                            ctrl.query.clear();
                                            ctrl.select_all = false;
                                        }
                                        ctrl.search_focused = true;
                                        ctrl.caret_visible = true;
                                        ctrl.explicit_selection = false;
                                        ctrl.query.push_str(trimmed_paste);
                                        ctrl.rebuild_layout();
                                        ctrl.selected_item = if ctrl.layout.items.is_empty() {
                                            None
                                        } else {
                                            Some(0)
                                        };
                                        ctrl.last_frame = Instant::now();
                                        ctrl.invalidate();
                                    }
                                }
                                ClipboardPayload::Empty => {}
                            }
                            return None;
                        }
                        if ctrl_held
                            && vk == b'Z' as u16
                            && ctrl.preview_item.is_none()
                            && ctrl.query.is_empty()
                        {
                            if ctrl.app_state.undo_reset_custom_order() {
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                ctrl.sync_desktop_stage();
                                ctrl.rebuild_layout();
                                ctrl.show_toast("已撤销，恢复之前的排列");
                            }
                            return None;
                        }
                        if vk == VK_ESCAPE.0 {
                            if !matches!(ctrl.drag, DragInteraction::None) {
                                let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
                                let _ = ReleaseCapture();
                                ctrl.drag = DragInteraction::None;
                                ctrl.pressed = HitTarget::None;
                                ctrl.press_spring.set_target(1.0);
                                ctrl.invalidate();
                            } else if ctrl.preview_item.is_some() {
                                ctrl.preview_item = None;
                                ctrl.preview_text = None;
                                ctrl.rebuild_layout();
                                ctrl.invalidate();
                            } else if !ctrl.query.is_empty() {
                                ctrl.query.clear();
                                ctrl.select_all = false;
                                ctrl.caret_visible = true;
                                ctrl.explicit_selection = false;
                                ctrl.rebuild_layout();
                                ctrl.last_frame = Instant::now();
                                ctrl.invalidate();
                            } else {
                                ctrl.hide_panel();
                            }
                        } else if vk == VK_SPACE.0 {
                            if ctrl.preview_item.is_some() {
                                ctrl.preview_item = None;
                                ctrl.preview_text = None;
                                ctrl.rebuild_layout();
                                ctrl.invalidate();
                            } else if ctrl.query.is_empty() {
                                let target_idx = ctrl.selected_item.or_else(|| match ctrl.hover {
                                    HitTarget::Item(idx) => Some(idx),
                                    _ => (!ctrl.layout.items.is_empty()).then_some(0),
                                });
                                if let Some(idx) = target_idx {
                                    ctrl.selected_item = Some(idx);
                                    if let Some(it) = ctrl.layout.items.get(idx) {
                                        let item = it.item.clone();
                                        ctrl.open_preview(item);
                                    }
                                }
                            }
                        } else if vk == VK_RETURN.0 {
                            let idx = ctrl.selected_item.unwrap_or(0);
                            if let Some(p) = ctrl.layout.items.get(idx).map(|it| it.item.path.clone()) {
                                let (lgen, stage_hwnd) = ctrl.begin_launch_handoff(&p);
                                launch = Some((p, ctrl_held, lgen, stage_hwnd));
                            }
                        } else if vk == VK_TAB.0 && ctrl.preview_item.is_none() {
                            ctrl.cycle_filter(if shift_held { -1 } else { 1 });
                        } else if vk == VK_BACK.0 && ctrl.preview_item.is_none() && !ctrl.query.is_empty() {
                            if ctrl_held || ctrl.select_all {
                                ctrl.query.clear();
                                ctrl.select_all = false;
                            } else {
                                ctrl.query.pop();
                            }
                            if ctrl.query.is_empty() {
                                ctrl.selected_item = None;
                                ctrl.search_elapsed_us = 0;
                                ctrl.search_pruned_pct = 0;
                            }
                            ctrl.caret_visible = true;
                            ctrl.explicit_selection = false;
                            ctrl.rebuild_layout();
                            ctrl.last_frame = Instant::now();
                            ctrl.invalidate();
                        } else if vk == VK_DELETE.0 && matches!(ctrl.drag, DragInteraction::None) {
                            let target = if let Some(prev) = ctrl.preview_item.clone() {
                                let is_extra = ctrl.extra_path_set.contains(&prev.path_key());
                                Some((prev, ctrl.selected_item, is_extra))
                            } else if ctrl.explicit_selection {
                                ctrl.selected_item.and_then(|idx| {
                                    ctrl.layout.items.get(idx).map(|it| {
                                        let is_extra =
                                            ctrl.extra_path_set.contains(&it.item.path_key());
                                        (it.item.clone(), Some(idx), is_extra)
                                    })
                                })
                            } else {
                                None
                            };
                            if target.is_some() {
                                ctrl.context_menu_open = true;
                                delete_target = target;
                            }
                        } else if matches!(vk, x if x == VK_LEFT.0 || x == VK_RIGHT.0 || x == VK_UP.0 || x == VK_DOWN.0) {
                            ctrl.navigate_arrow(vk);
                        }
                    }
                }
                launch
            });
            if let Some((item, prev_idx, is_extra)) = delete_target {
                // External collected items are only removed from Kori — never delete real disk files.
                let del_ok = if is_extra {
                    true
                } else {
                    move_to_recycle_bin(&item.path).is_ok()
                };
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.context_menu_open = false;
                            if del_ok {
                                if ctrl
                                    .preview_item
                                    .as_ref()
                                    .map(|p| p.path_key() == item.path_key())
                                    .unwrap_or(false)
                                {
                                    ctrl.preview_item = None;
                                    ctrl.preview_text = None;
                                }
                                ctrl.app_state.remove_path(&item.path);
                                let _ = ctrl.app_state.save(&ctrl.state_path);
                                if !is_extra {
                                    ctrl.pc_index.remove_path(&item.path_key());
                                }
                                ctrl.reload_desktop();
                                if is_extra {
                                    ctrl.show_toast("已从 Kori 移除（原文件未删除）");
                                }
                                if ctrl.layout.items.is_empty() {
                                    ctrl.selected_item = None;
                                    ctrl.explicit_selection = false;
                                } else if let Some(old_idx) = prev_idx {
                                    ctrl.selected_item =
                                        Some(old_idx.min(ctrl.layout.items.len() - 1));
                                    ctrl.explicit_selection = true;
                                }
                                ctrl.invalidate();
                            }
                        }
                    }
                });
            } else if let Some((path, reveal, lgen, stage_hwnd)) = launch_info {
                execute_launch_with_handoff(hwnd, &path, reveal, lgen, stage_hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) != 0;
            if !active {
                let next_hwnd = HWND(lparam.0 as _);
                let desktop_reclaim = is_desktop_shell_hwnd(next_hwnd);
                let mut should_refocus = false;
                let mut should_drop_topmost = true;
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            if desktop_reclaim
                                && !ctrl.context_menu_open
                                && ctrl.panel_visible
                                && !ctrl.animating_out
                                && !ctrl.launching_active
                                && ctrl.shown_at.elapsed() < Duration::from_millis(650)
                            {
                                should_refocus = true;
                                should_drop_topmost = false;
                            } else if !ctrl.context_menu_open
                                && ctrl.panel_visible
                                && !ctrl.animating_out
                                && (ctrl.launching_active
                                    || ctrl.shown_at.elapsed() >= Duration::from_millis(350))
                            {
                                let speed = if ctrl.launching_active { 0.09 } else { 0.11 };
                                ctrl.hide_panel_with_speed(RestoreMode::ForLaunch, speed);
                            }
                        }
                    }
                });
                if should_refocus {
                    force_foreground(hwnd);
                } else if should_drop_topmost {
                    ensure_not_topmost(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_LONG_PRESS);
            let _ = KillTimer(hwnd, TIMER_CARET);
            let _ = KillTimer(hwnd, TIMER_TOAST);
            CTRL.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    *guard = None;
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
            if tb_msg != 0 && msg == tb_msg {
                CTRL.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        if let Some(ctrl) = guard.as_mut() {
                            ctrl.tray = TrayIcon::create(hwnd);
                            ctrl.icon_guard.set_hidden(ctrl.app_state.clean_desktop);
                            if let Some(stage) = &ctrl.desktop_stage {
                                let _ = stage.reattach_owner();
                            }
                            ctrl.sync_desktop_stage();
                        }
                    }
                });
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

fn compute_workarea_rect() -> (i32, i32, i32, i32, f32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let px_w = (work.right - work.left).max(800);
        let px_h = (work.bottom - work.top).max(600);

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(
            mon,
            windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
            &mut dpi_x,
            &mut dpi_y,
        );
        let dpi = dpi_x.max(96) as f32;
        // Transparent inset around monitor edges prevents Wallpaper Engine / Lively from seeing
        // Kori as a fullscreen or maximized occluder, keeping live wallpapers animating continuously.
        let inset = (24.0 * dpi / 96.0).round().clamp(20.0, 36.0) as i32;
        (
            work.left + inset,
            work.top + inset,
            (px_w - inset * 2).max(800),
            (px_h - inset * 2).max(600),
            dpi,
        )
    }
}

fn move_key_to_target(vec: &mut Vec<String>, key: &str, target_key: &str) {
    let Some(from_idx) = vec.iter().position(|k| k.eq_ignore_ascii_case(key)) else {
        return;
    };
    let Some(to_idx) = vec.iter().position(|k| k.eq_ignore_ascii_case(target_key)) else {
        return;
    };
    if from_idx == to_idx {
        return;
    }
    let removed = vec.remove(from_idx);
    let insert_idx = to_idx.min(vec.len());
    vec.insert(insert_idx, removed);
}

#[cfg(test)]
mod tests {
    use super::move_key_to_target;

    #[test]
    fn move_key_to_target_moves_leftmost_hero_to_rightmost_and_back() {
        let mut hero: Vec<String> = (0..8).map(|i| format!("c:\\desktop\\item_{i}.lnk")).collect();
        let first = hero[0].clone();
        let last = hero[7].clone();

        move_key_to_target(&mut hero, &first, &last);
        assert_eq!(hero.len(), 8);
        assert_eq!(hero[7], first);
        assert_eq!(hero[6], last);

        let new_first = hero[0].clone();
        move_key_to_target(&mut hero, &first, &new_first);
        assert_eq!(hero[0], first);
    }
}
