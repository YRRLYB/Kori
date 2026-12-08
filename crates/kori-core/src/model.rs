use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemCategory {
    All,
    Recent,
    App,
    Document,
    Image,
    Archive,
    Folder,
    Other,
}

impl ItemCategory {
    pub const FILTER_TABS: [ItemCategory; 6] = [
        ItemCategory::All,
        ItemCategory::Recent,
        ItemCategory::App,
        ItemCategory::Document,
        ItemCategory::Image,
        ItemCategory::Folder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ItemCategory::All => "全部",
            ItemCategory::Recent => "最近",
            ItemCategory::App => "应用",
            ItemCategory::Document => "文档",
            ItemCategory::Image => "图片",
            ItemCategory::Archive => "压缩包",
            ItemCategory::Folder => "文件夹",
            ItemCategory::Other => "其他",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            ItemCategory::All => "全部",
            ItemCategory::Recent => "最近",
            ItemCategory::App => "APP",
            ItemCategory::Document => "DOC",
            ItemCategory::Image => "IMG",
            ItemCategory::Archive => "ZIP",
            ItemCategory::Folder => "DIR",
            ItemCategory::Other => "FILE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopItem {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub ext: String,
    pub category: ItemCategory,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub is_dir: bool,
    pub is_public: bool,
    pub pinned: bool,
}

impl DesktopItem {
    pub fn path_key(&self) -> String {
        self.path.to_string_lossy().to_ascii_lowercase()
    }

    pub fn format_meta(&self, now_unix: u64) -> String {
        let time = format_relative_time(self.modified_unix, now_unix);
        if self.is_dir {
            format!("文件夹 · {time}")
        } else if self.category == ItemCategory::App {
            if self.is_public {
                format!("公共应用 · {time}")
            } else {
                format!("应用 · {time}")
            }
        } else {
            let size = format_size(self.size_bytes);
            if self.ext.is_empty() {
                format!("{size} · {time}")
            } else {
                format!("{} · {size} · {time}", self.ext.to_ascii_uppercase())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColumnKind {
    Frequent,
    Tools,
    Games,
    Files,
}

impl ColumnKind {
    pub const ALL: [ColumnKind; 4] = [
        ColumnKind::Frequent,
        ColumnKind::Tools,
        ColumnKind::Games,
        ColumnKind::Files,
    ];

    pub const fn index(self) -> usize {
        match self {
            ColumnKind::Frequent => 0,
            ColumnKind::Tools => 1,
            ColumnKind::Games => 2,
            ColumnKind::Files => 3,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            ColumnKind::Frequent => "常用 & 近期",
            ColumnKind::Tools => "开发与工具",
            ColumnKind::Games => "游戏与娱乐",
            ColumnKind::Files => "文件与文件夹",
        }
    }

    pub fn short_ext_tag(item: &DesktopItem) -> Option<String> {
        if item.is_dir {
            return Some("DIR".to_string());
        }
        let ext = item.ext.trim();
        if ext.is_empty()
            || ext.eq_ignore_ascii_case("lnk")
            || ext.eq_ignore_ascii_case("url")
            || ext.eq_ignore_ascii_case("appref-ms")
        {
            return None;
        }
        let upper = ext.to_ascii_uppercase();
        Some(upper.chars().take(4).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemSection {
    pub title: &'static str,
    pub items: Vec<DesktopItem>,
}

pub trait ItemSource {
    fn source_name(&self) -> &'static str;
    fn collect_items(&self) -> Result<Vec<DesktopItem>, String>;
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.0} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

pub fn format_relative_time(modified_unix: u64, now_unix: u64) -> String {
    if modified_unix == 0 || now_unix < modified_unix {
        return "刚刚".to_string();
    }
    let diff = now_unix - modified_unix;
    if diff < 60 {
        "刚刚".to_string()
    } else if diff < 3600 {
        format!("{} 分钟前", diff / 60)
    } else if diff < 86_400 {
        format!("{} 小时前", diff / 3600)
    } else if diff < 86_400 * 7 {
        format!("{} 天前", diff / 86_400)
    } else if diff < 86_400 * 30 {
        format!("{} 周前", diff / (86_400 * 7))
    } else {
        format!("{} 月前", (diff / (86_400 * 30)).max(1))
    }
}
