use crate::wide_null;
use crate::WM_APP_DESKTOP_CHANGED;
use kori_core::{DefaultRuleEngine, DesktopItem, ItemSource, RuleEngine};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_PublicDesktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub struct WindowsDesktopSource {
    pub pinned_paths: HashSet<String>,
}

impl WindowsDesktopSource {
    pub fn new(pinned_paths: HashSet<String>) -> Self {
        Self { pinned_paths }
    }
}

impl ItemSource for WindowsDesktopSource {
    fn source_name(&self) -> &'static str {
        "Windows Desktop"
    }

    fn collect_items(&self) -> Result<Vec<DesktopItem>, String> {
        Ok(scan_desktop(&self.pinned_paths))
    }
}

pub fn user_desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop).or_else(|| {
        std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop"))
    })
}

pub fn public_desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_PublicDesktop).or_else(|| {
        std::env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Desktop"))
    })
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let ptr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0 as _));
        path_str.map(PathBuf::from)
    }
}

pub fn scan_desktop(pinned_paths: &HashSet<String>) -> Vec<DesktopItem> {
    let mut items = Vec::new();
    let mut seen_paths = HashSet::<String>::new();
    let engine = DefaultRuleEngine;

    if let Some(dir) = user_desktop_dir() {
        read_dir_items(&dir, false, pinned_paths, &engine, &mut seen_paths, &mut items);
    }
    if let Some(dir) = public_desktop_dir() {
        read_dir_items(&dir, true, pinned_paths, &engine, &mut seen_paths, &mut items);
    }

    items
}

/// Build a `DesktopItem` for an arbitrary user-collected external file or folder
/// without moving or modifying the original path on disk.
pub fn item_from_path(path: &Path, pinned_paths: &HashSet<String>) -> Option<DesktopItem> {
    let meta = std::fs::metadata(path).ok()?;
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let key = path.to_string_lossy().to_ascii_lowercase();
    let is_dir = meta.is_dir();
    let ext = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default()
    };

    let display_name = if is_dir {
        file_name
    } else if ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url") {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(file_name);
        clean_shortcut_display_name(&stem)
    } else {
        file_name
    };

    let modified_unix = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let engine = DefaultRuleEngine;
    let category = engine.categorize(&ext, is_dir);
    let pinned = pinned_paths.contains(&key);

    Some(DesktopItem {
        id: key,
        name: display_name,
        path: path.to_path_buf(),
        ext,
        category,
        size_bytes: if is_dir { 0 } else { meta.len() },
        modified_unix,
        is_dir,
        is_public: false,
        pinned,
    })
}

fn read_dir_items(
    dir: &Path,
    is_public: bool,
    pinned_paths: &HashSet<String>,
    engine: &DefaultRuleEngine,
    seen_paths: &mut HashSet<String>,
    out: &mut Vec<DesktopItem>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name_os) = path.file_name() else {
            continue;
        };
        let file_name = file_name_os.to_string_lossy().to_string();
        if file_name.eq_ignore_ascii_case("desktop.ini")
            || file_name.eq_ignore_ascii_case("thumbs.db")
            || file_name.starts_with("~$")
        {
            continue;
        }

        let Ok(meta) = entry.metadata() else {
            continue;
        };

        // Skip Windows hidden+system metadata files (e.g. desktop.ini / protected shell files)
        use std::os::windows::fs::MetadataExt;
        let attrs = meta.file_attributes();
        if (attrs & FILE_ATTRIBUTE_HIDDEN.0 != 0) && (attrs & FILE_ATTRIBUTE_SYSTEM.0 != 0) {
            continue;
        }

        let key = path.to_string_lossy().to_ascii_lowercase();
        if !seen_paths.insert(key.clone()) {
            continue;
        }

        let is_dir = meta.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_string())
                .unwrap_or_default()
        };

        let display_name = if is_dir {
            file_name.clone()
        } else if ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url") {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| file_name.clone());
            clean_shortcut_display_name(&stem)
        } else {
            file_name.clone()
        };

        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let category = engine.categorize(&ext, is_dir);
        let pinned = pinned_paths.contains(&key);

        out.push(DesktopItem {
            id: key,
            name: display_name,
            path,
            ext,
            category,
            size_bytes: if is_dir { 0 } else { meta.len() },
            modified_unix,
            is_dir,
            is_public,
            pinned,
        });
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Strip noisy Windows shortcut suffixes (e.g. ".exe - 快捷方式") for clean UI display
/// without modifying any underlying files on disk.
fn clean_shortcut_display_name(raw: &str) -> String {
    let mut s = raw.trim();
    for suffix in [" - 快捷方式", " - Shortcut", " - 捷径"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            let candidate = stripped.trim_end();
            if !candidate.is_empty() {
                s = candidate;
                break;
            }
        }
    }
    if s.len() > 4 && s.as_bytes()[s.len() - 4..].eq_ignore_ascii_case(b".exe") {
        let candidate = s[..s.len() - 4].trim_end();
        if !candidate.is_empty() {
            s = candidate;
        }
    }
    s.to_string()
}

pub struct DesktopWatcher {
    stop: Arc<AtomicBool>,
}

impl DesktopWatcher {
    pub fn start(target_hwnd: isize) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(user_dir) = user_desktop_dir() {
            spawn_dir_watcher(user_dir, target_hwnd, stop.clone());
        }
        if let Some(pub_dir) = public_desktop_dir() {
            spawn_dir_watcher(pub_dir, target_hwnd, stop.clone());
        }
        Self { stop }
    }
}

impl Drop for DesktopWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn_dir_watcher(dir: PathBuf, target_hwnd: isize, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("kori-fs-watch".into())
        .spawn(move || {
            let wide = wide_null(&dir.to_string_lossy());
            let handle = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    FILE_LIST_DIRECTORY.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    None,
                )
            };
            let Ok(handle) = handle else {
                return;
            };

            let mut buffer = [0u8; 4096];
            let mut bytes_returned = 0u32;

            while !stop.load(Ordering::Relaxed) {
                let ok = unsafe {
                    ReadDirectoryChangesW(
                        handle,
                        buffer.as_mut_ptr() as _,
                        buffer.len() as u32,
                        false,
                        FILE_NOTIFY_CHANGE_FILE_NAME
                            | FILE_NOTIFY_CHANGE_DIR_NAME
                            | FILE_NOTIFY_CHANGE_LAST_WRITE,
                        Some(&mut bytes_returned),
                        None,
                        None,
                    )
                };
                if ok.is_err() || stop.load(Ordering::Relaxed) {
                    break;
                }
                if bytes_returned > 0 && has_relevant_change(&buffer[..bytes_returned as usize]) {
                    std::thread::sleep(Duration::from_millis(120));
                    unsafe {
                        let _ = PostMessageW(
                            HWND(target_hwnd as _),
                            WM_APP_DESKTOP_CHANGED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(handle);
            }
        })
        .ok();
}

fn has_relevant_change(buf: &[u8]) -> bool {
    let mut offset = 0usize;
    while offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= buf.len() {
        let info = unsafe { &*(buf.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
        if matches!(
            info.Action,
            FILE_ACTION_ADDED
                | FILE_ACTION_REMOVED
                | FILE_ACTION_MODIFIED
                | FILE_ACTION_RENAMED_OLD_NAME
                | FILE_ACTION_RENAMED_NEW_NAME
        ) {
            return true;
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        offset += info.NextEntryOffset as usize;
    }
    false
}
