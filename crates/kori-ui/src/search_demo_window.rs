use crate::d2d::{d2d_color, rect_f, round_rect_f, D2dContext};
use crate::layout::RectF;
use crate::motion::Spring;
use kori_core::{
    format_size, friendly_parent_path, BenchRow, FastDoc, FastSearchIndex, ItemCategory, Rgba,
    SearchFilter, SearchReport, Theme, ThemeMode, UsageMemory,
};
use kori_shell::actions::{open_item, reveal_in_explorer};
use kori_shell::desktop::now_unix;
use kori_shell::icons::IconLoader;
use kori_shell::pc_search::{load_fast_search_index, FastLoadMeta};
use kori_shell::wallpaper::{sample_wallpaper_palette, WallpaperPalette};
use kori_shell::{WM_APP_ICON_READY, WM_APP_PREVIEW_READY};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_F2, VK_F3, VK_F5, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, KillTimer, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassExW,
    SetCursor, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS, HMENU, HWND_TOP,
    IDC_ARROW, IDC_HAND, IDC_IBEAM, MSG, PM_NOREMOVE, PM_REMOVE, SET_WINDOW_POS_FLAGS, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOW, WM_CHAR, WM_CREATE, WM_DESTROY, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_QUIT,
    WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
};

const DEMO_W_DIP: f32 = 1080.0;
const DEMO_H_DIP: f32 = 740.0;
const MAX_RESULTS: usize = 60;
const TIMER_CARET: usize = 9101;
const CARET_BLINK_MS: u32 = 530;

const SAMPLE_QUERIES: &[&str] = &["wx", "修图软件", "ext:pdf", "写代码", "app:edge", "kori rs"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DemoHit {
    None,
    HeaderDrag,
    CloseBtn,
    ThemeBtn,
    EngineBtn,
    BenchBtn,
    DedupeBtn,
    SearchBox,
    SearchClear,
    FilterChip(usize),
    SampleChip(usize),
    Row(usize),
    OpenBtn,
    RevealBtn,
    BenchClose,
    BenchBackdrop,
}

struct DemoController {
    hwnd: HWND,
    dpi: f32,
    d2d: Option<D2dContext>,
    palette: Option<WallpaperPalette>,
    theme_mode: ThemeMode,
    theme: Theme,
    index: FastSearchIndex,
    meta: FastLoadMeta,
    usage_path: PathBuf,
    usage: UsageMemory,
    query: String,
    filter: SearchFilter,
    use_v1_linear: bool,
    dedupe_same_name: bool,
    report: SearchReport,
    selected_row: usize,
    scroll_row: usize,
    hover: DemoHit,
    search_focused: bool,
    caret_visible: bool,
    select_all: bool,
    last_type_at: Instant,
    sel_y_spring: Spring,
    sel_h_spring: Spring,
    chip_x_spring: Spring,
    chip_w_spring: Spring,
    bench_open: bool,
    bench_rows: Vec<BenchRow>,
    preview_text: Option<(PathBuf, String)>,
    requested_icons: HashSet<String>,
    last_preview_key: String,
    dragging_window: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    icon_loader: IconLoader,
    last_frame: Instant,
    // Computed hit rects (in DIP)
    rect_header: RectF,
    rect_close: RectF,
    rect_theme: RectF,
    rect_engine: RectF,
    rect_bench: RectF,
    rect_search: RectF,
    rect_clear: RectF,
    rect_dedupe: RectF,
    filter_rects: Vec<RectF>,
    sample_rects: Vec<RectF>,
    rect_list: RectF,
    rect_open: RectF,
    rect_reveal: RectF,
    rect_bench_panel: RectF,
    rect_bench_close: RectF,
}

thread_local! {
    static DEMO_CTRL: RefCell<Option<Box<DemoController>>> = const { RefCell::new(None) };
}

pub fn run_search_demo() -> Result<(), String> {
    let (index, meta) = load_fast_search_index();
    let usage_path = UsageMemory::default_path();
    let usage = UsageMemory::load(&usage_path);
    let palette = sample_wallpaper_palette();
    let theme_mode = ThemeMode::Auto;
    let theme = resolve_demo_theme(theme_mode, palette.as_ref());
    let report = index.search_smart("", SearchFilter::All, true, true, Some(&usage), now_unix(), MAX_RESULTS);

    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class_name = w!("KoriSearchDemoWindow");
        let app_icon = kori_shell::tray::create_glacial_icon().unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(demo_wnd_proc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (wx, wy, ww, wh, dpi) = compute_centered_rect(DEMO_W_DIP, DEMO_H_DIP);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            class_name,
            w!("Kori Search V2 Demo"),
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

        let d2d = D2dContext::new()?;
        let icon_loader = IconLoader::start(hwnd.0 as isize);

        let mut ctrl = Box::new(DemoController {
            hwnd,
            dpi,
            d2d: Some(d2d),
            palette,
            theme_mode,
            theme,
            index,
            meta,
            usage_path,
            usage,
            query: String::new(),
            filter: SearchFilter::All,
            use_v1_linear: false,
            dedupe_same_name: true,
            report,
            selected_row: 0,
            scroll_row: 0,
            hover: DemoHit::None,
            search_focused: true,
            caret_visible: true,
            select_all: false,
            last_type_at: Instant::now(),
            sel_y_spring: Spring::new_px(192.0, 1.0, 0.14),
            sel_h_spring: Spring::new_px(44.0, 1.0, 0.14),
            chip_x_spring: Spring::new_px(24.0, 1.0, 0.18),
            chip_w_spring: Spring::new_px(56.0, 1.0, 0.18),
            bench_open: false,
            bench_rows: Vec::new(),
            preview_text: None,
            requested_icons: HashSet::new(),
            last_preview_key: String::new(),
            dragging_window: false,
            drag_start_cursor: POINT::default(),
            drag_start_win: POINT::default(),
            icon_loader,
            last_frame: Instant::now(),
            rect_header: RectF::default(),
            rect_close: RectF::default(),
            rect_theme: RectF::default(),
            rect_engine: RectF::default(),
            rect_bench: RectF::default(),
            rect_search: RectF::default(),
            rect_clear: RectF::default(),
            rect_dedupe: RectF::default(),
            filter_rects: Vec::new(),
            sample_rects: Vec::new(),
            rect_list: RectF::default(),
            rect_open: RectF::default(),
            rect_reveal: RectF::default(),
            rect_bench_panel: RectF::default(),
            rect_bench_close: RectF::default(),
        });

        ctrl.compute_rects();
        ctrl.snap_chip_spring();
        ctrl.sync_sel_spring(true);
        ctrl.request_visible_icons();
        ctrl.refresh_selected_preview();

        DEMO_CTRL.with(|slot| {
            *slot.borrow_mut() = Some(ctrl);
        });

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(hwnd, HWND_TOP, wx, wy, ww, wh, SET_WINDOW_POS_FLAGS(0));
        let _ = SetFocus(hwnd);
        let _ = SetTimer(hwnd, TIMER_CARET, CARET_BLINK_MS, None);

        DEMO_CTRL.with(|slot| {
            if let Ok(mut g) = slot.try_borrow_mut() {
                if let Some(c) = g.as_mut() {
                    c.paint();
                }
            }
        });

        let mut msg = MSG::default();
        'outer: loop {
            let animating = DEMO_CTRL.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|c| c.needs_animation()))
                    .unwrap_or(false)
            });
            if animating {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break 'outer;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let alive = DEMO_CTRL.with(|slot| {
                    if let Ok(mut g) = slot.try_borrow_mut() {
                        if let Some(c) = g.as_mut() {
                            c.step_and_render();
                            return true;
                        }
                        return false;
                    }
                    true
                });
                if !alive {
                    break;
                }
                let _ = DwmFlush();
            } else {
                let ret = GetMessageW(&mut msg, None, 0, 0);
                if ret.0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let _ = KillTimer(hwnd, TIMER_CARET);
        DEMO_CTRL.with(|slot| {
            if let Ok(mut g) = slot.try_borrow_mut() {
                *g = None;
            }
        });
    }
    Ok(())
}

fn resolve_demo_theme(mode: ThemeMode, pal: Option<&WallpaperPalette>) -> Theme {
    match (mode, pal) {
        (ThemeMode::Auto, Some(w)) => Theme::from_wallpaper(w.is_dark, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Light, Some(w)) => Theme::from_wallpaper(false, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Dark, Some(w)) => Theme::from_wallpaper(true, w.accent_rgb, w.ambient_rgb),
        (ThemeMode::Light, None) => Theme::glacial_light(),
        (ThemeMode::Dark, None) | (ThemeMode::Auto, None) => Theme::nordic_dark(),
    }
}

fn compute_centered_rect(dip_w: f32, dip_h: f32) -> (i32, i32, i32, i32, f32) {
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

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(
            mon,
            windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
            &mut dpi_x,
            &mut dpi_y,
        );
        let dpi = dpi_x.max(96) as f32;
        let scale = dpi / 96.0;
        let px_w = (dip_w * scale).round() as i32;
        let px_h = (dip_h * scale).round() as i32;
        let x = work.left + ((work.right - work.left) - px_w) / 2;
        let y = work.top + ((work.bottom - work.top) - px_h) / 2;
        (x, y, px_w, px_h, dpi)
    }
}

impl DemoController {
    fn needs_animation(&self) -> bool {
        !self.sel_y_spring.is_settled()
            || !self.sel_h_spring.is_settled()
            || !self.chip_x_spring.is_settled()
            || !self.chip_w_spring.is_settled()
    }

    fn has_hero_view(&self) -> bool {
        !self.query.trim().is_empty() && !self.report.hits.is_empty() && self.scroll_row == 0
    }

    fn visible_capacity(&self) -> usize {
        if self.has_hero_view() {
            9
        } else {
            10
        }
    }

    fn row_rect(&self, abs_idx: usize) -> Option<RectF> {
        if abs_idx < self.scroll_row || abs_idx >= self.report.hits.len() {
            return None;
        }
        let rel = abs_idx - self.scroll_row;
        if rel >= self.visible_capacity() {
            return None;
        }
        let content_top = self.rect_list.y + 36.0;
        if self.has_hero_view() {
            if abs_idx == 0 {
                Some(RectF::new(
                    self.rect_list.x + 10.0,
                    content_top,
                    self.rect_list.w - 28.0,
                    68.0,
                ))
            } else {
                let ry = content_top + 68.0 + 32.0 + (rel - 1) as f32 * 48.0;
                Some(RectF::new(
                    self.rect_list.x + 10.0,
                    ry,
                    self.rect_list.w - 28.0,
                    44.0,
                ))
            }
        } else {
            let ry = content_top + rel as f32 * 48.0;
            Some(RectF::new(
                self.rect_list.x + 10.0,
                ry,
                self.rect_list.w - 28.0,
                44.0,
            ))
        }
    }

    fn compute_rects(&mut self) {
        self.rect_header = RectF::new(0.0, 0.0, DEMO_W_DIP, 48.0);
        self.rect_close = RectF::new(DEMO_W_DIP - 44.0, 12.0, 28.0, 26.0);
        self.rect_theme = RectF::new(self.rect_close.x - 102.0, 12.0, 94.0, 26.0);
        self.rect_bench = RectF::new(self.rect_theme.x - 104.0, 12.0, 96.0, 26.0);
        self.rect_engine = RectF::new(self.rect_bench.x - 146.0, 12.0, 138.0, 26.0);

        self.rect_search = RectF::new(24.0, 50.0, DEMO_W_DIP - 48.0, 52.0);
        self.rect_clear = RectF::new(
            self.rect_search.x + self.rect_search.w - 38.0,
            self.rect_search.y + 13.0,
            26.0,
            26.0,
        );

        self.filter_rects.clear();
        let mut fx = 24.0f32;
        for flt in SearchFilter::ALL {
            let w = (flt.label().chars().count() as f32 * 13.0 + 24.0).max(52.0);
            self.filter_rects.push(RectF::new(fx, 114.0, w, 28.0));
            fx += w + 8.0;
        }

        self.sample_rects.clear();
        let mut sx = fx + 18.0;
        for &sq in SAMPLE_QUERIES {
            let w = (sq.chars().count() as f32 * 9.5 + 22.0).max(46.0);
            if sx + w <= DEMO_W_DIP - 24.0 {
                self.sample_rects.push(RectF::new(sx, 116.0, w, 24.0));
                sx += w + 6.0;
            }
        }

        self.rect_list = RectF::new(24.0, 156.0, 646.0, 532.0);
        self.rect_dedupe = RectF::new(
            self.rect_list.x + self.rect_list.w - 116.0,
            self.rect_list.y + 8.0,
            100.0,
            22.0,
        );

        let right_x = 684.0f32;
        let right_w = DEMO_W_DIP - right_x - 24.0;
        self.rect_open = RectF::new(right_x + 18.0, 422.0, (right_w - 46.0) * 0.45, 32.0);
        self.rect_reveal = RectF::new(
            self.rect_open.x + self.rect_open.w + 10.0,
            422.0,
            (right_w - 46.0) * 0.55,
            32.0,
        );

        self.rect_bench_panel = RectF::new(72.0, 74.0, DEMO_W_DIP - 144.0, DEMO_H_DIP - 134.0);
        self.rect_bench_close = RectF::new(
            self.rect_bench_panel.x + self.rect_bench_panel.w - 86.0,
            self.rect_bench_panel.y + 14.0,
            70.0,
            26.0,
        );
    }

    fn snap_chip_spring(&mut self) {
        if let Some(idx) = SearchFilter::ALL.iter().position(|&f| f == self.filter) {
            if let Some(r) = self.filter_rects.get(idx) {
                self.chip_x_spring.snap(r.x);
                self.chip_w_spring.snap(r.w);
            }
        }
    }

    fn update_chip_spring(&mut self) {
        if let Some(idx) = SearchFilter::ALL.iter().position(|&f| f == self.filter) {
            if let Some(r) = self.filter_rects.get(idx) {
                self.chip_x_spring.set_target(r.x);
                self.chip_w_spring.set_target(r.w);
            }
        }
    }

    fn run_search(&mut self) {
        self.report = if self.use_v1_linear {
            self.index
                .search_linear_baseline(&self.query, self.filter, MAX_RESULTS)
        } else {
            self.index.search_smart(
                &self.query,
                self.filter,
                true,
                self.dedupe_same_name,
                Some(&self.usage),
                now_unix(),
                MAX_RESULTS,
            )
        };
        self.selected_row = 0;
        self.scroll_row = 0;
        self.sync_sel_spring(true);
        self.request_visible_icons();
        self.refresh_selected_preview();
        self.last_frame = Instant::now();
        self.invalidate();
    }

    fn sync_sel_spring(&mut self, snap: bool) {
        if let Some(r) = self.row_rect(self.selected_row) {
            if snap {
                self.sel_y_spring.snap(r.y);
                self.sel_h_spring.snap(r.h);
            } else {
                self.sel_y_spring.set_target(r.y);
                self.sel_h_spring.set_target(r.h);
            }
        }
    }

    fn selected_doc(&self) -> Option<&FastDoc> {
        let hit = self.report.hits.get(self.selected_row)?;
        self.index.doc(hit.doc_id)
    }

    fn record_usage_for_path(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.usage.record_open(&self.query, &key, now_unix());
        let _ = self.usage.save(&self.usage_path);
        self.run_search();
    }

    fn request_visible_icons(&mut self) {
        let cap = self.visible_capacity() + 4;
        let end = (self.scroll_row + cap).min(self.report.hits.len());
        let start = self.scroll_row;
        let mut to_req = Vec::new();
        for hit in &self.report.hits[start..end] {
            if let Some(doc) = self.index.doc(hit.doc_id) {
                if self.requested_icons.insert(doc.path_lower.clone()) {
                    to_req.push(doc.path.clone());
                }
            }
        }
        if !to_req.is_empty() {
            self.icon_loader.request_icons(&to_req, 64);
        }
    }

    fn refresh_selected_preview(&mut self) {
        let Some(doc) = self.selected_doc().cloned() else {
            self.preview_text = None;
            self.last_preview_key.clear();
            return;
        };
        if doc.path_lower == self.last_preview_key {
            return;
        }
        self.last_preview_key = doc.path_lower.clone();
        self.preview_text = None;
        if let Some(d2d) = &mut self.d2d {
            d2d.preview_bitmap = None;
        }
        if !doc.is_dir
            && (doc.category == ItemCategory::Document || doc.is_code)
            && doc.size_bytes <= 256 * 1024
        {
            if let Ok(bytes) = std::fs::read(&doc.path) {
                if let Ok(txt) = std::str::from_utf8(&bytes) {
                    let snippet: String = txt.chars().take(600).collect();
                    self.preview_text = Some((doc.path.clone(), snippet));
                }
            }
        }
        if self.preview_text.is_none() {
            self.icon_loader.request_preview(doc.path, 256);
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.report.hits.is_empty() {
            return;
        }
        let max_idx = self.report.hits.len() - 1;
        let next = (self.selected_row as isize + delta).clamp(0, max_idx as isize) as usize;
        if next != self.selected_row {
            self.selected_row = next;
            if self.selected_row < self.scroll_row {
                self.scroll_row = self.selected_row;
            } else if self.selected_row >= self.scroll_row + self.visible_capacity() {
                self.scroll_row = self.selected_row + 1 - 10;
            }
            self.sync_sel_spring(false);
            self.request_visible_icons();
            self.refresh_selected_preview();
            self.last_frame = Instant::now();
            self.invalidate();
        }
    }

    fn scroll_by(&mut self, rows: isize) {
        if self.report.hits.len() <= self.visible_capacity() {
            return;
        }
        let max_scroll = self.report.hits.len().saturating_sub(10);
        let next = (self.scroll_row as isize + rows).clamp(0, max_scroll as isize) as usize;
        if next != self.scroll_row {
            self.scroll_row = next;
            let cap = self.visible_capacity();
            if self.selected_row < self.scroll_row {
                self.selected_row = self.scroll_row;
            } else if self.selected_row >= self.scroll_row + cap {
                self.selected_row = self.scroll_row + cap - 1;
            }
            self.sync_sel_spring(true);
            self.request_visible_icons();
            self.refresh_selected_preview();
            self.invalidate();
        }
    }

    fn run_benchmark_overlay(&mut self) {
        self.bench_rows = self.index.run_benchmark_suite();
        self.bench_open = true;
        self.invalidate();
    }

    fn hit_test(&self, x: f32, y: f32) -> DemoHit {
        if self.bench_open {
            if self.rect_bench_close.contains(x, y) {
                return DemoHit::BenchClose;
            }
            if !self.rect_bench_panel.contains(x, y) {
                return DemoHit::BenchBackdrop;
            }
            return DemoHit::None;
        }
        if self.rect_close.contains(x, y) {
            return DemoHit::CloseBtn;
        }
        if self.rect_theme.contains(x, y) {
            return DemoHit::ThemeBtn;
        }
        if self.rect_bench.contains(x, y) {
            return DemoHit::BenchBtn;
        }
        if self.rect_engine.contains(x, y) {
            return DemoHit::EngineBtn;
        }
        if self.rect_header.contains(x, y) {
            return DemoHit::HeaderDrag;
        }
        if !self.query.is_empty() && self.rect_clear.contains(x, y) {
            return DemoHit::SearchClear;
        }
        if self.rect_search.contains(x, y) {
            return DemoHit::SearchBox;
        }
        for (i, r) in self.filter_rects.iter().enumerate() {
            if r.contains(x, y) {
                return DemoHit::FilterChip(i);
            }
        }
        for (i, r) in self.sample_rects.iter().enumerate() {
            if r.contains(x, y) {
                return DemoHit::SampleChip(i);
            }
        }
        if self.rect_dedupe.contains(x, y) {
            return DemoHit::DedupeBtn;
        }
        if self.selected_doc().is_some() {
            if self.rect_open.contains(x, y) {
                return DemoHit::OpenBtn;
            }
            if self.rect_reveal.contains(x, y) {
                return DemoHit::RevealBtn;
            }
        }
        if self.rect_list.contains(x, y) {
            let cap = self.visible_capacity();
            let end = (self.scroll_row + cap).min(self.report.hits.len());
            for abs_idx in self.scroll_row..end {
                if let Some(r) = self.row_rect(abs_idx) {
                    if r.contains(x, y) {
                        return DemoHit::Row(abs_idx);
                    }
                }
            }
        }
        DemoHit::None
    }

    fn dip_from_lparam(&self, lparam: LPARAM) -> (f32, f32) {
        let px = (lparam.0 & 0xFFFF) as i16 as f32;
        let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi / 96.0;
        (px / scale, py / scale)
    }

    fn drain_icons(&mut self) {
        let icons = self.icon_loader.take_icons();
        let previews = self.icon_loader.take_previews();
        if let Some(d2d) = &mut self.d2d {
            for img in &icons {
                d2d.upload_icon(img);
            }
            for img in &previews {
                d2d.upload_preview(img);
            }
        }
        if !icons.is_empty() || !previews.is_empty() {
            self.invalidate();
        }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd, None, false);
        }
    }

    fn step_and_render(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;
        self.sel_y_spring.step(dt);
        self.sel_h_spring.step(dt);
        self.chip_x_spring.step(dt);
        self.chip_w_spring.step(dt);
        self.paint();
    }

    fn paint(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let pw = (rc.right - rc.left).max(1) as u32;
        let ph = (rc.bottom - rc.top).max(1) as u32;
        let dpi = self.dpi;
        let selected_doc = self.selected_doc().cloned();
        let hero_mode = self.has_hero_view();
        let cap = self.visible_capacity();
        let end = (self.scroll_row + cap).min(self.report.hits.len());
        let row_rects: Vec<(usize, RectF)> = (self.scroll_row..end)
            .filter_map(|i| self.row_rect(i).map(|r| (i, r)))
            .collect();
        let hero_rect = if hero_mode {
            row_rects.first().filter(|(i, _)| *i == 0).map(|(_, r)| *r)
        } else {
            None
        };

        let Some(d2d) = &mut self.d2d else {
            return;
        };
        if !d2d.ensure_target(self.hwnd, pw, ph, dpi) {
            return;
        }
        let Some(gpu) = d2d.gpu.as_ref() else {
            return;
        };
        let ctx = &gpu.ctx;
        let theme = self.theme;
        let surface_bg = if theme.is_dark {
            Rgba::from_hex_alpha(0x101C26, 0.96)
        } else {
            Rgba::from_hex_alpha(0xEFF5FA, 0.96)
        };
        let card_bg = if theme.is_dark {
            Rgba::from_hex_alpha(0x162533, 0.92)
        } else {
            Rgba::from_hex_alpha(0xF7FBFE, 0.92)
        };
        let search_focused_bg = if theme.is_dark {
            Rgba::from_hex_alpha(0x1B2E3E, 0.98)
        } else {
            Rgba::from_hex_alpha(0xFAFDFF, 0.98)
        };
        let subtle_bg = if theme.is_dark {
            Rgba::from_hex_alpha(0x1E3142, 0.85)
        } else {
            Rgba::from_hex_alpha(0xE3EEF6, 0.85)
        };

        unsafe {
            ctx.BeginDraw();
            ctx.Clear(Some(&d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0))));

            // Main frosted shell container
            if let Some(b) = d2d.brush_with(surface_bg) {
                ctx.FillRoundedRectangle(&round_rect_f(0.0, 0.0, DEMO_W_DIP, DEMO_H_DIP, 18.0), b);
            }
            if let Some(b) = d2d.brush_with(theme.pill_border) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(0.5, 0.5, DEMO_W_DIP - 1.0, DEMO_H_DIP - 1.0, 18.0),
                    b,
                    1.0,
                    None,
                );
            }

            // Header bar
            d2d.draw_text_clipped(
                &format!(
                    "Kori Search V2 智能检索  ·  已索引 {} 项（缓存 {:.0}ms + 建库 {:.0}ms）",
                    self.meta.desktop_count + self.meta.pc_count,
                    self.meta.cache_load_ms,
                    self.meta.index_build_ms
                ),
                &d2d.formats.section,
                rect_f(24.0, 14.0, 560.0, 22.0),
                theme.ink_secondary,
            );

            // Top action buttons
            let engine_label = if self.use_v1_linear {
                "F2: V1 线性全扫"
            } else {
                "F2: V2 极速倒排"
            };
            draw_pill_btn(
                d2d,
                self.rect_engine,
                engine_label,
                !self.use_v1_linear,
                self.hover == DemoHit::EngineBtn,
                theme,
                subtle_bg,
            );
            draw_pill_btn(
                d2d,
                self.rect_bench,
                "F5: 12 项压测",
                self.bench_open,
                self.hover == DemoHit::BenchBtn,
                theme,
                subtle_bg,
            );
            draw_pill_btn(
                d2d,
                self.rect_theme,
                self.theme_mode.label(),
                false,
                self.hover == DemoHit::ThemeBtn,
                theme,
                subtle_bg,
            );
            draw_pill_btn(
                d2d,
                self.rect_close,
                "×",
                false,
                self.hover == DemoHit::CloseBtn,
                theme,
                subtle_bg,
            );

            // Search bar capsule with unmistakable active-input focus halo
            if self.search_focused {
                if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.16)) {
                    ctx.DrawRoundedRectangle(
                        &round_rect_f(
                            self.rect_search.x - 1.5,
                            self.rect_search.y - 1.5,
                            self.rect_search.w + 3.0,
                            self.rect_search.h + 3.0,
                            15.5,
                        ),
                        b,
                        3.5,
                        None,
                    );
                }
            }
            if let Some(b) = d2d.brush_with(if self.search_focused {
                search_focused_bg
            } else {
                card_bg
            }) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(
                        self.rect_search.x,
                        self.rect_search.y,
                        self.rect_search.w,
                        self.rect_search.h,
                        14.0,
                    ),
                    b,
                );
            }
            let border_color = if self.search_focused {
                theme.accent.with_alpha(0.85)
            } else {
                theme.pill_border
            };
            if let Some(b) = d2d.brush_with(border_color) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(
                        self.rect_search.x + 0.5,
                        self.rect_search.y + 0.5,
                        self.rect_search.w - 1.0,
                        self.rect_search.h - 1.0,
                        14.0,
                    ),
                    b,
                    if self.search_focused { 1.6 } else { 1.0 },
                    None,
                );
            }

            // Magnifier vector icon
            if let Some(b) = d2d.brush_with(if self.search_focused {
                theme.accent
            } else {
                theme.ink_muted
            }) {
                let cx = self.rect_search.x + 22.0;
                let cy = self.rect_search.y + 24.0;
                ctx.DrawEllipse(
                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                        point: windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                            x: cx,
                            y: cy,
                        },
                        radiusX: 7.0,
                        radiusY: 7.0,
                    },
                    b,
                    1.9,
                    None,
                );
                ctx.DrawLine(
                    windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                        x: cx + 5.0,
                        y: cy + 5.0,
                    },
                    windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                        x: cx + 10.5,
                        y: cy + 10.5,
                    },
                    b,
                    1.9,
                    None,
                );
            }

            // Telemetry badge + Input-Ready badge inside search bar right
            let latency_txt = if self.report.elapsed_us < 1000 {
                format!(
                    "{} µs · 剪枝 {:.1}% · {} 候选",
                    self.report.elapsed_us,
                    self.report.pruned_pct,
                    self.report.candidates_evaluated
                )
            } else {
                format!(
                    "{:.2} ms · 剪枝 {:.1}% · {} 候选",
                    self.report.elapsed_us as f64 / 1000.0,
                    self.report.pruned_pct,
                    self.report.candidates_evaluated
                )
            };
            let badge_w = 242.0;
            let badge_x = if self.query.is_empty() {
                self.rect_search.x + self.rect_search.w - badge_w - 14.0
            } else {
                self.rect_clear.x - badge_w - 10.0
            };
            let badge_r = RectF::new(badge_x, self.rect_search.y + 12.0, badge_w, 28.0);
            if let Some(b) = d2d.brush_with(theme.accent_soft) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(badge_r.x, badge_r.y, badge_r.w, badge_r.h, 8.0),
                    b,
                );
            }
            d2d.draw_text_clipped(
                &latency_txt,
                &d2d.formats.status,
                rect_f(badge_r.x + 6.0, badge_r.y + 4.0, badge_r.w - 12.0, 20.0),
                theme.accent,
            );

            let mut text_limit_x = badge_r.x - 10.0;
            if self.query.is_empty() && self.search_focused {
                let ready_w = 78.0;
                let ready_x = badge_r.x - ready_w - 8.0;
                text_limit_x = ready_x - 10.0;
                if let Some(b) = d2d.brush_with(theme.mint.with_alpha(0.16)) {
                    ctx.FillRoundedRectangle(
                        &round_rect_f(ready_x, self.rect_search.y + 14.0, ready_w, 24.0, 7.0),
                        b,
                    );
                }
                if let Some(b) = d2d.brush_with(theme.mint) {
                    ctx.FillEllipse(
                        &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                                x: ready_x + 11.0,
                                y: self.rect_search.y + 26.0,
                            },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        b,
                    );
                }
                d2d.draw_text_clipped(
                    "输入就绪",
                    &d2d.formats.badge,
                    rect_f(ready_x + 15.0, self.rect_search.y + 16.0, ready_w - 18.0, 20.0),
                    theme.mint,
                );
            }

            // Search query text / placeholder + blinking caret + Ctrl+A highlight
            let text_x = self.rect_search.x + 44.0;
            let text_w = (text_limit_x - text_x).max(120.0);
            let text_rect = rect_f(text_x, self.rect_search.y + 8.0, text_w, 36.0);
            if self.query.is_empty() {
                let placeholder = if self.search_focused {
                    "直接打字即可搜索 · 拼音 (wx) / 语义 (修图软件) / 语法 (ext:rs)"
                } else {
                    "点击此处开始输入 · 支持拼音 / 语义 / ext:后缀"
                };
                if self.search_focused && self.caret_visible {
                    if let Some(b) = d2d.brush_with(theme.accent) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(text_x, self.rect_search.y + 14.0, 2.2, 24.0, 1.0),
                            b,
                        );
                    }
                }
                d2d.draw_text_clipped(
                    placeholder,
                    &d2d.formats.search,
                    rect_f(text_x + 5.0, text_rect.top, (text_w - 5.0).max(60.0), 36.0),
                    theme.ink_muted,
                );
            } else {
                let qw = d2d
                    .measure_text_width(21, &self.query, &d2d.formats.search)
                    .min(text_w - 6.0);
                if self.select_all {
                    if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.26)) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(
                                text_x - 3.0,
                                self.rect_search.y + 12.0,
                                (qw + 6.0).min(text_w),
                                28.0,
                                5.0,
                            ),
                            b,
                        );
                    }
                }
                d2d.draw_text_clipped(&self.query, &d2d.formats.search, text_rect, theme.ink_primary);
                if self.search_focused && self.caret_visible && !self.select_all {
                    if let Some(b) = d2d.brush_with(theme.accent) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(
                                text_x + qw + 2.0,
                                self.rect_search.y + 14.0,
                                2.2,
                                24.0,
                                1.0,
                            ),
                            b,
                        );
                    }
                }
                let clr_bg = if self.hover == DemoHit::SearchClear {
                    theme.pill_hover
                } else {
                    subtle_bg
                };
                if let Some(b) = d2d.brush_with(clr_bg) {
                    ctx.FillRoundedRectangle(
                        &round_rect_f(
                            self.rect_clear.x,
                            self.rect_clear.y,
                            self.rect_clear.w,
                            self.rect_clear.h,
                            13.0,
                        ),
                        b,
                    );
                }
                d2d.draw_text_clipped(
                    "×",
                    &d2d.formats.chip,
                    rect_f(
                        self.rect_clear.x,
                        self.rect_clear.y,
                        self.rect_clear.w,
                        self.rect_clear.h,
                    ),
                    theme.ink_primary,
                );
            }

            // Filter pills with gliding indicator
            if let Some(b) = d2d.brush_with(theme.accent_soft) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(
                        self.chip_x_spring.value,
                        114.0,
                        self.chip_w_spring.value,
                        28.0,
                        9.0,
                    ),
                    b,
                );
            }
            for (i, flt) in SearchFilter::ALL.iter().enumerate() {
                if let Some(&r) = self.filter_rects.get(i) {
                    let active = *flt == self.filter;
                    let hov = self.hover == DemoHit::FilterChip(i);
                    if hov && !active {
                        if let Some(b) = d2d.brush_with(subtle_bg) {
                            ctx.FillRoundedRectangle(&round_rect_f(r.x, r.y, r.w, r.h, 9.0), b);
                        }
                    }
                    d2d.draw_text_clipped(
                        flt.label(),
                        &d2d.formats.status,
                        rect_f(r.x, r.y + 4.0, r.w, 20.0),
                        if active {
                            theme.accent
                        } else {
                            theme.ink_secondary
                        },
                    );
                }
            }

            // Sample query quick-test chips
            for (i, &sq) in SAMPLE_QUERIES.iter().enumerate() {
                if let Some(&r) = self.sample_rects.get(i) {
                    let hov = self.hover == DemoHit::SampleChip(i);
                    if let Some(b) = d2d.brush_with(if hov { theme.accent_soft } else { subtle_bg })
                    {
                        ctx.FillRoundedRectangle(&round_rect_f(r.x, r.y, r.w, r.h, 8.0), b);
                    }
                    d2d.draw_text_clipped(
                        sq,
                        &d2d.formats.badge,
                        rect_f(r.x, r.y + 2.0, r.w, 20.0),
                        if hov { theme.accent } else { theme.ink_muted },
                    );
                }
            }

            // Left Results Container
            if let Some(b) = d2d.brush_with(card_bg) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(
                        self.rect_list.x,
                        self.rect_list.y,
                        self.rect_list.w,
                        self.rect_list.h,
                        14.0,
                    ),
                    b,
                );
            }
            if let Some(b) = d2d.brush_with(theme.pill_border) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(
                        self.rect_list.x + 0.5,
                        self.rect_list.y + 0.5,
                        self.rect_list.w - 1.0,
                        self.rect_list.h - 1.0,
                        14.0,
                    ),
                    b,
                    1.0,
                    None,
                );
            }

            // List Header + Same-Name Dedupe Toggle
            let list_hdr = if self.query.trim().is_empty() {
                "为你推荐 · 桌面与近期常用"
            } else if hero_mode {
                "最佳智能推荐"
            } else {
                "匹配结果列表"
            };
            d2d.draw_text_clipped(
                list_hdr,
                &d2d.formats.section,
                rect_f(self.rect_list.x + 16.0, self.rect_list.y + 8.0, 260.0, 22.0),
                if hero_mode {
                    theme.accent
                } else {
                    theme.ink_secondary
                },
            );
            draw_pill_btn(
                d2d,
                self.rect_dedupe,
                if self.dedupe_same_name {
                    "F3: 同名优选"
                } else {
                    "F3: 展开同名"
                },
                self.dedupe_same_name,
                self.hover == DemoHit::DedupeBtn,
                theme,
                subtle_bg,
            );

            if self.report.hits.is_empty() {
                d2d.draw_text_clipped(
                    "无匹配项 — 可试试输入拼音缩写、语义词或 ext:后缀",
                    &d2d.formats.section,
                    rect_f(self.rect_list.x + 28.0, self.rect_list.y + 220.0, 580.0, 28.0),
                    theme.ink_muted,
                );
            } else {
                // Draw Hero Top-Hit subtle backdrop before selection highlight
                if let Some(hr) = hero_rect {
                    if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.32)) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(hr.x, hr.y, hr.w, hr.h, 12.0),
                            b,
                        );
                    }
                    if let Some(b) = d2d.brush_with(theme.accent) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(hr.x, hr.y + 10.0, 3.5, hr.h - 20.0, 2.0),
                            b,
                        );
                    }
                    let rem = self.report.hits.len().saturating_sub(1);
                    let sub_hdr = if rem > 0 {
                        format!("其他匹配结果 · 共 {rem} 项")
                    } else {
                        "无更多匹配项".to_string()
                    };
                    d2d.draw_text_clipped(
                        &sub_hdr,
                        &d2d.formats.list_sub,
                        rect_f(
                            self.rect_list.x + 16.0,
                            hr.y + hr.h + 8.0,
                            280.0,
                            20.0,
                        ),
                        theme.ink_muted,
                    );
                }

                // Spring-gliding selection highlight pill
                let sel_rect = round_rect_f(
                    self.rect_list.x + 10.0,
                    self.sel_y_spring.value,
                    self.rect_list.w - 28.0,
                    self.sel_h_spring.value,
                    if self.sel_h_spring.value > 54.0 {
                        12.0
                    } else {
                        10.0
                    },
                );
                if let Some(b) = d2d.brush_with(theme.tile_selected) {
                    ctx.FillRoundedRectangle(&sel_rect, b);
                }
                if let Some(b) = d2d.brush_with(theme.tile_selected_border) {
                    ctx.DrawRoundedRectangle(&sel_rect, b, 1.1, None);
                }

                for &(abs_idx, r) in &row_rects {
                    let hit = &self.report.hits[abs_idx];
                    let Some(doc) = self.index.doc(hit.doc_id) else {
                        continue;
                    };

                    if self.hover == DemoHit::Row(abs_idx) && abs_idx != self.selected_row {
                        if let Some(b) = d2d.brush_with(subtle_bg.with_alpha(0.45)) {
                            ctx.FillRoundedRectangle(
                                &round_rect_f(
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                    if hero_mode && abs_idx == 0 { 12.0 } else { 10.0 },
                                ),
                                b,
                            );
                        }
                    }

                    let friendly_dir = friendly_parent_path(&doc.path);

                    if hero_mode && abs_idx == 0 {
                        // Hero Top-Hit card layout
                        let ix = r.x + 14.0;
                        let iy = r.y + 15.0;
                        let isz = 38.0;
                        if let Some(bmp) = d2d.icons.get(&doc.path_lower) {
                            ctx.DrawBitmap(
                                bmp,
                                Some(&rect_f(ix, iy, isz, isz)),
                                1.0,
                                windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                                None,
                                None,
                            );
                        } else {
                            let (bg_c, fg_c) = theme.badge_colors(doc.category);
                            if let Some(b) = d2d.brush_with(bg_c) {
                                ctx.FillRoundedRectangle(
                                    &round_rect_f(ix, iy, isz, isz, 9.0),
                                    b,
                                );
                            }
                            d2d.draw_text_clipped(
                                doc.category.short_tag(),
                                &d2d.formats.badge,
                                rect_f(ix, iy, isz, isz),
                                fg_c,
                            );
                        }

                        // Right side: reason badge + alt_count badge + Enter cue
                        let enter_x = r.x + r.w - 64.0;
                        d2d.draw_text_clipped(
                            "↵ 打开",
                            &d2d.formats.list_meta,
                            rect_f(enter_x, r.y + 10.0, 52.0, 20.0),
                            theme.accent,
                        );
                        let sz_txt = if doc.is_dir {
                            "文件夹".to_string()
                        } else {
                            format_size(doc.size_bytes)
                        };
                        d2d.draw_text_clipped(
                            &sz_txt,
                            &d2d.formats.list_meta,
                            rect_f(enter_x - 20.0, r.y + 36.0, 72.0, 18.0),
                            theme.ink_muted,
                        );

                        let mut right_edge = enter_x - 10.0;
                        if hit.alt_count > 0 {
                            let alt_lbl = format!("+{} 同名", hit.alt_count);
                            let aw = 58.0;
                            let ax = right_edge - aw;
                            if let Some(b) = d2d.brush_with(subtle_bg) {
                                ctx.FillRoundedRectangle(
                                    &round_rect_f(ax, r.y + 11.0, aw, 20.0, 6.0),
                                    b,
                                );
                            }
                            d2d.draw_text_clipped(
                                &alt_lbl,
                                &d2d.formats.badge,
                                rect_f(ax, r.y + 11.0, aw, 20.0),
                                theme.ink_secondary,
                            );
                            right_edge = ax - 6.0;
                        }

                        if !hit.reason_tag.is_empty() {
                            let r_lbl = format!("★ {}", hit.reason_tag);
                            let rw = 76.0;
                            let rx = right_edge - rw;
                            if let Some(b) = d2d.brush_with(theme.accent_soft) {
                                ctx.FillRoundedRectangle(
                                    &round_rect_f(rx, r.y + 11.0, rw, 20.0, 6.0),
                                    b,
                                );
                            }
                            d2d.draw_text_clipped(
                                &r_lbl,
                                &d2d.formats.badge,
                                rect_f(rx, r.y + 11.0, rw, 20.0),
                                theme.accent,
                            );
                            right_edge = rx - 8.0;
                        }

                        let title_x = ix + isz + 14.0;
                        let title_w = (right_edge - title_x).max(120.0);
                        d2d.draw_text_highlighted(
                            &doc.name,
                            &d2d.formats.hero_title_left,
                            rect_f(title_x, r.y + 10.0, title_w, 24.0),
                            theme.ink_primary,
                            theme.accent,
                            &hit.highlight_utf16,
                        );
                        d2d.draw_text_clipped(
                            &format!("{} · {}", doc.category.label(), friendly_dir),
                            &d2d.formats.list_sub,
                            rect_f(title_x, r.y + 36.0, (enter_x - 28.0 - title_x).max(140.0), 18.0),
                            theme.ink_secondary,
                        );
                    } else {
                        // Standard clean row layout (44px card inside 48px slot)
                        let ix = r.x + 12.0;
                        let iy = r.y + 7.0;
                        let isz = 30.0;
                        if let Some(bmp) = d2d.icons.get(&doc.path_lower) {
                            ctx.DrawBitmap(
                                bmp,
                                Some(&rect_f(ix, iy, isz, isz)),
                                1.0,
                                windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                                None,
                                None,
                            );
                        } else {
                            let (bg_c, fg_c) = theme.badge_colors(doc.category);
                            if let Some(b) = d2d.brush_with(bg_c) {
                                ctx.FillRoundedRectangle(
                                    &round_rect_f(ix, iy, isz, isz, 7.0),
                                    b,
                                );
                            }
                            d2d.draw_text_clipped(
                                doc.category.short_tag(),
                                &d2d.formats.badge,
                                rect_f(ix, iy, isz, isz),
                                fg_c,
                            );
                        }

                        let kind_x = r.x + r.w - 130.0;
                        if hit.alt_count > 0 {
                            let alt_lbl = format!("+{}", hit.alt_count);
                            if let Some(b) = d2d.brush_with(subtle_bg) {
                                ctx.FillRoundedRectangle(
                                    &round_rect_f(kind_x - 34.0, r.y + 12.0, 28.0, 20.0, 6.0),
                                    b,
                                );
                            }
                            d2d.draw_text_clipped(
                                &alt_lbl,
                                &d2d.formats.badge,
                                rect_f(kind_x - 34.0, r.y + 12.0, 28.0, 20.0),
                                theme.ink_muted,
                            );
                        }
                        if let Some(b) = d2d.brush_with(theme.tag_bg) {
                            ctx.FillRoundedRectangle(
                                &round_rect_f(kind_x, r.y + 12.0, 44.0, 20.0, 6.0),
                                b,
                            );
                        }
                        d2d.draw_text_clipped(
                            hit.match_kind.label(),
                            &d2d.formats.badge,
                            rect_f(kind_x, r.y + 12.0, 44.0, 20.0),
                            theme.tag_fg,
                        );

                        let sz_txt = if doc.is_dir {
                            "文件夹".to_string()
                        } else {
                            format_size(doc.size_bytes)
                        };
                        d2d.draw_text_clipped(
                            &sz_txt,
                            &d2d.formats.list_meta,
                            rect_f(kind_x + 48.0, r.y + 12.0, 72.0, 20.0),
                            theme.ink_muted,
                        );

                        let title_x = ix + isz + 12.0;
                        let title_limit = if hit.alt_count > 0 {
                            kind_x - 40.0
                        } else {
                            kind_x - 10.0
                        };
                        let title_w = (title_limit - title_x).max(120.0);
                        d2d.draw_text_highlighted(
                            &doc.name,
                            &d2d.formats.list_title,
                            rect_f(title_x, r.y + 4.0, title_w, 20.0),
                            theme.ink_primary,
                            theme.accent,
                            &hit.highlight_utf16,
                        );
                        d2d.draw_text_clipped(
                            &friendly_dir,
                            &d2d.formats.list_sub,
                            rect_f(title_x, r.y + 23.0, title_w, 16.0),
                            theme.ink_muted,
                        );
                    }
                }

                // Sleek vertical scrollbar thumb when results overflow visible capacity
                if self.report.hits.len() > cap {
                    let track_x = self.rect_list.x + self.rect_list.w - 10.0;
                    let track_y = self.rect_list.y + 38.0;
                    let track_h = self.rect_list.h - 48.0;
                    if let Some(b) = d2d.brush_with(subtle_bg.with_alpha(0.5)) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(track_x, track_y, 4.0, track_h, 2.0),
                            b,
                        );
                    }
                    let total_n = self.report.hits.len() as f32;
                    let thumb_h = ((cap as f32 / total_n) * track_h).clamp(28.0, track_h);
                    let max_scroll = (self.report.hits.len().saturating_sub(10)).max(1) as f32;
                    let ratio = (self.scroll_row as f32 / max_scroll).clamp(0.0, 1.0);
                    let thumb_y = track_y + ratio * (track_h - thumb_h);
                    if let Some(b) = d2d.brush_with(theme.scrollbar_thumb) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(track_x, thumb_y, 4.0, thumb_h, 2.0),
                            b,
                        );
                    }
                }
            }

            // Right Top Card: Selected Item Inspector
            let right_x = 684.0f32;
            let right_w = DEMO_W_DIP - right_x - 24.0;
            let insp_rect = RectF::new(right_x, 156.0, right_w, 316.0);
            if let Some(b) = d2d.brush_with(card_bg) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(insp_rect.x, insp_rect.y, insp_rect.w, insp_rect.h, 14.0),
                    b,
                );
            }
            if let Some(b) = d2d.brush_with(theme.pill_border) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(
                        insp_rect.x + 0.5,
                        insp_rect.y + 0.5,
                        insp_rect.w - 1.0,
                        insp_rect.h - 1.0,
                        14.0,
                    ),
                    b,
                    1.0,
                    None,
                );
            }

            if let Some(doc) = selected_doc {
                let icon_box = rect_f(right_x + 18.0, 174.0, 56.0, 56.0);
                if let Some((pk, bmp)) = &d2d.preview_bitmap {
                    if *pk == doc.path_lower {
                        ctx.DrawBitmap(
                            bmp,
                            Some(&icon_box),
                            1.0,
                            windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    } else if let Some(bmp2) = d2d.icons.get(&doc.path_lower) {
                        ctx.DrawBitmap(
                            bmp2,
                            Some(&icon_box),
                            1.0,
                            windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                } else if let Some(bmp2) = d2d.icons.get(&doc.path_lower) {
                    ctx.DrawBitmap(
                        bmp2,
                        Some(&icon_box),
                        1.0,
                        windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                } else {
                    let (bg_c, fg_c) = theme.badge_colors(doc.category);
                    if let Some(b) = d2d.brush_with(bg_c) {
                        ctx.FillRoundedRectangle(
                            &round_rect_f(icon_box.left, icon_box.top, 56.0, 56.0, 12.0),
                            b,
                        );
                    }
                    d2d.draw_text_clipped(
                        doc.category.short_tag(),
                        &d2d.formats.chip,
                        icon_box,
                        fg_c,
                    );
                }

                d2d.draw_text_clipped(
                    &doc.name,
                    &d2d.formats.preview_title,
                    rect_f(right_x + 86.0, 174.0, right_w - 104.0, 44.0),
                    theme.ink_primary,
                );
                let meta_line = format!(
                    "{} · {} · {}",
                    doc.category.label(),
                    friendly_parent_path(&doc.path),
                    if doc.is_dir {
                        "目录".to_string()
                    } else {
                        format_size(doc.size_bytes)
                    }
                );
                d2d.draw_text_clipped(
                    &meta_line,
                    &d2d.formats.list_sub,
                    rect_f(right_x + 86.0, 218.0, right_w - 104.0, 22.0),
                    theme.ink_secondary,
                );

                // Path or text preview box
                let body_r = rect_f(right_x + 18.0, 246.0, right_w - 36.0, 162.0);
                if let Some(b) = d2d.brush_with(subtle_bg.with_alpha(0.65)) {
                    ctx.FillRoundedRectangle(
                        &round_rect_f(
                            body_r.left,
                            body_r.top,
                            body_r.right - body_r.left,
                            body_r.bottom - body_r.top,
                            10.0,
                        ),
                        b,
                    );
                }
                let body_txt = if let Some((p, snip)) = &self.preview_text {
                    if *p == doc.path {
                        format!("路径: {}\n\n{}", doc.path.display(), snip)
                    } else {
                        format!("路径: {}", doc.path.display())
                    }
                } else {
                    format!("路径:\n{}", doc.path.display())
                };
                d2d.draw_text_clipped(
                    &body_txt,
                    &d2d.formats.preview_body,
                    rect_f(
                        body_r.left + 10.0,
                        body_r.top + 8.0,
                        (body_r.right - body_r.left) - 20.0,
                        (body_r.bottom - body_r.top) - 16.0,
                    ),
                    theme.ink_secondary,
                );

                draw_pill_btn(
                    d2d,
                    self.rect_open,
                    "打开 (Enter)",
                    true,
                    self.hover == DemoHit::OpenBtn,
                    theme,
                    subtle_bg,
                );
                draw_pill_btn(
                    d2d,
                    self.rect_reveal,
                    "定位目录 (Ctrl+Enter)",
                    false,
                    self.hover == DemoHit::RevealBtn,
                    theme,
                    subtle_bg,
                );
            }

            // Right Bottom Card: Multi-Index Telemetry
            let tel_rect = RectF::new(right_x, 484.0, right_w, 204.0);
            if let Some(b) = d2d.brush_with(card_bg) {
                ctx.FillRoundedRectangle(
                    &round_rect_f(tel_rect.x, tel_rect.y, tel_rect.w, tel_rect.h, 14.0),
                    b,
                );
            }
            if let Some(b) = d2d.brush_with(theme.pill_border) {
                ctx.DrawRoundedRectangle(
                    &round_rect_f(
                        tel_rect.x + 0.5,
                        tel_rect.y + 0.5,
                        tel_rect.w - 1.0,
                        tel_rect.h - 1.0,
                        14.0,
                    ),
                    b,
                    1.0,
                    None,
                );
            }

            let stats = self.index.stats();
            d2d.draw_text_clipped(
                "多维倒排与智能推荐遥测",
                &d2d.formats.section,
                rect_f(tel_rect.x + 18.0, tel_rect.y + 14.0, right_w - 36.0, 22.0),
                theme.ink_primary,
            );
            let learned_n = self.usage.records.len();
            let tel_body = format!(
                "引擎模式：{}\n索引规模：{} 项（建库 {:.1} ms）\nTrigram / Bigram：{} + {} 键\n同名优选：{}（已学习 {} 个常用项）\n本次耗时：{} µs ({:.3} ms)\n候选评估：{} / {}（剪枝 {:.2}%）",
                if self.use_v1_linear {
                    "V1 线性全扫对照"
                } else {
                    "V2 倒排 + 意图推荐"
                },
                stats.total_docs,
                stats.build_ms,
                stats.trigram_keys,
                stats.bigram_keys,
                if self.dedupe_same_name { "开启" } else { "关闭" },
                learned_n,
                self.report.elapsed_us,
                self.report.elapsed_us as f64 / 1000.0,
                self.report.candidates_evaluated,
                self.report.total_docs,
                self.report.pruned_pct,
            );
            d2d.draw_text_clipped(
                &tel_body,
                &d2d.formats.preview_body,
                rect_f(tel_rect.x + 18.0, tel_rect.y + 42.0, right_w - 36.0, 152.0),
                theme.ink_secondary,
            );

            // Footer hints
            d2d.draw_text_clipped(
                "↑↓ 选择  ·  Enter 打开并记忆偏好  ·  Ctrl+Enter 定位目录  ·  Tab 分类  ·  F2 V2/V1  ·  F3 同名优选  ·  F5 压测  ·  Esc 清空/退出",
                &d2d.formats.status,
                rect_f(24.0, DEMO_H_DIP - 34.0, DEMO_W_DIP - 48.0, 22.0),
                theme.ink_muted,
            );

            // Benchmark Modal Overlay
            if self.bench_open {
                if let Some(b) = d2d.brush_with(Rgba::new(0.02, 0.04, 0.07, 0.56)) {
                    ctx.FillRoundedRectangle(
                        &round_rect_f(0.0, 0.0, DEMO_W_DIP, DEMO_H_DIP, 18.0),
                        b,
                    );
                }
                let bp = self.rect_bench_panel;
                if let Some(b) = d2d.brush_with(surface_bg) {
                    ctx.FillRoundedRectangle(&round_rect_f(bp.x, bp.y, bp.w, bp.h, 16.0), b);
                }
                if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.45)) {
                    ctx.DrawRoundedRectangle(
                        &round_rect_f(bp.x + 0.5, bp.y + 0.5, bp.w - 1.0, bp.h - 1.0, 16.0),
                        b,
                        1.2,
                        None,
                    );
                }
                let avg_speedup = if self.bench_rows.is_empty() {
                    0.0
                } else {
                    self.bench_rows.iter().map(|r| r.speedup).sum::<f32>()
                        / self.bench_rows.len() as f32
                };
                d2d.draw_text_clipped(
                    &format!(
                        "12 项实测对比：V2 多维倒排 vs V1 线性全扫（{} 项 · 平均加速 {:.1}x）",
                        stats.total_docs, avg_speedup
                    ),
                    &d2d.formats.preview_title,
                    rect_f(bp.x + 22.0, bp.y + 14.0, bp.w - 130.0, 28.0),
                    theme.ink_primary,
                );
                draw_pill_btn(
                    d2d,
                    self.rect_bench_close,
                    "关闭 Esc",
                    false,
                    self.hover == DemoHit::BenchClose,
                    theme,
                    subtle_bg,
                );

                let hy = bp.y + 54.0;
                d2d.draw_text_clipped(
                    "查询词",
                    &d2d.formats.section,
                    rect_f(bp.x + 24.0, hy, 130.0, 22.0),
                    theme.ink_muted,
                );
                d2d.draw_text_clipped(
                    "V2 耗时",
                    &d2d.formats.section,
                    rect_f(bp.x + 165.0, hy, 95.0, 22.0),
                    theme.accent,
                );
                d2d.draw_text_clipped(
                    "V1 全扫",
                    &d2d.formats.section,
                    rect_f(bp.x + 270.0, hy, 95.0, 22.0),
                    theme.ink_muted,
                );
                d2d.draw_text_clipped(
                    "加速比",
                    &d2d.formats.section,
                    rect_f(bp.x + 375.0, hy, 85.0, 22.0),
                    theme.ink_muted,
                );
                d2d.draw_text_clipped(
                    "剪枝率",
                    &d2d.formats.section,
                    rect_f(bp.x + 470.0, hy, 85.0, 22.0),
                    theme.ink_muted,
                );
                d2d.draw_text_clipped(
                    "命中 / 首条智能推荐",
                    &d2d.formats.section,
                    rect_f(bp.x + 565.0, hy, bp.w - 590.0, 22.0),
                    theme.ink_muted,
                );

                for (i, row) in self.bench_rows.iter().enumerate() {
                    let ry = hy + 30.0 + i as f32 * 39.0;
                    if i % 2 == 0 {
                        if let Some(b) = d2d.brush_with(subtle_bg.with_alpha(0.45)) {
                            ctx.FillRoundedRectangle(
                                &round_rect_f(bp.x + 18.0, ry, bp.w - 36.0, 34.0, 8.0),
                                b,
                            );
                        }
                    }
                    let v2_str = if row.v2_us < 1000 {
                        format!("{} µs", row.v2_us)
                    } else {
                        format!("{:.2} ms", row.v2_us as f64 / 1000.0)
                    };
                    let v1_str = format!("{:.2} ms", row.v1_us as f64 / 1000.0);
                    d2d.draw_text_clipped(
                        &row.query,
                        &d2d.formats.list_title,
                        rect_f(bp.x + 24.0, ry + 6.0, 130.0, 22.0),
                        theme.ink_primary,
                    );
                    d2d.draw_text_clipped(
                        &v2_str,
                        &d2d.formats.list_title,
                        rect_f(bp.x + 165.0, ry + 6.0, 95.0, 22.0),
                        theme.accent,
                    );
                    d2d.draw_text_clipped(
                        &v1_str,
                        &d2d.formats.list_title,
                        rect_f(bp.x + 270.0, ry + 6.0, 95.0, 22.0),
                        theme.ink_secondary,
                    );
                    d2d.draw_text_clipped(
                        &format!("{:.1}x", row.speedup),
                        &d2d.formats.list_title,
                        rect_f(bp.x + 375.0, ry + 6.0, 85.0, 22.0),
                        theme.mint,
                    );
                    d2d.draw_text_clipped(
                        &format!("{:.2}%", row.pruned_pct),
                        &d2d.formats.list_title,
                        rect_f(bp.x + 470.0, ry + 6.0, 85.0, 22.0),
                        theme.ink_secondary,
                    );
                    d2d.draw_text_clipped(
                        &format!("{} · {}", row.v2_hits, row.top_name),
                        &d2d.formats.list_title,
                        rect_f(bp.x + 565.0, ry + 6.0, bp.w - 590.0, 22.0),
                        theme.ink_primary,
                    );
                }
            }

            let _ = ctx.EndDraw(None, None);
        }
        d2d.present();
        d2d.commit();
    }
}

fn draw_pill_btn(
    d2d: &D2dContext,
    r: RectF,
    label: &str,
    active: bool,
    hovered: bool,
    theme: Theme,
    subtle_bg: Rgba,
) {
    let Some(gpu) = &d2d.gpu else {
        return;
    };
    let fill = if active {
        theme.accent_soft
    } else if hovered {
        theme.pill_hover
    } else {
        subtle_bg
    };
    unsafe {
        if let Some(b) = d2d.brush_with(fill) {
            gpu.ctx
                .FillRoundedRectangle(&round_rect_f(r.x, r.y, r.w, r.h, 8.0), b);
        }
        if active {
            if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.45)) {
                gpu.ctx.DrawRoundedRectangle(
                    &round_rect_f(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 8.0),
                    b,
                    1.0,
                    None,
                );
            }
        }
    }
    d2d.draw_text_clipped(
        label,
        &d2d.formats.status,
        rect_f(r.x + 4.0, r.y + 3.0, r.w - 8.0, r.h - 6.0),
        if active {
            theme.accent
        } else {
            theme.ink_primary
        },
    );
}

unsafe extern "system" fn demo_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => LRESULT(0),
        WM_PAINT => {
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        c.paint();
                    }
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let _ = SetTimer(hwnd, TIMER_CARET, CARET_BLINK_MS, None);
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        c.search_focused = true;
                        c.caret_visible = true;
                        c.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            let _ = KillTimer(hwnd, TIMER_CARET);
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        c.search_focused = false;
                        c.caret_visible = false;
                        c.select_all = false;
                        c.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CARET {
                DEMO_CTRL.with(|slot| {
                    if let Ok(mut g) = slot.try_borrow_mut() {
                        if let Some(c) = g.as_mut() {
                            if c.search_focused && !c.bench_open {
                                if c.last_type_at.elapsed() < Duration::from_millis(450) {
                                    if !c.caret_visible {
                                        c.caret_visible = true;
                                        c.invalidate();
                                    }
                                } else {
                                    c.caret_visible = !c.caret_visible;
                                    c.invalidate();
                                }
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        if let Some(d2d) = &mut c.d2d {
                            d2d.resize(w, h, c.dpi);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_ICON_READY | WM_APP_PREVIEW_READY => {
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        c.drain_icons();
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let cur_id = DEMO_CTRL.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|c| match c.hover {
                            DemoHit::SearchBox => IDC_IBEAM,
                            DemoHit::None | DemoHit::HeaderDrag | DemoHit::BenchBackdrop => IDC_ARROW,
                            _ => IDC_HAND,
                        })
                    })
                    .unwrap_or(IDC_ARROW)
            });
            if let Ok(hcur) = LoadCursorW(None, cur_id) {
                let _ = SetCursor(hcur);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        if c.dragging_window {
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            let nx = c.drag_start_win.x + (pt.x - c.drag_start_cursor.x);
                            let ny = c.drag_start_win.y + (pt.y - c.drag_start_cursor.y);
                            let _ = SetWindowPos(hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
                            return;
                        }
                        let (x, y) = c.dip_from_lparam(lparam);
                        let hit = c.hit_test(x, y);
                        if hit != c.hover {
                            c.hover = hit;
                            c.invalidate();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        c.search_focused = true;
                        c.caret_visible = true;
                        let (x, y) = c.dip_from_lparam(lparam);
                        let hit = c.hit_test(x, y);
                        match hit {
                            DemoHit::HeaderDrag => {
                                let mut pt = POINT::default();
                                let _ = GetCursorPos(&mut pt);
                                let mut wr = RECT::default();
                                let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
                                    hwnd, &mut wr,
                                );
                                c.dragging_window = true;
                                c.drag_start_cursor = pt;
                                c.drag_start_win = POINT {
                                    x: wr.left,
                                    y: wr.top,
                                };
                                SetCapture(hwnd);
                            }
                            DemoHit::Row(idx) => {
                                c.selected_row = idx;
                                c.select_all = false;
                                c.sync_sel_spring(false);
                                c.refresh_selected_preview();
                                c.last_frame = Instant::now();
                                c.invalidate();
                            }
                            DemoHit::SearchBox => {
                                c.select_all = false;
                                c.invalidate();
                            }
                            _ => {
                                c.select_all = false;
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            enum PostAct {
                None,
                Close,
                Open(PathBuf),
                Reveal(PathBuf),
            }
            let act = DEMO_CTRL.with(|slot| {
                let mut out = PostAct::None;
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        if c.dragging_window {
                            c.dragging_window = false;
                            return PostAct::None;
                        }
                        let (x, y) = c.dip_from_lparam(lparam);
                        match c.hit_test(x, y) {
                            DemoHit::CloseBtn => out = PostAct::Close,
                            DemoHit::ThemeBtn => {
                                c.theme_mode = c.theme_mode.next();
                                c.theme = resolve_demo_theme(c.theme_mode, c.palette.as_ref());
                                c.invalidate();
                            }
                            DemoHit::EngineBtn => {
                                c.use_v1_linear = !c.use_v1_linear;
                                c.run_search();
                            }
                            DemoHit::DedupeBtn => {
                                c.dedupe_same_name = !c.dedupe_same_name;
                                c.run_search();
                            }
                            DemoHit::BenchBtn => {
                                c.run_benchmark_overlay();
                            }
                            DemoHit::BenchClose | DemoHit::BenchBackdrop => {
                                c.bench_open = false;
                                c.invalidate();
                            }
                            DemoHit::SearchClear => {
                                c.query.clear();
                                c.select_all = false;
                                c.run_search();
                            }
                            DemoHit::FilterChip(idx) => {
                                if let Some(&flt) = SearchFilter::ALL.get(idx) {
                                    c.filter = flt;
                                    c.update_chip_spring();
                                    c.run_search();
                                }
                            }
                            DemoHit::SampleChip(idx) => {
                                if let Some(&sq) = SAMPLE_QUERIES.get(idx) {
                                    c.query = sq.to_string();
                                    c.select_all = false;
                                    c.last_type_at = Instant::now();
                                    c.caret_visible = true;
                                    c.run_search();
                                }
                            }
                            DemoHit::OpenBtn => {
                                if let Some(p) = c.selected_doc().map(|d| d.path.clone()) {
                                    c.record_usage_for_path(&p);
                                    out = PostAct::Open(p);
                                }
                            }
                            DemoHit::RevealBtn => {
                                if let Some(d) = c.selected_doc() {
                                    out = PostAct::Reveal(d.path.clone());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                out
            });
            let _ = ReleaseCapture();
            match act {
                PostAct::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                PostAct::Open(p) => {
                    let _ = open_item(&p);
                }
                PostAct::Reveal(p) => {
                    reveal_in_explorer(&p);
                }
                PostAct::None => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let open_path = DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        let (x, y) = c.dip_from_lparam(lparam);
                        if let DemoHit::Row(idx) = c.hit_test(x, y) {
                            if let Some(p) = c
                                .report
                                .hits
                                .get(idx)
                                .and_then(|h| c.index.doc(h.doc_id))
                                .map(|d| d.path.clone())
                            {
                                c.record_usage_for_path(&p);
                                return Some(p);
                            }
                        }
                    }
                }
                None
            });
            if let Some(p) = open_path {
                let _ = open_item(&p);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            if delta != 0 {
                DEMO_CTRL.with(|slot| {
                    if let Ok(mut g) = slot.try_borrow_mut() {
                        if let Some(c) = g.as_mut() {
                            if !c.bench_open {
                                c.scroll_by(if delta > 0 { -2 } else { 2 });
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let ch_u16 = (wparam.0 & 0xFFFF) as u16;
            if let Some(ch) = char::from_u32(ch_u16 as u32) {
                let mut next_msg = MSG::default();
                let more_chars =
                    PeekMessageW(&mut next_msg, hwnd, WM_CHAR, WM_CHAR, PM_NOREMOVE).as_bool();
                DEMO_CTRL.with(|slot| {
                    if let Ok(mut g) = slot.try_borrow_mut() {
                        if let Some(c) = g.as_mut() {
                            if c.bench_open {
                                return;
                            }
                            if ch == '\x08' {
                                if c.select_all {
                                    c.query.clear();
                                    c.select_all = false;
                                } else if !c.query.is_empty() {
                                    c.query.pop();
                                }
                                c.last_type_at = Instant::now();
                                c.caret_visible = true;
                                if !more_chars {
                                    c.run_search();
                                }
                            } else if !ch.is_control() {
                                if ch == ' ' && c.query.is_empty() && !c.select_all {
                                    return;
                                }
                                if c.select_all {
                                    c.query.clear();
                                    c.select_all = false;
                                }
                                c.query.push(ch);
                                c.last_type_at = Instant::now();
                                c.caret_visible = true;
                                if !more_chars {
                                    c.run_search();
                                }
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            enum KeyAct {
                None,
                Close,
                Open(PathBuf),
                Reveal(PathBuf),
            }
            let act = DEMO_CTRL.with(|slot| {
                let mut out = KeyAct::None;
                if let Ok(mut g) = slot.try_borrow_mut() {
                    if let Some(c) = g.as_mut() {
                        let ctrl_held = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                        let shift_held = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                        if ctrl_held && vk == b'A' as u16 && !c.bench_open {
                            if !c.query.is_empty() {
                                c.select_all = true;
                                c.caret_visible = true;
                                c.invalidate();
                            }
                            return KeyAct::None;
                        }
                        if vk == VK_ESCAPE.0 {
                            if c.bench_open {
                                c.bench_open = false;
                                c.invalidate();
                            } else if !c.query.is_empty() {
                                c.query.clear();
                                c.select_all = false;
                                c.run_search();
                            } else {
                                out = KeyAct::Close;
                            }
                        } else if vk == VK_F5.0 {
                            if c.bench_open {
                                c.bench_open = false;
                                c.invalidate();
                            } else {
                                c.run_benchmark_overlay();
                            }
                        } else if vk == VK_F2.0 {
                            c.use_v1_linear = !c.use_v1_linear;
                            c.run_search();
                        } else if vk == VK_F3.0 {
                            c.dedupe_same_name = !c.dedupe_same_name;
                            c.run_search();
                        } else if c.bench_open {
                            return KeyAct::None;
                        } else if vk == VK_UP.0 {
                            c.move_selection(-1);
                        } else if vk == VK_DOWN.0 {
                            c.move_selection(1);
                        } else if vk == VK_TAB.0 {
                            let len = SearchFilter::ALL.len() as isize;
                            let cur = SearchFilter::ALL
                                .iter()
                                .position(|&f| f == c.filter)
                                .unwrap_or(0) as isize;
                            let next =
                                ((cur + if shift_held { -1 } else { 1 }).rem_euclid(len)) as usize;
                            c.filter = SearchFilter::ALL[next];
                            c.update_chip_spring();
                            c.run_search();
                        } else if vk == VK_BACK.0 && (ctrl_held || c.select_all) && !c.query.is_empty() {
                            c.query.clear();
                            c.select_all = false;
                            c.last_type_at = Instant::now();
                            c.caret_visible = true;
                            c.run_search();
                        } else if vk == VK_RETURN.0 {
                            if let Some(p) = c.selected_doc().map(|d| d.path.clone()) {
                                if ctrl_held {
                                    out = KeyAct::Reveal(p);
                                } else {
                                    c.record_usage_for_path(&p);
                                    out = KeyAct::Open(p);
                                }
                            }
                        }
                    }
                }
                out
            });
            match act {
                KeyAct::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                KeyAct::Open(p) => {
                    let _ = open_item(&p);
                }
                KeyAct::Reveal(p) => {
                    reveal_in_explorer(&p);
                }
                KeyAct::None => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_CARET);
            DEMO_CTRL.with(|slot| {
                if let Ok(mut g) = slot.try_borrow_mut() {
                    *g = None;
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
