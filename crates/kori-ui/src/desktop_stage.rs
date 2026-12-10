use crate::d2d::{d2d_color, rect_f, round_rect_f, D2dContext, TextStyleId};
use crate::layout::{display_item_name, RectF};
use kori_core::{DesktopItem, Rgba, Theme};
use kori_shell::actions::{
    move_to_recycle_bin, open_item, show_native_context_menu, start_file_drag, ContextMenuResult,
};
use kori_shell::desktop_icons::{find_desktop_owner, reattach_desktop_owner};
use kori_shell::hooks::set_stage_icon_screen_rects;
use kori_shell::icons::DecodedImage;
use kori_shell::window_manager::{allow_external_foreground, register_stage_hwnd};
use kori_shell::WM_APP_STAGE_SYNC;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, ScreenToClient, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_DELETE, VK_ESCAPE, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, KillTimer,
    PostMessageW, RegisterClassExW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    CS_DBLCLKS, GWLP_HWNDPARENT, HMENU, HTCLIENT, HTTRANSPARENT, HWND_BOTTOM, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WINDOWPOS, WM_ACTIVATE, WM_CAPTURECHANGED,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_WINDOWPOSCHANGING, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const TIMER_STAGE_LONG_PRESS: usize = 9002;
const STAGE_LONG_PRESS_MS: u32 = 320;
const STAGE_DRAG_THRESHOLD_DIP: f32 = 12.0;
const STAGE_DBLCLK_MS: u64 = 500;
const TILE_W: f32 = 80.0;
const TILE_H: f32 = 90.0;
const CELL_W: f32 = 88.0;
const CELL_H: f32 = 100.0;
const GRID_PAD_X: f32 = 12.0;
const GRID_PAD_Y: f32 = 12.0;
const MIN_INSET_DIP: f32 = 12.0;

enum StageDragMode {
    None,
    Pending {
        idx: usize,
        sx: f32,
        sy: f32,
    },
    DraggingCell {
        idx: usize,
        cursor_x: f32,
        cursor_y: f32,
        grab_dx: f32,
        grab_dy: f32,
        target_cell: (i32, i32),
    },
}

fn cell_rect(col: i32, row: i32) -> RectF {
    RectF::new(
        GRID_PAD_X + col as f32 * CELL_W,
        GRID_PAD_Y + row as f32 * CELL_H,
        TILE_W,
        TILE_H,
    )
}

fn cell_from_point(px: f32, py: f32, cols: i32, rows: i32) -> (i32, i32) {
    let col = ((px - GRID_PAD_X) / CELL_W).floor() as i32;
    let row = ((py - GRID_PAD_Y) / CELL_H).floor() as i32;
    (
        col.clamp(0, (cols - 1).max(0)),
        row.clamp(0, (rows - 1).max(0)),
    )
}

struct StageState {
    hwnd: HWND,
    main_hwnd: HWND,
    d2d: Option<D2dContext>,
    pending_icons: HashMap<String, DecodedImage>,
    theme: Theme,
    items: Vec<DesktopItem>,
    rects: Vec<RectF>,
    cells: Vec<(i32, i32)>,
    saved_positions: HashMap<String, (i32, i32)>,
    grid_cols: i32,
    grid_rows: i32,
    hover: Option<usize>,
    selected: Option<usize>,
    last_click: Option<(Instant, usize, f32, f32)>,
    drag: StageDragMode,
    tracking_mouse: bool,
    visible: bool,
    origin_x: i32,
    origin_y: i32,
    dpi: f32,
}

fn publish_icon_screen_rects(st: &StageState) {
    if !st.visible || st.rects.is_empty() {
        set_stage_icon_screen_rects(Vec::new());
        return;
    }
    let scale = (st.dpi / 96.0).max(1.0);
    let out = st
        .rects
        .iter()
        .map(|r| RECT {
            left: st.origin_x + (r.x * scale).round() as i32,
            top: st.origin_y + (r.y * scale).round() as i32,
            right: st.origin_x + ((r.x + r.w) * scale).round() as i32,
            bottom: st.origin_y + ((r.y + r.h) * scale).round() as i32,
        })
        .collect();
    set_stage_icon_screen_rects(out);
}

thread_local! {
    static STAGE: RefCell<Option<Box<StageState>>> = const { RefCell::new(None) };
}

pub struct DesktopStage {
    hwnd: HWND,
}

enum StageWindowOp {
    Hide(HWND),
    ShowAt {
        hwnd: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        need_show: bool,
    },
}

impl DesktopStage {
    pub fn create(main_hwnd: HWND, theme: Theme, dpi: f32) -> Option<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            let class_name = w!("KoriDesktopStage");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(stage_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                    None,
                    windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
                )
                .unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                class_name,
                w!("KoriStage"),
                WS_POPUP,
                0,
                0,
                160,
                160,
                None,
                HMENU::default(),
                hinstance,
                None,
            )
            .ok()?;

            if let Some(owner) = find_desktop_owner() {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
            }
            register_stage_hwnd(hwnd);
            let _ = SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 160, 160, SWP_NOACTIVATE);

            let state = Box::new(StageState {
                hwnd,
                main_hwnd,
                d2d: None,
                pending_icons: HashMap::new(),
                theme,
                items: Vec::new(),
                rects: Vec::new(),
                cells: Vec::new(),
                saved_positions: HashMap::new(),
                grid_cols: 12,
                grid_rows: 8,
                hover: None,
                selected: None,
                last_click: None,
                drag: StageDragMode::None,
                tracking_mouse: false,
                visible: false,
                origin_x: 0,
                origin_y: 0,
                dpi,
            });
            STAGE.with(|s| *s.borrow_mut() = Some(state));
            Some(Self { hwnd })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn reattach_owner(&self) -> bool {
        reattach_desktop_owner(self.hwnd)
    }

    pub fn sync(
        &self,
        items: Vec<DesktopItem>,
        theme: Theme,
        show: bool,
        dpi: f32,
        stage_positions: &HashMap<String, (i32, i32)>,
    ) {
        let op: Option<StageWindowOp> = STAGE.with(|s| {
            let Ok(mut guard) = s.try_borrow_mut() else {
                return None;
            };
            let st = guard.as_mut()?;
            st.items = items;
            st.theme = theme;
            st.dpi = dpi;
            st.saved_positions = stage_positions.clone();
            st.selected = st
                .selected
                .and_then(|i| (!st.items.is_empty()).then_some(i.min(st.items.len() - 1)));
            st.hover = None;
            st.last_click = None;
            let should_show = show && !st.items.is_empty();

            if !should_show {
                let was_vis = st.visible;
                st.visible = false;
                publish_icon_screen_rects(st);
                if was_vis {
                    return Some(StageWindowOp::Hide(st.hwnd));
                }
                return None;
            }

            let work = work_rect();
            let scale = (st.dpi / 96.0).max(1.0);
            let inset_px = (MIN_INSET_DIP * scale).round() as i32;
            let pos_x = work.left + inset_px;
            let pos_y = work.top + inset_px;
            st.origin_x = pos_x;
            st.origin_y = pos_y;
            let px_w = (work.right - work.left - inset_px * 2).max(200);
            let px_h = (work.bottom - work.top - inset_px * 2).max(200);
            let dip_w = px_w as f32 / scale;
            let dip_h = px_h as f32 / scale;

            let grid_cols =
                (((dip_w - GRID_PAD_X * 2.0 + (CELL_W - TILE_W)) / CELL_W).floor() as i32).max(1);
            let grid_rows =
                (((dip_h - GRID_PAD_Y * 2.0 + (CELL_H - TILE_H)) / CELL_H).floor() as i32).max(1);
            st.grid_cols = grid_cols;
            st.grid_rows = grid_rows;

            let count = st.items.len();
            st.cells = vec![(0, 0); count];
            let mut assigned = vec![false; count];
            let mut occupied: HashSet<(i32, i32)> = HashSet::with_capacity(count);

            for (i, item) in st.items.iter().enumerate() {
                let key = item.path_key();
                if let Some(&(sc, sr)) = st.saved_positions.get(&key) {
                    let cell = (sc.clamp(0, grid_cols - 1), sr.clamp(0, grid_rows - 1));
                    if occupied.insert(cell) {
                        st.cells[i] = cell;
                        assigned[i] = true;
                    }
                }
            }

            for i in 0..count {
                if assigned[i] {
                    continue;
                }
                let mut picked = (0, 0);
                'find_free: for c in 0..grid_cols {
                    for r in 0..grid_rows {
                        if occupied.insert((c, r)) {
                            picked = (c, r);
                            break 'find_free;
                        }
                    }
                }
                st.cells[i] = picked;
            }

            st.rects = st
                .cells
                .iter()
                .map(|&(c, r)| cell_rect(c, r))
                .collect();

            if let Some(d2d) = &mut st.d2d {
                d2d.resize(px_w as u32, px_h as u32, st.dpi);
            }
            let need_show = !st.visible;
            st.visible = true;
            publish_icon_screen_rects(st);
            Some(StageWindowOp::ShowAt {
                hwnd: st.hwnd,
                x: pos_x,
                y: pos_y,
                w: px_w,
                h: px_h,
                need_show,
            })
        });

        match op {
            Some(StageWindowOp::Hide(hwnd)) => unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            },
            Some(StageWindowOp::ShowAt {
                hwnd,
                x,
                y,
                w,
                h,
                need_show,
            }) => unsafe {
                let _ = SetWindowPos(hwnd, HWND_BOTTOM, x, y, w, h, SWP_NOACTIVATE);
                if need_show {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
            },
            None => {}
        }
    }

    pub fn has_icon(&self, key: &str) -> bool {
        STAGE.with(|s| {
            let Ok(guard) = s.try_borrow() else {
                return false;
            };
            let Some(st) = guard.as_ref() else {
                return false;
            };
            st.pending_icons.contains_key(key)
                || st
                    .d2d
                    .as_ref()
                    .map(|d| d.icons.contains_key(key))
                    .unwrap_or(false)
        })
    }

    pub fn upload_icon(&self, img: &DecodedImage) {
        STAGE.with(|s| {
            if let Ok(mut guard) = s.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    if let Some(d2d) = &mut st.d2d {
                        d2d.upload_icon(img);
                        if st.visible {
                            unsafe {
                                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(
                                    st.hwnd,
                                    None,
                                    false,
                                );
                            }
                        }
                    } else {
                        st.pending_icons.insert(img.path_key.clone(), img.clone());
                    }
                }
            }
        });
    }
}

impl Drop for DesktopStage {
    fn drop(&mut self) {
        set_stage_icon_screen_rects(Vec::new());
        STAGE.with(|s| {
            if let Ok(mut guard) = s.try_borrow_mut() {
                *guard = None;
            }
        });
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl StageState {
    fn paint(&mut self) {
        if !self.visible {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let pw = (rc.right - rc.left).max(1) as u32;
        let ph = (rc.bottom - rc.top).max(1) as u32;

        if self.d2d.is_none() {
            if let Ok(ctx) = D2dContext::new() {
                self.d2d = Some(ctx);
            } else {
                return;
            }
        }
        let Some(d2d) = &mut self.d2d else {
            return;
        };
        if !d2d.ensure_target(self.hwnd, pw, ph, self.dpi) {
            return;
        }
        d2d.sync_theme_bitmaps(self.theme);
        if !self.pending_icons.is_empty() {
            for img in self.pending_icons.values() {
                d2d.upload_icon(img);
            }
            self.pending_icons.clear();
        }
        let Some(gpu) = d2d.gpu.as_ref() else {
            return;
        };
        let ctx = &gpu.ctx;
        let theme = self.theme;

        unsafe {
            ctx.BeginDraw();
            ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            ctx.Clear(Some(&d2d_color(Rgba::new(0.0, 0.0, 0.0, 0.0))));

            let drag_info = match self.drag {
                StageDragMode::DraggingCell {
                    idx,
                    cursor_x,
                    cursor_y,
                    grab_dx,
                    grab_dy,
                    target_cell,
                } => Some((idx, cursor_x, cursor_y, grab_dx, grab_dy, target_cell)),
                _ => None,
            };

            if let Some((_, _, _, _, _, target_cell)) = drag_info {
                let tr = cell_rect(target_cell.0, target_cell.1);
                if let Some(b) = d2d.brush_with(theme.accent_soft.with_alpha(0.26)) {
                    ctx.FillRoundedRectangle(&round_rect_f(tr.x, tr.y, tr.w, tr.h, 4.0), b);
                }
                if let Some(b) = d2d.brush_with(theme.accent.with_alpha(0.72)) {
                    ctx.DrawRoundedRectangle(
                        &round_rect_f(tr.x + 0.5, tr.y + 0.5, tr.w - 1.0, tr.h - 1.0, 4.0),
                        b,
                        1.2,
                        None,
                    );
                }
            }

            for (i, item) in self.items.iter().enumerate() {
                let r = self.rects[i];
                let is_drag_src = drag_info.map(|(di, ..)| di == i).unwrap_or(false);
                let is_sel = !is_drag_src && self.selected == Some(i);
                let is_hov = drag_info.is_none() && self.hover == Some(i);
                let alpha = if is_drag_src { 0.28 } else { 1.0 };
                paint_stage_tile(d2d, ctx, theme, item, r, alpha, is_sel, is_hov);
            }

            if let Some((idx, cx, cy, gdx, gdy, _)) = drag_info {
                if let Some(item) = self.items.get(idx) {
                    let gr = RectF::new(cx - gdx, cy - gdy, TILE_W, TILE_H);
                    paint_stage_tile(d2d, ctx, theme, item, gr, 0.80, false, false);
                }
            }

            let _ = ctx.EndDraw(None, None);
        }
        d2d.present();
    }

    fn hit(&self, px: f32, py: f32) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(px, py))
    }

    fn dip_from_lparam(&self, lparam: LPARAM) -> (f32, f32) {
        let px = (lparam.0 & 0xFFFF) as i16 as f32;
        let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi / 96.0;
        (px / scale, py / scale)
    }

    fn invalidate(&self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd, None, false);
        }
    }
}

unsafe fn paint_stage_tile(
    d2d: &D2dContext,
    ctx: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
    theme: Theme,
    item: &DesktopItem,
    r: RectF,
    alpha: f32,
    is_sel: bool,
    is_hov: bool,
) {
    if is_sel {
        let (sel_fill, sel_border) = if theme.is_dark {
            (
                Rgba::new(0.78, 0.91, 1.0, 0.16 * alpha),
                Rgba::new(0.86, 0.95, 1.0, 0.42 * alpha),
            )
        } else {
            (
                Rgba::new(0.20, 0.58, 0.90, 0.14 * alpha),
                Rgba::new(0.24, 0.62, 0.92, 0.38 * alpha),
            )
        };
        if let Some(b) = d2d.brush_with(sel_fill) {
            ctx.FillRoundedRectangle(&round_rect_f(r.x, r.y, r.w, r.h, 4.0), b);
        }
        if let Some(b) = d2d.brush_with(sel_border) {
            ctx.DrawRoundedRectangle(
                &round_rect_f(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 4.0),
                b,
                1.0,
                None,
            );
        }
    } else if is_hov {
        if let Some(b) =
            d2d.brush_with(theme.float_frame_bg.with_alpha(theme.float_frame_bg.a * alpha))
        {
            ctx.FillRoundedRectangle(&round_rect_f(r.x, r.y, r.w, r.h, 4.0), b);
        }
        if let Some(b) = d2d.brush_with(
            theme
                .float_frame_border
                .with_alpha(theme.float_frame_border.a * alpha),
        ) {
            ctx.DrawRoundedRectangle(
                &round_rect_f(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 4.0),
                b,
                1.0,
                None,
            );
        }
    }

    let icon_s = 48.0f32;
    let ix = r.x + (r.w - icon_s) * 0.5;
    let iy = r.y + 6.0;
    d2d.draw_shadow_ellipse(
        ix + icon_s * 0.5,
        iy + icon_s + 2.0,
        icon_s * 0.36,
        5.5,
        0.34 * alpha,
    );

    let key = item.path_key();
    if let Some(bmp) = d2d.icons.get(&key) {
        let dest = rect_f(ix, iy, icon_s, icon_s);
        ctx.DrawBitmap(
            bmp,
            Some(&dest),
            alpha,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
    } else {
        let (bg_c, fg_c) = theme.badge_colors(item.category);
        if let Some(b) = d2d.brush_with(bg_c.with_alpha(bg_c.a * alpha)) {
            ctx.FillRoundedRectangle(
                &round_rect_f(ix + 2.0, iy + 2.0, icon_s - 4.0, icon_s - 4.0, 8.0),
                b,
            );
        }
        d2d.draw_text(
            item.category.short_tag(),
            &d2d.formats.badge,
            rect_f(ix, iy, icon_s, icon_s),
            fg_c.with_alpha(fg_c.a * alpha),
        );
    }

    let label = display_item_name(item);
    d2d.draw_text_optical_halo(
        TextStyleId::FloatTitle,
        &label,
        rect_f(r.x + 3.0, iy + icon_s + 5.0, r.w - 6.0, 34.0),
        theme.ink_primary.with_alpha(theme.ink_primary.a * alpha),
        theme.halo_shadow.with_alpha(theme.halo_shadow.a * alpha),
    );
}

unsafe extern "system" fn stage_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut pt_client = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt_client);
            let hit_client = STAGE.with(|s| {
                let Ok(guard) = s.try_borrow() else {
                    return false;
                };
                let Some(st) = guard.as_ref() else {
                    return false;
                };
                if !matches!(st.drag, StageDragMode::None) {
                    return true;
                }
                let scale = (st.dpi / 96.0).max(1.0);
                let dx = pt_client.x as f32 / scale;
                let dy = pt_client.y as f32 / scale;
                st.hit(dx, dy).is_some()
            });
            if hit_client {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_WINDOWPOSCHANGING => {
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            wp.hwndInsertAfter = HWND_BOTTOM;
            wp.flags &= !SWP_NOZORDER;
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.paint();
                    }
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if let Some(d2d) = &mut st.d2d {
                            d2d.resize(w, h, st.dpi);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_STAGE_LONG_PRESS {
                let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
                STAGE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            if let StageDragMode::Pending { idx, sx, sy } = st.drag {
                                let r = st.rects.get(idx).copied().unwrap_or_default();
                                let target_cell = st.cells.get(idx).copied().unwrap_or((0, 0));
                                st.last_click = None;
                                st.drag = StageDragMode::DraggingCell {
                                    idx,
                                    cursor_x: sx,
                                    cursor_y: sy,
                                    grab_dx: sx - r.x,
                                    grab_dy: sy - r.y,
                                    target_cell,
                                };
                                st.invalidate();
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let ext_drag = STAGE.with(|s| {
                let mut out: Option<PathBuf> = None;
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if !st.tracking_mouse {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            st.tracking_mouse = true;
                        }
                        let (x, y) = st.dip_from_lparam(lparam);
                        let hit_now = st.hit(x, y);
                        let alt_held =
                            unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
                        let gcols = st.grid_cols;
                        let grows = st.grid_rows;
                        match &mut st.drag {
                            StageDragMode::Pending { idx, sx, sy } => {
                                if (x - *sx).abs() + (y - *sy).abs() > STAGE_DRAG_THRESHOLD_DIP {
                                    let idx = *idx;
                                    let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
                                    st.last_click = None;
                                    if alt_held {
                                        st.drag = StageDragMode::None;
                                        if let Some(item) = st.items.get(idx) {
                                            out = Some(item.path.clone());
                                        }
                                    } else {
                                        let r = st.rects.get(idx).copied().unwrap_or_default();
                                        let gdx = (*sx - r.x).clamp(0.0, TILE_W);
                                        let gdy = (*sy - r.y).clamp(0.0, TILE_H);
                                        let tc = cell_from_point(
                                            x - gdx + TILE_W * 0.5,
                                            y - gdy + TILE_H * 0.5,
                                            gcols,
                                            grows,
                                        );
                                        st.drag = StageDragMode::DraggingCell {
                                            idx,
                                            cursor_x: x,
                                            cursor_y: y,
                                            grab_dx: gdx,
                                            grab_dy: gdy,
                                            target_cell: tc,
                                        };
                                        st.invalidate();
                                    }
                                }
                            }
                            StageDragMode::DraggingCell {
                                cursor_x,
                                cursor_y,
                                grab_dx,
                                grab_dy,
                                target_cell,
                                ..
                            } => {
                                *cursor_x = x;
                                *cursor_y = y;
                                *target_cell = cell_from_point(
                                    x - *grab_dx + TILE_W * 0.5,
                                    y - *grab_dy + TILE_H * 0.5,
                                    gcols,
                                    grows,
                                );
                                st.invalidate();
                            }
                            StageDragMode::None => {
                                if hit_now != st.hover {
                                    st.hover = hit_now;
                                    st.invalidate();
                                }
                            }
                        }
                    }
                }
                out
            });
            if let Some(path) = ext_drag {
                let _ = ReleaseCapture();
                start_file_drag(hwnd, &path);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.tracking_mouse = false;
                        st.hover = None;
                        st.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            enum StageDownAction {
                None,
                Launch(PathBuf),
                BeginPending,
            }
            let action = STAGE.with(|s| {
                let mut out = StageDownAction::None;
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        let (x, y) = st.dip_from_lparam(lparam);
                        let hit = st.hit(x, y);
                        if let Some(idx) = hit {
                            let is_manual_dbl = st
                                .last_click
                                .map(|(prev_t, prev_idx, px, py)| {
                                    prev_idx == idx
                                        && prev_t.elapsed()
                                            <= Duration::from_millis(STAGE_DBLCLK_MS)
                                        && (x - px).abs() <= 24.0
                                        && (y - py).abs() <= 24.0
                                })
                                .unwrap_or(false);
                            if is_manual_dbl {
                                st.last_click = None;
                                st.selected = None;
                                st.drag = StageDragMode::None;
                                st.invalidate();
                                if let Some(item) = st.items.get(idx) {
                                    out = StageDownAction::Launch(item.path.clone());
                                }
                            } else {
                                st.last_click = Some((Instant::now(), idx, x, y));
                                st.selected = Some(idx);
                                st.drag = StageDragMode::Pending { idx, sx: x, sy: y };
                                st.invalidate();
                                out = StageDownAction::BeginPending;
                            }
                        } else {
                            st.last_click = None;
                            st.selected = None;
                            st.invalidate();
                        }
                    }
                }
                out
            });
            match action {
                StageDownAction::Launch(path) => {
                    let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
                    let _ = ReleaseCapture();
                    allow_external_foreground();
                    let _ = open_item(&path);
                }
                StageDownAction::BeginPending => {
                    let _ = SetFocus(hwnd);
                    SetCapture(hwnd);
                    let _ = SetTimer(hwnd, TIMER_STAGE_LONG_PRESS, STAGE_LONG_PRESS_MS, None);
                }
                StageDownAction::None => {}
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.selected = None;
                        st.hover = None;
                        if st
                            .last_click
                            .map(|(t, _, _, _)| t.elapsed() > Duration::from_millis(300))
                            .unwrap_or(true)
                        {
                            st.last_click = None;
                        }
                        st.drag = StageDragMode::None;
                        st.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == 0 {
                let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
                STAGE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.selected = None;
                            st.hover = None;
                            if st
                                .last_click
                                .map(|(t, _, _, _)| t.elapsed() > Duration::from_millis(300))
                                .unwrap_or(true)
                            {
                                st.last_click = None;
                            }
                            st.drag = StageDragMode::None;
                            st.invalidate();
                        }
                    }
                });
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                    | SWP_NOACTIVATE,
            );
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                STAGE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.selected = None;
                            st.last_click = None;
                            st.invalidate();
                        }
                    }
                });
            } else if vk == VK_DELETE.0 {
                let target = STAGE.with(|s| {
                    s.try_borrow().ok().and_then(|guard| {
                        guard.as_ref().and_then(|st| {
                            st.selected.and_then(|idx| {
                                st.items
                                    .get(idx)
                                    .map(|item| (item.path.clone(), st.main_hwnd))
                            })
                        })
                    })
                });
                if let Some((path, main_hwnd)) = target {
                    if move_to_recycle_bin(&path).is_ok() {
                        let boxed = Box::into_raw(Box::new(path));
                        let _ = PostMessageW(
                            main_hwnd,
                            WM_APP_STAGE_SYNC,
                            WPARAM(4),
                            LPARAM(boxed as isize),
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.drag = StageDragMode::None;
                        st.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
            STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if let StageDragMode::DraggingCell {
                            idx, target_cell, ..
                        } = st.drag
                        {
                            st.last_click = None;
                            if idx < st.cells.len() {
                                let clamped = (
                                    target_cell.0.clamp(0, (st.grid_cols - 1).max(0)),
                                    target_cell.1.clamp(0, (st.grid_rows - 1).max(0)),
                                );
                                let old_cell = st.cells[idx];
                                if clamped != old_cell {
                                    if let Some(other_idx) =
                                        st.cells.iter().position(|&c| c == clamped)
                                    {
                                        if other_idx != idx {
                                            st.cells[other_idx] = old_cell;
                                        }
                                    }
                                    st.cells[idx] = clamped;
                                    st.rects =
                                        st.cells.iter().map(|&(c, r)| cell_rect(c, r)).collect();
                                    publish_icon_screen_rects(st);

                                    let mut pairs: Vec<(String, i32, i32)> =
                                        Vec::with_capacity(st.items.len());
                                    st.saved_positions.clear();
                                    for (item, &cell) in st.items.iter().zip(st.cells.iter()) {
                                        let key = item.path_key();
                                        st.saved_positions.insert(key.clone(), cell);
                                        pairs.push((key, cell.0, cell.1));
                                    }
                                    let boxed = Box::into_raw(Box::new(pairs));
                                    let _ = PostMessageW(
                                        st.main_hwnd,
                                        WM_APP_STAGE_SYNC,
                                        WPARAM(5),
                                        LPARAM(boxed as isize),
                                    );
                                }
                            }
                        }
                        st.drag = StageDragMode::None;
                        st.invalidate();
                    }
                }
            });
            let _ = ReleaseCapture();
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let _ = KillTimer(hwnd, TIMER_STAGE_LONG_PRESS);
            let launch_path = STAGE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.drag = StageDragMode::None;
                        st.last_click = None;
                        st.selected = None;
                        let (x, y) = st.dip_from_lparam(lparam);
                        let path = st
                            .hit(x, y)
                            .and_then(|idx| st.items.get(idx).map(|item| item.path.clone()));
                        st.invalidate();
                        return path;
                    }
                }
                None
            });
            let _ = ReleaseCapture();
            if let Some(path) = launch_path {
                allow_external_foreground();
                let _ = open_item(&path);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let info = STAGE.with(|s| {
                s.try_borrow_mut().ok().and_then(|mut guard| {
                    guard.as_mut().and_then(|st| {
                        let (x, y) = st.dip_from_lparam(lparam);
                        let idx = st.hit(x, y)?;
                        st.selected = Some(idx);
                        st.invalidate();
                        Some((st.items[idx].clone(), st.main_hwnd))
                    })
                })
            });
            if let Some((item, main_hwnd)) = info {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let res = show_native_context_menu(
                    hwnd,
                    &item.path,
                    pt.x,
                    pt.y,
                    item.pinned,
                    true,
                    false,
                    true,
                );
                match res {
                    ContextMenuResult::ToggleDesktopVisible => {
                        let boxed = Box::into_raw(Box::new((true, item.path)));
                        let _ = PostMessageW(main_hwnd, WM_APP_STAGE_SYNC, WPARAM(0), LPARAM(boxed as isize));
                    }
                    ContextMenuResult::TogglePin => {
                        let boxed = Box::into_raw(Box::new((false, item.path)));
                        let _ = PostMessageW(main_hwnd, WM_APP_STAGE_SYNC, WPARAM(0), LPARAM(boxed as isize));
                    }
                    ContextMenuResult::MoveToColumn(col) => {
                        let boxed = Box::into_raw(Box::new((false, item.path)));
                        let _ = PostMessageW(
                            main_hwnd,
                            WM_APP_STAGE_SYNC,
                            WPARAM(10 + col.index()),
                            LPARAM(boxed as isize),
                        );
                    }
                    ContextMenuResult::ExecutedNative => {
                        let _ = PostMessageW(main_hwnd, WM_APP_STAGE_SYNC, WPARAM(1), LPARAM(0));
                    }
                    ContextMenuResult::AddToKori
                    | ContextMenuResult::RemoveFromKori
                    | ContextMenuResult::None => {}
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn work_rect() -> RECT {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    }
}
