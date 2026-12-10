use crate::desktop::user_desktop_dir;
use crate::wide_null;
use kori_core::ColumnKind;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Once;
use windows::core::{implement, Interface, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, LPARAM, LRESULT,
    S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IDataObject, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, FileOpenDialog, IContextMenu, IContextMenu2, IContextMenu3, IFileOpenDialog,
    IShellFolder, SHBindToObject, SHBindToParent, SHFileOperationW, SHGetDesktopFolder,
    SHParseDisplayName, ShellExecuteW, CMF_NORMAL, CMINVOKECOMMANDINFO, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
    FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FO_DELETE, HDROP, SHFILEOPSTRUCTW,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    InsertMenuW, IsWindowVisible, RegisterClassW, SetForegroundWindow, TrackPopupMenuEx, HMENU,
    MF_BYPOSITION, MF_POPUP, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuResult {
    None,
    AddToKori,
    RemoveFromKori,
    ToggleDesktopVisible,
    TogglePin,
    MoveToColumn(ColumnKind),
    ExecutedNative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopBgMenuResult {
    None,
    OpenKori,
    AddFiles,
    AddFolder,
    ToggleTheme,
    ToggleCleanDesktop,
    ResetOrder,
    UndoResetOrder,
    ExecutedNative,
}

thread_local! {
    static ACTIVE_CTX_MENU: RefCell<Option<(Option<IContextMenu3>, Option<IContextMenu2>)>> =
        const { RefCell::new(None) };
}

static MENU_HOST_CLASS_ONCE: Once = Once::new();
const MENU_HOST_CLASS_NAME: &str = "KoriContextMenuHost";

unsafe extern "system" fn menu_host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        let active = ACTIVE_CTX_MENU.with(|slot| slot.borrow().clone());
        if let Some((ctx3, ctx2)) = active {
            if let Some(c3) = ctx3 {
                let mut res = LRESULT(0);
                if c3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut res)).is_ok() {
                    return res;
                }
            } else if let Some(c2) = ctx2 {
                if msg != WM_MENUCHAR && c2.HandleMenuMsg(msg, wparam, lparam).is_ok() {
                    return LRESULT(0);
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_menu_host_window(owner: HWND, screen_x: i32, screen_y: i32) -> Option<HWND> {
    let class_w = wide_null(MENU_HOST_CLASS_NAME);
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    MENU_HOST_CLASS_ONCE.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(menu_host_wndproc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    });
    let effective_owner = if !owner.0.is_null() && IsWindowVisible(owner).as_bool() {
        owner
    } else {
        HWND::default()
    };
    CreateWindowExW(
        WS_EX_TOOLWINDOW,
        PCWSTR(class_w.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        screen_x,
        screen_y,
        0,
        0,
        effective_owner,
        None,
        hinst,
        None,
    )
    .ok()
}

/// Track a shell `IContextMenu` popup while forwarding `WM_INITMENUPOPUP`,
/// `WM_DRAWITEM`, `WM_MEASUREITEM`, and `WM_MENUCHAR` to `IContextMenu3`/`IContextMenu2`
/// so native submenus like "新建 ▸", "打开方式 ▸", and "发送到 ▸" populate and draw icons.
unsafe fn track_shell_context_menu(
    owner: HWND,
    ctx_menu: &IContextMenu,
    hmenu: HMENU,
    screen_x: i32,
    screen_y: i32,
) -> u32 {
    let ctx3 = ctx_menu.cast::<IContextMenu3>().ok();
    let ctx2 = if ctx3.is_none() {
        ctx_menu.cast::<IContextMenu2>().ok()
    } else {
        None
    };

    let host = create_menu_host_window(owner, screen_x, screen_y);
    let track_hwnd = host.unwrap_or(owner);
    ACTIVE_CTX_MENU.with(|slot| {
        *slot.borrow_mut() = Some((ctx3, ctx2));
    });
    let _ = SetForegroundWindow(track_hwnd);
    let cmd = TrackPopupMenuEx(
        hmenu,
        (TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
        screen_x,
        screen_y,
        track_hwnd,
        None,
    );
    ACTIVE_CTX_MENU.with(|slot| {
        *slot.borrow_mut() = None;
    });
    if let Some(h) = host {
        let _ = DestroyWindow(h);
    }
    if cmd.0 > 0 {
        cmd.0 as u32
    } else {
        0
    }
}

#[implement(IDropSource)]
struct SimpleDropSource;

impl IDropSource_Impl for SimpleDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        f_escape_pressed: BOOL,
        grf_key_state: MODIFIERKEYS_FLAGS,
    ) -> HRESULT {
        if f_escape_pressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grf_key_state.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dw_effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub fn start_file_drag(hwnd: HWND, path: &Path) {
    let wide = wide_null(&path.to_string_lossy());
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
            && !pidl.is_null()
        {
            let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            let folder_res: windows::core::Result<IShellFolder> =
                SHBindToParent(pidl, Some(&mut child_pidl));
            if let Ok(folder) = folder_res {
                let items = [child_pidl as *const ITEMIDLIST];
                let data_res: windows::core::Result<IDataObject> =
                    folder.GetUIObjectOf(hwnd, &items, None);
                if let Ok(data_obj) = data_res {
                    let drop_src: IDropSource = SimpleDropSource.into();
                    let mut effect = DROPEFFECT(0);
                    let _ = DoDragDrop(
                        &data_obj,
                        &drop_src,
                        DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
                        &mut effect,
                    );
                }
            }
            CoTaskMemFree(Some(pidl as _));
        }
    }
}

pub fn open_item(path: &Path) -> Result<(), String> {
    let verb = wide_null("open");
    let file = wide_null(&path.to_string_lossy());
    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) <= 32 {
        Err(format!("无法打开 {}", path.display()))
    } else {
        Ok(())
    }
}

pub fn reveal_in_explorer(path: &Path) {
    let explorer = wide_null("explorer.exe");
    let arg = wide_null(&format!("/select,\"{}\"", path.display()));
    unsafe {
        let _ = ShellExecuteW(
            None,
            None,
            PCWSTR(explorer.as_ptr()),
            PCWSTR(arg.as_ptr()),
            None,
            SW_SHOWNORMAL,
        );
    }
}

pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    let raw = path.to_string_lossy();
    let cleaned = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut from = wide_null(cleaned);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    let ret = unsafe { SHFileOperationW(&mut op) };
    if ret == 0 && !op.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        Err(format!("移入回收站失败 (code={ret}): {}", path.display()))
    }
}

pub fn show_native_context_menu(
    hwnd: HWND,
    path: &Path,
    screen_x: i32,
    screen_y: i32,
    is_pinned: bool,
    is_desktop_item: bool,
    is_extra_item: bool,
    is_desktop_visible: bool,
) -> ContextMenuResult {
    const ID_MOVE_FREQ: u32 = 0x7EF1;
    const ID_MOVE_TOOLS: u32 = 0x7EF2;
    const ID_MOVE_GAMES: u32 = 0x7EF3;
    const ID_MOVE_FILES: u32 = 0x7EF4;
    const ID_CUSTOM_ADD_KORI: u32 = 0x7EFD;
    const ID_CUSTOM_REMOVE_KORI: u32 = 0x7EFE;
    const ID_CUSTOM_DESKTOP_VIS: u32 = 0x7EFF;
    const ID_CUSTOM_PIN: u32 = 0x7F00;
    const ID_CUSTOM_OPEN: u32 = 0x7F01;
    const ID_CUSTOM_REVEAL: u32 = 0x7F02;

    let in_kori = is_desktop_item || is_extra_item;

    let build_move_submenu = || -> Option<HMENU> {
        unsafe {
            let sub = CreatePopupMenu().ok()?;
            for (id, kind) in [
                (ID_MOVE_FREQ, ColumnKind::Frequent),
                (ID_MOVE_TOOLS, ColumnKind::Tools),
                (ID_MOVE_GAMES, ColumnKind::Games),
                (ID_MOVE_FILES, ColumnKind::Files),
            ] {
                let lbl = wide_null(kind.label());
                let _ = AppendMenuW(sub, MF_STRING, id as usize, PCWSTR(lbl.as_ptr()));
            }
            Some(sub)
        }
    };

    let wide = wide_null(&path.to_string_lossy());
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
            && !pidl.is_null()
        {
            let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            let folder_res: windows::core::Result<IShellFolder> =
                SHBindToParent(pidl, Some(&mut child_pidl));
            if let Ok(folder) = folder_res {
                let items = [child_pidl as *const ITEMIDLIST];
                let ctx_res: windows::core::Result<IContextMenu> =
                    folder.GetUIObjectOf(hwnd, &items, None);
                if let Ok(ctx_menu) = ctx_res {
                    if let Ok(hmenu) = CreatePopupMenu() {
                        let _ = ctx_menu.QueryContextMenu(hmenu, 0, 1, 0x7000, CMF_NORMAL);

                        let mut insert_pos = 0u32;
                        if !in_kori {
                            let add_lbl = wide_null("收到 Kori（保留原位置）");
                            let _ = InsertMenuW(
                                hmenu,
                                insert_pos,
                                MF_BYPOSITION | MF_STRING,
                                ID_CUSTOM_ADD_KORI as usize,
                                PCWSTR(add_lbl.as_ptr()),
                            );
                            insert_pos += 1;
                        } else if is_extra_item {
                            let rm_lbl = wide_null("从 Kori 移除（不删原文件）");
                            let _ = InsertMenuW(
                                hmenu,
                                insert_pos,
                                MF_BYPOSITION | MF_STRING,
                                ID_CUSTOM_REMOVE_KORI as usize,
                                PCWSTR(rm_lbl.as_ptr()),
                            );
                            insert_pos += 1;
                        }

                        let vis_label = wide_null(if is_desktop_visible {
                            "取消桌面常驻（仅保留在 Kori 中）"
                        } else {
                            "在桌面上常驻显示"
                        });
                        let _ = InsertMenuW(
                            hmenu,
                            insert_pos,
                            MF_BYPOSITION | MF_STRING,
                            ID_CUSTOM_DESKTOP_VIS as usize,
                            PCWSTR(vis_label.as_ptr()),
                        );
                        insert_pos += 1;

                        let pin_label = wide_null(if is_pinned {
                            "取消置顶「常用 & 近期」"
                        } else {
                            "置顶到「常用 & 近期」"
                        });
                        let _ = InsertMenuW(
                            hmenu,
                            insert_pos,
                            MF_BYPOSITION | MF_STRING,
                            ID_CUSTOM_PIN as usize,
                            PCWSTR(pin_label.as_ptr()),
                        );
                        insert_pos += 1;

                        if in_kori {
                            if let Some(sub) = build_move_submenu() {
                                let move_lbl = wide_null("移动到分栏");
                                if InsertMenuW(
                                    hmenu,
                                    insert_pos,
                                    MF_BYPOSITION | MF_POPUP | MF_STRING,
                                    sub.0 as usize,
                                    PCWSTR(move_lbl.as_ptr()),
                                )
                                .is_ok()
                                {
                                    insert_pos += 1;
                                } else {
                                    let _ = DestroyMenu(sub);
                                }
                            }
                        }

                        let _ = InsertMenuW(
                            hmenu,
                            insert_pos,
                            MF_BYPOSITION | MF_SEPARATOR,
                            0,
                            None,
                        );

                        let cmd = track_shell_context_menu(hwnd, &ctx_menu, hmenu, screen_x, screen_y);

                        let res = match cmd {
                            ID_CUSTOM_ADD_KORI => ContextMenuResult::AddToKori,
                            ID_CUSTOM_REMOVE_KORI => ContextMenuResult::RemoveFromKori,
                            ID_CUSTOM_DESKTOP_VIS => ContextMenuResult::ToggleDesktopVisible,
                            ID_CUSTOM_PIN => ContextMenuResult::TogglePin,
                            ID_MOVE_FREQ => ContextMenuResult::MoveToColumn(ColumnKind::Frequent),
                            ID_MOVE_TOOLS => ContextMenuResult::MoveToColumn(ColumnKind::Tools),
                            ID_MOVE_GAMES => ContextMenuResult::MoveToColumn(ColumnKind::Games),
                            ID_MOVE_FILES => ContextMenuResult::MoveToColumn(ColumnKind::Files),
                            x if x > 0 && x < 0x7001 => {
                                let verb = (x - 1) as usize as *const u8;
                                let info = CMINVOKECOMMANDINFO {
                                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                                    fMask: 0,
                                    hwnd,
                                    lpVerb: PCSTR(verb),
                                    lpParameters: PCSTR::null(),
                                    lpDirectory: PCSTR::null(),
                                    nShow: SW_SHOWNORMAL.0,
                                    dwHotKey: 0,
                                    hIcon: Default::default(),
                                };
                                let _ = ctx_menu.InvokeCommand(&info);
                                ContextMenuResult::ExecutedNative
                            }
                            _ => ContextMenuResult::None,
                        };

                        let _ = DestroyMenu(hmenu);
                        CoTaskMemFree(Some(pidl as _));
                        return res;
                    }
                }
            }
            CoTaskMemFree(Some(pidl as _));
        }

        if let Ok(hmenu) = CreatePopupMenu() {
            if !in_kori {
                let add_lbl = wide_null("收到 Kori（保留原位置）");
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    ID_CUSTOM_ADD_KORI as usize,
                    PCWSTR(add_lbl.as_ptr()),
                );
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            } else if is_extra_item {
                let rm_lbl = wide_null("从 Kori 移除（不删原文件）");
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    ID_CUSTOM_REMOVE_KORI as usize,
                    PCWSTR(rm_lbl.as_ptr()),
                );
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            }
            let open_lbl = wide_null("打开");
            let reveal_lbl = wide_null("在资源管理器中显示");
            let pin_lbl = wide_null(if is_pinned {
                "取消置顶「常用 & 近期」"
            } else {
                "置顶到「常用 & 近期」"
            });
            let _ = AppendMenuW(hmenu, MF_STRING, ID_CUSTOM_OPEN as usize, PCWSTR(open_lbl.as_ptr()));
            let _ = AppendMenuW(hmenu, MF_STRING, ID_CUSTOM_REVEAL as usize, PCWSTR(reveal_lbl.as_ptr()));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let vis_lbl = wide_null(if is_desktop_visible {
                "取消桌面常驻"
            } else {
                "在桌面上常驻显示"
            });
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                ID_CUSTOM_DESKTOP_VIS as usize,
                PCWSTR(vis_lbl.as_ptr()),
            );
            if in_kori {
                if let Some(sub) = build_move_submenu() {
                    let move_lbl = wide_null("移动到分栏");
                    if AppendMenuW(
                        hmenu,
                        MF_POPUP | MF_STRING,
                        sub.0 as usize,
                        PCWSTR(move_lbl.as_ptr()),
                    )
                    .is_err()
                    {
                        let _ = DestroyMenu(sub);
                    }
                }
            }
            let _ = AppendMenuW(hmenu, MF_STRING, ID_CUSTOM_PIN as usize, PCWSTR(pin_lbl.as_ptr()));

            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                screen_x,
                screen_y,
                hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            match cmd.0 as u32 {
                ID_CUSTOM_ADD_KORI => return ContextMenuResult::AddToKori,
                ID_CUSTOM_REMOVE_KORI => return ContextMenuResult::RemoveFromKori,
                ID_CUSTOM_DESKTOP_VIS => return ContextMenuResult::ToggleDesktopVisible,
                ID_CUSTOM_PIN => return ContextMenuResult::TogglePin,
                ID_MOVE_FREQ => return ContextMenuResult::MoveToColumn(ColumnKind::Frequent),
                ID_MOVE_TOOLS => return ContextMenuResult::MoveToColumn(ColumnKind::Tools),
                ID_MOVE_GAMES => return ContextMenuResult::MoveToColumn(ColumnKind::Games),
                ID_MOVE_FILES => return ContextMenuResult::MoveToColumn(ColumnKind::Files),
                ID_CUSTOM_OPEN => {
                    let _ = open_item(path);
                    return ContextMenuResult::ExecutedNative;
                }
                ID_CUSTOM_REVEAL => {
                    reveal_in_explorer(path);
                    return ContextMenuResult::ExecutedNative;
                }
                _ => {}
            }
        }
    }
    ContextMenuResult::None
}

/// Show the genuine Windows Desktop background context menu ("新建 ▸", "粘贴", "刷新",
/// "在终端中打开", "显示设置", "个性化", ...) with Kori's concise actions prepended at the top.
pub fn show_native_desktop_background_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    theme_label: &str,
    clean_desktop: bool,
    has_custom_order: bool,
    can_undo_reset: bool,
    show_open_kori: bool,
) -> DesktopBgMenuResult {
    const ID_OPEN_KORI: u32 = 0x7F0F;
    const ID_ADD_FILES: u32 = 0x7F10;
    const ID_ADD_FOLDER: u32 = 0x7F11;
    const ID_TOGGLE_THEME: u32 = 0x7F12;
    const ID_TOGGLE_CLEAN: u32 = 0x7F13;
    const ID_RESET_ORDER: u32 = 0x7F14;
    const ID_UNDO_RESET_ORDER: u32 = 0x7F15;

    let prepend_kori_items = |hmenu: HMENU, add_separator: bool| unsafe {
        let mut pos = 0u32;
        if show_open_kori {
            let open_lbl = wide_null("打开 Kori 桌面");
            let _ = InsertMenuW(
                hmenu,
                pos,
                MF_BYPOSITION | MF_STRING,
                ID_OPEN_KORI as usize,
                PCWSTR(open_lbl.as_ptr()),
            );
            pos += 1;
        }
        let add_f = wide_null("添加外部文件到 Kori...");
        let _ = InsertMenuW(
            hmenu,
            pos,
            MF_BYPOSITION | MF_STRING,
            ID_ADD_FILES as usize,
            PCWSTR(add_f.as_ptr()),
        );
        pos += 1;

        let add_d = wide_null("添加外部文件夹到 Kori...");
        let _ = InsertMenuW(
            hmenu,
            pos,
            MF_BYPOSITION | MF_STRING,
            ID_ADD_FOLDER as usize,
            PCWSTR(add_d.as_ptr()),
        );
        pos += 1;

        let theme_lbl = wide_null(&format!("外观主题：{theme_label}（切换）"));
        let _ = InsertMenuW(
            hmenu,
            pos,
            MF_BYPOSITION | MF_STRING,
            ID_TOGGLE_THEME as usize,
            PCWSTR(theme_lbl.as_ptr()),
        );
        pos += 1;

        let clean_lbl = wide_null(if clean_desktop {
            "纯净桌面：已开启（恢复原生图标）"
        } else {
            "纯净桌面：已关闭（隐藏原生图标）"
        });
        let _ = InsertMenuW(
            hmenu,
            pos,
            MF_BYPOSITION | MF_STRING,
            ID_TOGGLE_CLEAN as usize,
            PCWSTR(clean_lbl.as_ptr()),
        );
        pos += 1;

        if can_undo_reset {
            let undo_lbl = wide_null("撤销：恢复刚才的排列 (Ctrl+Z)");
            let _ = InsertMenuW(
                hmenu,
                pos,
                MF_BYPOSITION | MF_STRING,
                ID_UNDO_RESET_ORDER as usize,
                PCWSTR(undo_lbl.as_ptr()),
            );
            pos += 1;
        }

        if has_custom_order {
            let reset_lbl = wide_null("恢复默认排列");
            let _ = InsertMenuW(
                hmenu,
                pos,
                MF_BYPOSITION | MF_STRING,
                ID_RESET_ORDER as usize,
                PCWSTR(reset_lbl.as_ptr()),
            );
            pos += 1;
        }

        if add_separator {
            let _ = InsertMenuW(hmenu, pos, MF_BYPOSITION | MF_SEPARATOR, 0, None);
        }
    };

    let map_kori_cmd = |cmd: u32| -> Option<DesktopBgMenuResult> {
        match cmd {
            ID_OPEN_KORI => Some(DesktopBgMenuResult::OpenKori),
            ID_ADD_FILES => Some(DesktopBgMenuResult::AddFiles),
            ID_ADD_FOLDER => Some(DesktopBgMenuResult::AddFolder),
            ID_TOGGLE_THEME => Some(DesktopBgMenuResult::ToggleTheme),
            ID_TOGGLE_CLEAN => Some(DesktopBgMenuResult::ToggleCleanDesktop),
            ID_RESET_ORDER => Some(DesktopBgMenuResult::ResetOrder),
            ID_UNDO_RESET_ORDER => Some(DesktopBgMenuResult::UndoResetOrder),
            _ => None,
        }
    };

    unsafe {
        let invoke_hwnd = if !hwnd.0.is_null() && IsWindowVisible(hwnd).as_bool() {
            hwnd
        } else {
            HWND::default()
        };
        let folder: Option<IShellFolder> = user_desktop_dir()
            .and_then(|dir| {
                let wide = wide_null(&dir.to_string_lossy());
                let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
                if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
                    && !pidl.is_null()
                {
                    let res: windows::core::Result<IShellFolder> =
                        SHBindToObject(None, pidl, None);
                    CoTaskMemFree(Some(pidl as _));
                    res.ok()
                } else {
                    None
                }
            })
            .or_else(|| SHGetDesktopFolder().ok());

        if let Some(shell_folder) = folder {
            if let Ok(ctx_menu) = shell_folder.CreateViewObject::<_, IContextMenu>(invoke_hwnd) {
                if let Ok(hmenu) = CreatePopupMenu() {
                    let _ = ctx_menu.QueryContextMenu(hmenu, 0, 1, 0x7000, CMF_NORMAL);
                    prepend_kori_items(hmenu, true);

                    let cmd = track_shell_context_menu(hwnd, &ctx_menu, hmenu, screen_x, screen_y);
                    let res = if let Some(kori_res) = map_kori_cmd(cmd) {
                        kori_res
                    } else if cmd > 0 && cmd < 0x7001 {
                        let verb = (cmd - 1) as usize as *const u8;
                        let info = CMINVOKECOMMANDINFO {
                            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                            fMask: 0,
                            hwnd: invoke_hwnd,
                            lpVerb: PCSTR(verb),
                            lpParameters: PCSTR::null(),
                            lpDirectory: PCSTR::null(),
                            nShow: SW_SHOWNORMAL.0,
                            dwHotKey: 0,
                            hIcon: Default::default(),
                        };
                        let _ = ctx_menu.InvokeCommand(&info);
                        DesktopBgMenuResult::ExecutedNative
                    } else {
                        DesktopBgMenuResult::None
                    };
                    let _ = DestroyMenu(hmenu);
                    return res;
                }
            }
        }

        // Graceful fallback if Shell desktop folder binding is unavailable.
        if let Ok(hmenu) = CreatePopupMenu() {
            prepend_kori_items(hmenu, false);
            let host = create_menu_host_window(hwnd, screen_x, screen_y);
            let track_hwnd = host.unwrap_or(hwnd);
            let _ = SetForegroundWindow(track_hwnd);
            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                screen_x,
                screen_y,
                track_hwnd,
                None,
            );
            if let Some(h) = host {
                let _ = DestroyWindow(h);
            }
            let _ = DestroyMenu(hmenu);
            if cmd.0 > 0 {
                if let Some(kori_res) = map_kori_cmd(cmd.0 as u32) {
                    return kori_res;
                }
            }
        }
    }

    DesktopBgMenuResult::None
}

/// Open the native Windows file picker (multi-select) to collect external files into Kori.
pub fn pick_external_files(hwnd: HWND) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let dialog_owner = if !hwnd.0.is_null() && IsWindowVisible(hwnd).as_bool() {
            hwnd
        } else {
            HWND::default()
        };
        let Ok(dialog): windows::core::Result<IFileOpenDialog> =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
        else {
            return out;
        };
        if let Ok(opts) = dialog.GetOptions() {
            let _ = dialog.SetOptions(
                opts | FOS_ALLOWMULTISELECT
                    | FOS_FILEMUSTEXIST
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR,
            );
        }
        let title = wide_null("选择要收到 Kori 的文件（不移动原文件）");
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        if dialog.Show(dialog_owner).is_ok() {
            if let Ok(items) = dialog.GetResults() {
                if let Ok(count) = items.GetCount() {
                    for i in 0..count {
                        if let Ok(item) = items.GetItemAt(i) {
                            if let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                                if let Ok(s) = pwstr.to_string() {
                                    if !s.trim().is_empty() {
                                        out.push(PathBuf::from(s));
                                    }
                                }
                                CoTaskMemFree(Some(pwstr.0 as _));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Open the native Windows folder picker to collect an external folder into Kori.
pub fn pick_external_folder(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog_owner = if !hwnd.0.is_null() && IsWindowVisible(hwnd).as_bool() {
            hwnd
        } else {
            HWND::default()
        };
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if let Ok(opts) = dialog.GetOptions() {
            let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
        }
        let title = wide_null("选择要收到 Kori 的文件夹（不移动原位置）");
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        dialog.Show(dialog_owner).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = pwstr.to_string().ok().filter(|s| !s.trim().is_empty()).map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as _));
        path
    }
}

#[derive(Debug, Clone)]
pub enum ClipboardPayload {
    Files(Vec<PathBuf>),
    Text(String),
    Empty,
}

/// Read copied Explorer files (`CF_HDROP`) or Unicode text (`CF_UNICODETEXT`) from clipboard.
pub fn read_clipboard_payload(hwnd: HWND) -> ClipboardPayload {
    const CF_UNICODETEXT_FMT: u32 = 13;
    const CF_HDROP_FMT: u32 = 15;
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return ClipboardPayload::Empty;
        }
        let result = if let Ok(hdata) = GetClipboardData(CF_HDROP_FMT) {
            let hdrop = HDROP(hdata.0);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if written > 0 {
                        paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..written as usize])));
                    }
                }
            }
            if paths.is_empty() {
                ClipboardPayload::Empty
            } else {
                ClipboardPayload::Files(paths)
            }
        } else if let Ok(hdata) = GetClipboardData(CF_UNICODETEXT_FMT) {
            let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(hdata.0)) as *const u16;
            let text = if !ptr.is_null() {
                let mut len = 0usize;
                while len < 4096 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(hdata.0));
                String::from_utf16_lossy(slice)
            } else {
                String::new()
            };
            if text.is_empty() {
                ClipboardPayload::Empty
            } else {
                ClipboardPayload::Text(text)
            }
        } else {
            ClipboardPayload::Empty
        };
        let _ = CloseClipboard();
        result
    }
}

/// Copy a UTF-16 string to the Windows clipboard.
pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> bool {
    const CF_UNICODETEXT_FMT: u32 = 13;
    let wide = wide_null(text);
    let byte_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(
            CF_UNICODETEXT_FMT,
            windows::Win32::Foundation::HANDLE(hmem.0),
        )
        .is_ok();
        let _ = CloseClipboard();
        ok
    }
}
