use crate::wide_null;
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA,
};

pub const KORI_COPYDATA_COLLECT: usize = 0x4B4F_5249;

const FILE_MENU_KEY: &str = r"Software\Classes\*\shell\KoriCollect";
const DIR_MENU_KEY: &str = r"Software\Classes\Directory\shell\KoriCollect";
const DIR_BG_MENU_KEY: &str = r"Software\Classes\Directory\Background\shell\KoriCollect";

pub fn normalize_collected_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let is_drive_root = bytes.len() == 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/');
    let cleaned = if is_drive_root {
        trimmed
    } else {
        trimmed.trim_end_matches(['\\', '/'])
    };
    if cleaned.is_empty() {
        return None;
    }
    // Restore trailing backslash for bare drive specifier like "D:" -> "D:\"
    let normalized = if cleaned.len() == 2 && cleaned.as_bytes()[1] == b':' {
        format!("{cleaned}\\")
    } else {
        cleaned.to_string()
    };
    Some(PathBuf::from(normalized))
}

pub fn format_collect_command(exe: &Path, placeholder: &str) -> String {
    format!("\"{}\" --collect \"{}\"", exe.display(), placeholder)
}

pub fn is_explorer_menu_enabled() -> bool {
    let key_w = wide_null(FILE_MENU_KEY);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

pub fn set_explorer_menu_enabled(enable: bool) -> Result<(), String> {
    if !enable {
        for key in [FILE_MENU_KEY, DIR_MENU_KEY, DIR_BG_MENU_KEY] {
            let key_w = wide_null(key);
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()));
            }
        }
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let icon_val = format!("{},0", exe.display());

    register_shell_verb(
        FILE_MENU_KEY,
        "收到 Kori",
        &icon_val,
        &format_collect_command(&exe, "%1"),
    )?;
    register_shell_verb(
        DIR_MENU_KEY,
        "收到 Kori",
        &icon_val,
        &format_collect_command(&exe, "%1"),
    )?;
    register_shell_verb(
        DIR_BG_MENU_KEY,
        "将此文件夹收到 Kori",
        &icon_val,
        &format_collect_command(&exe, "%V"),
    )?;
    Ok(())
}

pub fn ensure_explorer_menu_synced(enabled: bool) {
    if enabled {
        let _ = set_explorer_menu_enabled(true);
    }
}

fn register_shell_verb(
    base_key: &str,
    label: &str,
    icon_val: &str,
    command_line: &str,
) -> Result<(), String> {
    set_reg_sz(base_key, None, label)?;
    set_reg_sz(base_key, Some("Icon"), icon_val)?;
    let cmd_key = format!(r"{base_key}\command");
    set_reg_sz(&cmd_key, None, command_line)?;
    Ok(())
}

fn set_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<(), String> {
    let key_w = wide_null(subkey);
    let val_w = value_name.map(wide_null);
    let data_w = wide_null(data);
    unsafe {
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| e.to_string())?;

        let bytes = std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2);
        let name_ptr = match &val_w {
            Some(v) => PCWSTR(v.as_ptr()),
            None => PCWSTR::null(),
        };
        let res = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        res.ok().map_err(|e| e.to_string())
    }
}

/// Forward a collected file/folder path to the running `KoriDesktopWindow` via `WM_COPYDATA`.
/// Returns `true` if the live Kori window received and handled the message.
pub fn send_collect_to_running_instance(path: &Path) -> bool {
    let utf8 = path.to_string_lossy();
    let bytes = utf8.as_bytes();
    if bytes.is_empty() || bytes.len() > 32_768 {
        return false;
    }
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("KoriDesktopWindow"), None) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        let cds = COPYDATASTRUCT {
            dwData: KORI_COPYDATA_COLLECT,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut out_res: usize = 0;
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut out_res),
        );
        sent.0 != 0 && out_res != 0
    }
}

/// Decode a `WM_COPYDATA` payload sent by `kori.exe --collect <path>`.
pub unsafe fn decode_collect_copydata(lparam: LPARAM) -> Option<PathBuf> {
    if lparam.0 == 0 {
        return None;
    }
    let cds = &*(lparam.0 as *const COPYDATASTRUCT);
    if cds.dwData != KORI_COPYDATA_COLLECT
        || cds.cbData == 0
        || cds.cbData > 32_768
        || cds.lpData.is_null()
    {
        return None;
    }
    let slice = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
    let raw = std::str::from_utf8(slice).ok()?;
    normalize_collected_path(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_collected_path_handles_quotes_trailing_slashes_and_drive_roots() {
        assert_eq!(
            normalize_collected_path(r#" "D:\Work\Projects\" "#),
            Some(PathBuf::from(r"D:\Work\Projects"))
        );
        assert_eq!(
            normalize_collected_path(r"E:\"),
            Some(PathBuf::from(r"E:\"))
        );
        assert_eq!(
            normalize_collected_path("F:"),
            Some(PathBuf::from(r"F:\"))
        );
        assert_eq!(normalize_collected_path("   "), None);
    }

    #[test]
    fn format_collect_command_quotes_exe_and_placeholder() {
        let cmd = format_collect_command(Path::new(r"E:\Code\Kori\target\release\kori.exe"), "%V");
        assert_eq!(
            cmd,
            r#""E:\Code\Kori\target\release\kori.exe" --collect "%V""#
        );
    }
}
