use crate::model::{ColumnKind, DesktopItem, ItemCategory, ItemSection};
use crate::search::search_score;
use std::collections::{HashMap, HashSet};

pub const RECENT_WINDOW_SECS: u64 = 48 * 3600;

pub trait RuleEngine {
    fn categorize(&self, ext: &str, is_dir: bool) -> ItemCategory;
    fn organize(
        &self,
        items: &[DesktopItem],
        filter: ItemCategory,
        query: &str,
        now_unix: u64,
    ) -> Vec<ItemSection>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultRuleEngine;

impl RuleEngine for DefaultRuleEngine {
    fn categorize(&self, ext: &str, is_dir: bool) -> ItemCategory {
        if is_dir {
            return ItemCategory::Folder;
        }
        match ext.to_ascii_lowercase().as_str() {
            "lnk" | "exe" | "url" | "appref-ms" | "bat" | "cmd" => ItemCategory::App,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md"
            | "csv" | "json" | "toml" | "yaml" | "yml" | "rs" | "ts" | "tsx" | "js"
            | "jsx" | "py" | "html" | "css" | "xml" | "ini" | "log" | "rtf" => {
                ItemCategory::Document
            }
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "tif"
            | "tiff" | "avif" | "heic" => ItemCategory::Image,
            "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "bz2" | "msi" | "iso" => {
                ItemCategory::Archive
            }
            _ => ItemCategory::Other,
        }
    }

    fn organize(
        &self,
        items: &[DesktopItem],
        filter: ItemCategory,
        query: &str,
        now_unix: u64,
    ) -> Vec<ItemSection> {
        let trimmed = query.trim();
        if !trimmed.is_empty() {
            let mut scored: Vec<(i32, DesktopItem)> = items
                .iter()
                .filter(|item| matches_filter(item, filter, now_unix))
                .filter_map(|item| {
                    search_score(&item.name, &item.ext, trimmed).map(|s| {
                        let bonus = if item.pinned { 40 } else { 0 };
                        (s + bonus, item.clone())
                    })
                })
                .collect();
            scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.modified_unix.cmp(&a.1.modified_unix))
                    .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
            });
            let results: Vec<DesktopItem> = scored.into_iter().map(|(_, item)| item).collect();
            if results.is_empty() {
                return Vec::new();
            }
            return vec![ItemSection {
                title: "搜索结果",
                items: results,
            }];
        }

        match filter {
            ItemCategory::All => organize_all(items, now_unix),
            ItemCategory::Recent => {
                let mut recent: Vec<DesktopItem> = items
                    .iter()
                    .filter(|item| is_recent(item, now_unix))
                    .cloned()
                    .collect();
                if recent.is_empty() {
                    // Fall back to top 16 most recently modified items if nothing changed in 48h
                    recent = items.to_vec();
                    recent.sort_by(|a, b| b.modified_unix.cmp(&a.modified_unix));
                    recent.truncate(16);
                } else {
                    recent.sort_by(|a, b| b.modified_unix.cmp(&a.modified_unix));
                }
                if recent.is_empty() {
                    Vec::new()
                } else {
                    vec![ItemSection {
                        title: "最近活跃",
                        items: recent,
                    }]
                }
            }
            specific => {
                let mut filtered: Vec<DesktopItem> = items
                    .iter()
                    .filter(|item| item.category == specific)
                    .cloned()
                    .collect();
                sort_files_default(&mut filtered);
                if filtered.is_empty() {
                    Vec::new()
                } else {
                    vec![ItemSection {
                        title: specific.label(),
                        items: filtered,
                    }]
                }
            }
        }
    }
}

fn matches_filter(item: &DesktopItem, filter: ItemCategory, now_unix: u64) -> bool {
    match filter {
        ItemCategory::All => true,
        ItemCategory::Recent => is_recent(item, now_unix),
        specific => item.category == specific,
    }
}

fn is_recent(item: &DesktopItem, now_unix: u64) -> bool {
    item.modified_unix > 0 && now_unix.saturating_sub(item.modified_unix) <= RECENT_WINDOW_SECS
}

fn organize_all(items: &[DesktopItem], now_unix: u64) -> Vec<ItemSection> {
    let mut used = HashSet::<String>::new();
    let mut sections = Vec::new();

    let mut pinned: Vec<DesktopItem> = items.iter().filter(|i| i.pinned).cloned().collect();
    sort_files_default(&mut pinned);
    for item in &pinned {
        used.insert(item.id.clone());
    }
    if !pinned.is_empty() {
        sections.push(ItemSection {
            title: "置顶常用",
            items: pinned,
        });
    }

    let mut recent: Vec<DesktopItem> = items
        .iter()
        .filter(|i| !used.contains(&i.id) && is_recent(i, now_unix))
        .cloned()
        .collect();
    recent.sort_by(|a, b| {
        b.modified_unix
            .cmp(&a.modified_unix)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    for item in &recent {
        used.insert(item.id.clone());
    }
    if !recent.is_empty() {
        sections.push(ItemSection {
            title: "最近活跃",
            items: recent,
        });
    }

    let mut apps: Vec<DesktopItem> = items
        .iter()
        .filter(|i| !used.contains(&i.id) && i.category == ItemCategory::App)
        .cloned()
        .collect();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    for item in &apps {
        used.insert(item.id.clone());
    }
    if !apps.is_empty() {
        sections.push(ItemSection {
            title: "应用程序",
            items: apps,
        });
    }

    let mut files: Vec<DesktopItem> = items
        .iter()
        .filter(|i| !used.contains(&i.id))
        .cloned()
        .collect();
    sort_files_default(&mut files);
    if !files.is_empty() {
        sections.push(ItemSection {
            title: "文件与文件夹",
            items: files,
        });
    }

    sections
}

fn sort_files_default(items: &mut [DesktopItem]) {
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.is_dir.cmp(&a.is_dir))
            .then_with(|| b.modified_unix.cmp(&a.modified_unix))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

pub fn classify_column(item: &DesktopItem) -> ColumnKind {
    if item.is_dir {
        return ColumnKind::Files;
    }
    let ext = item.ext.to_ascii_lowercase();
    if ext == "bat" || ext == "cmd" || item.category != ItemCategory::App {
        return ColumnKind::Files;
    }

    let lower = item.name.to_ascii_lowercase();
    let is_tool_keyword = [
        "vtube",
        "vrcface",
        "studio",
        "github",
        "docs",
        "notion",
        "wiki",
        "cloud",
        "console",
        "dashboard",
        "proxy",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if ext == "url" {
        return if is_tool_keyword {
            ColumnKind::Tools
        } else {
            ColumnKind::Games
        };
    }

    let is_game_keyword = [
        "game",
        "steam",
        "epic",
        "roblox",
        "minecraft",
        "lunar",
        "plain craft",
        "pcl",
        "mumu",
        "osu",
        "genshin",
        "valorant",
        "league",
        "cs2",
        "counter-strike",
        "vrchat",
        "djmax",
        "terraria",
        "使命召唤",
        "我的世界",
        "植物娘",
        "僵尸",
        "雀魂",
        "模拟器",
        "派对",
        "原神",
        "星穹",
        "鸣潮",
        "雷电",
        "wegame",
        "xbox",
        "playnite",
        "hmcl",
        "prism",
        "roblox player",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if is_game_keyword && !lower.contains("studio") {
        ColumnKind::Games
    } else {
        ColumnKind::Tools
    }
}

pub fn organize_columns(
    items: &[DesktopItem],
    overrides: &HashMap<String, ColumnKind>,
    now_unix: u64,
) -> [Vec<DesktopItem>; 4] {
    const SEVEN_DAYS_SECS: u64 = 7 * 86_400;
    let mut cols: [Vec<DesktopItem>; 4] = Default::default();
    let mut placed = HashSet::<String>::new();

    for item in items {
        let key = item.path_key();
        let ov = overrides.get(&key).copied();
        if item.pinned || ov == Some(ColumnKind::Frequent) {
            cols[0].push(item.clone());
            placed.insert(key);
        }
    }

    if cols[0].len() < 12 {
        let mut recent_candidates: Vec<&DesktopItem> = items
            .iter()
            .filter(|i| {
                let key = i.path_key();
                if placed.contains(&key) {
                    return false;
                }
                if let Some(ov) = overrides.get(&key) {
                    if *ov != ColumnKind::Frequent {
                        return false;
                    }
                }
                i.modified_unix > 0 && now_unix.saturating_sub(i.modified_unix) <= SEVEN_DAYS_SECS
            })
            .collect();
        if recent_candidates.is_empty() {
            recent_candidates = items
                .iter()
                .filter(|i| {
                    let key = i.path_key();
                    !placed.contains(&key)
                        && overrides
                            .get(&key)
                            .map(|&ov| ov == ColumnKind::Frequent)
                            .unwrap_or(true)
                })
                .collect();
        }
        recent_candidates.sort_by(|a, b| {
            b.modified_unix
                .cmp(&a.modified_unix)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        for cand in recent_candidates {
            if cols[0].len() >= 10 {
                break;
            }
            placed.insert(cand.path_key());
            cols[0].push(cand.clone());
        }
    }

    for item in items {
        let key = item.path_key();
        if placed.contains(&key) {
            continue;
        }
        let target = overrides
            .get(&key)
            .copied()
            .unwrap_or_else(|| classify_column(item));
        cols[target.index()].push(item.clone());
    }

    cols[0].sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.modified_unix.cmp(&a.modified_unix))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    cols[1].sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    cols[2].sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    sort_files_default(&mut cols[3]);

    cols
}
