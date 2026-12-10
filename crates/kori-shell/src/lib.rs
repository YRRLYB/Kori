pub mod actions;
pub mod autostart;
pub mod desktop;
pub mod desktop_icons;
pub mod explorer_menu;
pub mod hooks;
pub mod icons;
pub mod metrics;
pub mod pc_search;
pub mod tray;
pub mod wallpaper;
pub mod window_manager;

pub const WM_APP_TOGGLE_PANEL: u32 = 0x8001;
pub const WM_APP_DESKTOP_CHANGED: u32 = 0x8002;
pub const WM_APP_ICON_READY: u32 = 0x8003;
pub const WM_APP_TRAY_EVENT: u32 = 0x8004;
pub const WM_APP_PREVIEW_READY: u32 = 0x8005;
pub const WM_APP_SHOW_PANEL: u32 = 0x8006;
pub const WM_APP_HOTCORNER: u32 = 0x8007;
pub const WM_APP_STAGE_SYNC: u32 = 0x8008;
pub const WM_APP_LAUNCH_READY: u32 = 0x8009;
pub const WM_APP_GAME_HIDE: u32 = 0x800A;
pub const WM_APP_SEARCH_READY: u32 = 0x800B;
pub const WM_APP_DESKTOP_RCLICK: u32 = 0x800C;

pub(crate) fn wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}
