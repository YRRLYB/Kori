use crate::wide_null;
use kori_core::ColumnKind;
use std::path::Path;
use windows::core::{implement, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IShellFolder, SHBindToParent, SHFileOperationW, SHParseDisplayName,
    ShellExecuteW, CMINVOKECOMMANDINFO, CMF_NORMAL, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, InsertMenuW, TrackPopupMenuEx, MF_BYPOSITION,
    MF_POPUP, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuResult {
    None,
    ToggleDesktopVisible,
    TogglePin,
    MoveToColumn(ColumnKind),
    ExecutedNative,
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
    is_desktop_visible: bool,
) -> ContextMenuResult {
    const ID_MOVE_FREQ: u32 = 0x7EF1;
    const ID_MOVE_TOOLS: u32 = 0x7EF2;
    const ID_MOVE_GAMES: u32 = 0x7EF3;
    const ID_MOVE_FILES: u32 = 0x7EF4;
    const ID_CUSTOM_DESKTOP_VIS: u32 = 0x7EFF;
    const ID_CUSTOM_PIN: u32 = 0x7F00;
    const ID_CUSTOM_OPEN: u32 = 0x7F01;
    const ID_CUSTOM_REVEAL: u32 = 0x7F02;

    let build_move_submenu = || -> Option<windows::Win32::UI::WindowsAndMessaging::HMENU> {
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

                        if is_desktop_item {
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

                        let cmd = TrackPopupMenuEx(
                            hmenu,
                            (TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                            screen_x,
                            screen_y,
                            hwnd,
                            None,
                        );

                        let res = match cmd.0 as u32 {
                            ID_CUSTOM_DESKTOP_VIS => ContextMenuResult::ToggleDesktopVisible,
                            ID_CUSTOM_PIN => ContextMenuResult::TogglePin,
                            ID_MOVE_FREQ => ContextMenuResult::MoveToColumn(ColumnKind::Frequent),
                            ID_MOVE_TOOLS => ContextMenuResult::MoveToColumn(ColumnKind::Tools),
                            ID_MOVE_GAMES => ContextMenuResult::MoveToColumn(ColumnKind::Games),
                            ID_MOVE_FILES => ContextMenuResult::MoveToColumn(ColumnKind::Files),
                            x if cmd.0 > 0 && x < 0x7001 => {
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
            if is_desktop_item {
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
