use crate::{wide_null, WM_APP_TRAY_EVENT};
use kori_core::{HotCorner, ThemeMode};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreateIconIndirect, CreatePopupMenu, DestroyIcon,
    DestroyMenu, GetCursorPos, GetSystemMetrics, SetForegroundWindow, TrackPopupMenu, HICON,
    ICONINFO, LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SM_CXICON,
    SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
};

const KORI_ICO_BYTES: &[u8] = include_bytes!("../../../assets/kori.ico");

pub const TRAY_CMD_TOGGLE: u32 = 1001;
pub const TRAY_CMD_HOTCORNER: u32 = 1002;
pub const TRAY_CMD_CLEAN_DESKTOP: u32 = 1004;
pub const TRAY_CMD_THEME: u32 = 1005;
pub const TRAY_CMD_AUTOSTART: u32 = 1006;
pub const TRAY_CMD_REFRESH: u32 = 1007;
pub const TRAY_CMD_EXIT: u32 = 1008;
pub const TRAY_CMD_AUTO_MINIMIZE: u32 = 1009;
pub const TRAY_CMD_REINDEX: u32 = 1010;
pub const TRAY_CMD_GAME_MODE: u32 = 1011;
pub const TRAY_CMD_EXPLORER_MENU: u32 = 1012;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
}

impl TrayIcon {
    pub fn create(hwnd: HWND) -> Option<Self> {
        let icon = create_glacial_icon()?;
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY_EVENT,
            hIcon: icon,
            ..Default::default()
        };
        let tip = wide_null("Kori — 左上角 / 双击桌面 / Alt+Space 唤出");
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
        if ok {
            Some(Self { hwnd, icon })
        } else {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            None
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyIcon(self.icon);
        }
    }
}

pub fn show_tray_menu(
    hwnd: HWND,
    hot_corner: HotCorner,
    game_mode: bool,
    auto_game_active: bool,
    clean_desktop: bool,
    auto_minimize: bool,
    theme_mode: ThemeMode,
    autostart: bool,
    explorer_menu: bool,
) -> Option<u32> {
    unsafe {
        let hmenu = CreatePopupMenu().ok()?;
        let toggle = wide_null("唤出 / 收起桌面层  (Alt+Space / Ctrl+Alt+Space)");
        let corner_text = match hot_corner {
            HotCorner::TopLeft => "热角触发：左上角（点此切换）",
            HotCorner::TopRight => "热角触发：右上角（点此切换）",
            HotCorner::Off => "热角触发：已关闭（点此开启）",
        };
        let corner = wide_null(corner_text);
        let game = wide_null(if auto_game_active {
            "游戏免打扰：已自动识别当前游戏（点此锁定）"
        } else {
            "游戏免打扰（自动识别已开启 / 点此手动锁定）"
        });
        let clean = wide_null("隐藏原桌面图标（纯净桌面）");
        let minimize = wide_null("唤出时最小化其他软件（关闭后恢复）");
        let theme = wide_null(&format!("主题风格：{}（点击切换）", theme_mode.label()));
        let explorer_ctx = wide_null("资源管理器右键「收到 Kori」");
        let auto = wide_null("开机自启与守护托管");
        let refresh = wide_null("刷新桌面与壁纸");
        let reindex = wide_null("重建全电脑搜索索引");
        let exit = wide_null("退出 Kori（还原桌面图标与窗口）");

        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_TOGGLE as usize, PCWSTR(toggle.as_ptr()));
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | if clean_desktop { MF_CHECKED } else { MF_UNCHECKED },
            TRAY_CMD_CLEAN_DESKTOP as usize,
            PCWSTR(clean.as_ptr()),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | if auto_minimize { MF_CHECKED } else { MF_UNCHECKED },
            TRAY_CMD_AUTO_MINIMIZE as usize,
            PCWSTR(minimize.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_HOTCORNER as usize, PCWSTR(corner.as_ptr()));
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | if game_mode { MF_CHECKED } else { MF_UNCHECKED },
            TRAY_CMD_GAME_MODE as usize,
            PCWSTR(game.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_THEME as usize, PCWSTR(theme.as_ptr()));
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | if explorer_menu { MF_CHECKED } else { MF_UNCHECKED },
            TRAY_CMD_EXPLORER_MENU as usize,
            PCWSTR(explorer_ctx.as_ptr()),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
            TRAY_CMD_AUTOSTART as usize,
            PCWSTR(auto.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_REFRESH as usize, PCWSTR(refresh.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_REINDEX as usize, PCWSTR(reindex.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_EXIT as usize, PCWSTR(exit.as_ptr()));

        let mut pt = Default::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(hmenu);
        if cmd.0 > 0 {
            Some(cmd.0 as u32)
        } else {
            None
        }
    }
}

fn load_embedded_ico(target_px: i32) -> Option<HICON> {
    if KORI_ICO_BYTES.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([KORI_ICO_BYTES[4], KORI_ICO_BYTES[5]]) as usize;
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        if base + 16 > KORI_ICO_BYTES.len() {
            break;
        }
        let w_byte = KORI_ICO_BYTES[base];
        let w = if w_byte == 0 { 256 } else { w_byte as i32 };
        let size = u32::from_le_bytes([
            KORI_ICO_BYTES[base + 8],
            KORI_ICO_BYTES[base + 9],
            KORI_ICO_BYTES[base + 10],
            KORI_ICO_BYTES[base + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            KORI_ICO_BYTES[base + 12],
            KORI_ICO_BYTES[base + 13],
            KORI_ICO_BYTES[base + 14],
            KORI_ICO_BYTES[base + 15],
        ]) as usize;
        if offset + size > KORI_ICO_BYTES.len() || size == 0 {
            continue;
        }
        let replace = match best {
            None => true,
            Some((bw, _, _)) => {
                (bw < target_px && w > bw)
                    || (bw >= target_px && w >= target_px && w < bw)
            }
        };
        if replace {
            best = Some((w, offset, size));
        }
    }

    let (_, offset, size) = best?;
    let slice = &KORI_ICO_BYTES[offset..offset + size];
    unsafe {
        CreateIconFromResourceEx(
            slice,
            true,
            0x0003_0000,
            target_px,
            target_px,
            LR_DEFAULTCOLOR,
        )
        .ok()
    }
}

pub fn create_app_large_icon() -> Option<HICON> {
    let target = unsafe { GetSystemMetrics(SM_CXICON) }.max(48);
    load_embedded_ico(target).or_else(create_glacial_icon)
}

pub fn create_glacial_icon() -> Option<HICON> {
    let target = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(32);
    if let Some(ico) = load_embedded_ico(target) {
        return Some(ico);
    }

    let size = 32i32;
    let mut pixels = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            let fx = (x as f32 + 0.5) / size as f32 - 0.5;
            let fy = (y as f32 + 0.5) / size as f32 - 0.5;
            let r = 0.24f32;
            let half = 0.44f32 - r;
            let qx = fx.abs() - half;
            let qy = fy.abs() - half;
            let d = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r;
            let cov = ((0.03 - d) / 0.06).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }

            let inner = (fx.abs() + fy.abs() * 0.85) < 0.23 && (fx - fy * 0.25).abs() > 0.035;
            let (r_c, g_c, b_c) = if inner {
                (237.0f32, 246.0, 252.0)
            } else {
                let t = (fy + 0.5).clamp(0.0, 1.0);
                (31.0 + t * 8.0, 110.0 + t * 18.0, 156.0 + t * 14.0)
            };

            let idx = ((y * size + x) * 4) as usize;
            pixels[idx] = b_c as u8;
            pixels[idx + 1] = g_c as u8;
            pixels[idx + 2] = r_c as u8;
            pixels[idx + 3] = (cov * 255.0) as u8;
        }
    }

    unsafe {
        let hdc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hcolor = windows::Win32::Graphics::Gdi::CreateDIBSection(
            hdc,
            &bi,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
        .ok()?;
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        }
        let hmask = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hmask,
            hbmColor: hcolor,
        };
        let icon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hmask);
        let _ = DeleteObject(hcolor);
        let _ = DeleteDC(hdc);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_kori_icon_loads_valid_hicon() {
        let small = create_glacial_icon().expect("embedded small/tray HICON should load");
        let large = create_app_large_icon().expect("embedded large HICON should load");
        assert!(!small.0.is_null());
        assert!(!large.0.is_null());
        unsafe {
            let _ = DestroyIcon(small);
            let _ = DestroyIcon(large);
        }
    }
}
