use crate::wide_null;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const SERIALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";
const VALUE_NAME: &str = "Kori";
const TASK_NAME: &str = "KoriDesktopGuardian";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_registry_autostart_enabled() -> bool {
    let key_w = wide_null(RUN_KEY);
    let val_w = wide_null(VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut size = 0u32;
        let exists = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        exists && size > 0
    }
}

pub fn is_task_autostart_enabled() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn is_autostart_enabled() -> bool {
    is_registry_autostart_enabled() || is_task_autostart_enabled()
}

pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
    let reg_res = set_registry_autostart(enable);
    let task_res = set_task_autostart(enable);
    let _ = set_zero_startup_delay(enable);
    if enable {
        reg_res.or(task_res)
    } else {
        Ok(())
    }
}

/// Remove Windows Explorer's artificial logon startup delay (~10s idle wait)
/// so early-boot desktop replacement runs immediately at session start.
fn set_zero_startup_delay(enable: bool) -> Result<(), String> {
    let key_w = wide_null(SERIALIZE_KEY);
    let val_delay = wide_null("StartupDelayInMSec");
    let val_idle = wide_null("WaitForIdleState");
    unsafe {
        let mut hkey = HKEY::default();
        if enable {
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
            let zero_bytes = 0u32.to_le_bytes();
            let r1 = RegSetValueExW(
                hkey,
                PCWSTR(val_delay.as_ptr()),
                0,
                REG_DWORD,
                Some(&zero_bytes),
            );
            let r2 = RegSetValueExW(
                hkey,
                PCWSTR(val_idle.as_ptr()),
                0,
                REG_DWORD,
                Some(&zero_bytes),
            );
            let _ = RegCloseKey(hkey);
            r1.ok().and(r2.ok()).map_err(|e| e.to_string())
        } else {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(key_w.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
            .is_ok()
            {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_delay.as_ptr()));
                let _ = RegDeleteValueW(hkey, PCWSTR(val_idle.as_ptr()));
                let _ = RegCloseKey(hkey);
            }
            Ok(())
        }
    }
}

pub fn ensure_autostart_enforced(enforced: bool) {
    if enforced {
        let _ = set_autostart_enabled(true);
    }
}

fn set_registry_autostart(enable: bool) -> Result<(), String> {
    let key_w = wide_null(RUN_KEY);
    let val_w = wide_null(VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| e.to_string())?;

        let res = if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --guardian --early-boot", exe.display());
            let wide = wide_null(&cmd);
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_SZ, Some(bytes))
        } else {
            RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()))
        };

        let _ = RegCloseKey(hkey);
        res.ok().map_err(|e| e.to_string())
    }
}

fn set_task_autostart(enable: bool) -> Result<(), String> {
    if !enable {
        let _ = Command::new("schtasks.exe")
            .args(["/Delete", "/F", "/TN", TASK_NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_escaped = escape_xml(&exe.to_string_lossy());
    let username = std::env::var("USERNAME").unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let user_id = if !domain.is_empty() && !username.is_empty() {
        format!("{domain}\\{username}")
    } else {
        username
    };
    let user_xml = if !user_id.is_empty() {
        format!("<UserId>{}</UserId>", escape_xml(&user_id))
    } else {
        String::new()
    };
    let build_xml = |run_level: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      {user_xml}
      <Delay>PT0S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      {user_xml}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{run_level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe_escaped}</Command>
      <Arguments>--guardian --early-boot</Arguments>
    </Exec>
  </Actions>
</Task>"#
        )
    };

    let mut last_err = String::new();
    for run_level in ["HighestAvailable", "LeastPrivilege"] {
        let xml = build_xml(run_level);
        let tmp_xml = std::env::temp_dir().join("kori_guardian_task.xml");
        let mut utf16_bytes = Vec::with_capacity(2 + xml.len() * 2);
        utf16_bytes.extend_from_slice(&[0xFF, 0xFE]);
        for u in xml.encode_utf16() {
            utf16_bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&tmp_xml, &utf16_bytes).map_err(|e| e.to_string())?;

        let output = Command::new("schtasks.exe")
            .args([
                "/Create",
                "/F",
                "/TN",
                TASK_NAME,
                "/XML",
                &tmp_xml.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        let _ = std::fs::remove_file(&tmp_xml);

        match output {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) => {
                last_err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
    }
    Err(last_err)
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
