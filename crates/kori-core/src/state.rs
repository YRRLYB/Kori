use crate::model::ColumnKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::Auto
    }
}

impl ThemeMode {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自适应壁纸",
            Self::Light => "冰瓷浅色",
            Self::Dark => "寒夜深色",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotCorner {
    TopLeft,
    TopRight,
    Off,
}

impl Default for HotCorner {
    fn default() -> Self {
        Self::TopLeft
    }
}

impl HotCorner {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::TopLeft => 0,
            Self::TopRight => 1,
            Self::Off => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::TopLeft,
            1 => Self::TopRight,
            _ => Self::Off,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutOrderSnapshot {
    pub column_overrides: HashMap<String, ColumnKind>,
    pub custom_order: Vec<String>,
    pub hero_paths: Vec<String>,
    pub stage_origin: Option<(i32, i32)>,
    pub stage_positions: HashMap<String, (i32, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub pinned_paths: Vec<String>,
    pub desktop_visible_paths: Vec<String>,
    pub theme_mode: ThemeMode,
    pub hot_corner: HotCorner,
    pub clean_desktop: bool,
    pub list_view: bool,
    #[serde(default = "default_true")]
    pub auto_minimize_others: bool,
    #[serde(default = "default_true")]
    pub autostart_enforced: bool,
    #[serde(default = "default_true")]
    pub explorer_menu_enabled: bool,
    pub column_overrides: HashMap<String, ColumnKind>,
    #[serde(default)]
    pub custom_order: Vec<String>,
    #[serde(default)]
    pub hero_paths: Vec<String>,
    #[serde(default)]
    pub stage_origin: Option<(i32, i32)>,
    #[serde(default)]
    pub stage_positions: HashMap<String, (i32, i32)>,
    #[serde(default)]
    pub extra_paths: Vec<String>,
    #[serde(default)]
    pub reset_backup: Option<LayoutOrderSnapshot>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            pinned_paths: Vec::new(),
            desktop_visible_paths: Vec::new(),
            theme_mode: ThemeMode::Auto,
            hot_corner: HotCorner::TopLeft,
            clean_desktop: true,
            list_view: false,
            auto_minimize_others: true,
            autostart_enforced: true,
            explorer_menu_enabled: true,
            column_overrides: HashMap::new(),
            custom_order: Vec::new(),
            hero_paths: Vec::new(),
            stage_origin: None,
            stage_positions: HashMap::new(),
            extra_paths: Vec::new(),
            reset_backup: None,
        }
    }
}

impl AppState {
    pub fn default_config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Kori").join("state.json")
        } else {
            PathBuf::from("kori-state.json")
        }
    }

    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, body).map_err(|e| e.to_string())
    }

    pub fn pinned_set(&self) -> HashSet<String> {
        self.pinned_paths
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .collect()
    }

    pub fn desktop_visible_set(&self) -> HashSet<String> {
        self.desktop_visible_paths
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .collect()
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.pinned_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&key))
    }

    pub fn toggle_pin(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_string();
        if let Some(pos) = self
            .pinned_paths
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&key))
        {
            self.pinned_paths.remove(pos);
            false
        } else {
            self.pinned_paths.push(key);
            true
        }
    }

    pub fn is_desktop_visible(&self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.desktop_visible_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&key))
    }

    pub fn toggle_desktop_visible(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_string();
        if let Some(pos) = self
            .desktop_visible_paths
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&key))
        {
            self.desktop_visible_paths.remove(pos);
            self.stage_positions.remove(&key.to_ascii_lowercase());
            false
        } else {
            self.desktop_visible_paths.push(key);
            true
        }
    }

    pub fn set_column_override(&mut self, path: &Path, col: ColumnKind) {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.column_overrides.insert(key, col);
    }

    pub fn column_override(&self, key: &str) -> Option<ColumnKind> {
        self.column_overrides.get(&key.to_ascii_lowercase()).copied()
    }

    pub fn custom_order_index(&self, key: &str) -> Option<usize> {
        self.custom_order
            .iter()
            .position(|k| k.eq_ignore_ascii_case(key))
    }

    pub fn is_hero_pinned(&self, key: &str) -> bool {
        self.hero_paths
            .iter()
            .any(|k| k.eq_ignore_ascii_case(key))
    }

    pub fn set_hero_pinned(&mut self, path: &Path, in_hero: bool) {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.hero_paths.retain(|k| !k.eq_ignore_ascii_case(&key));
        if in_hero {
            self.hero_paths.push(key);
        }
    }

    pub fn has_custom_order(&self) -> bool {
        !self.custom_order.is_empty()
            || !self.hero_paths.is_empty()
            || !self.column_overrides.is_empty()
            || self.stage_origin.is_some()
            || !self.stage_positions.is_empty()
    }

    pub fn has_reset_backup(&self) -> bool {
        self.reset_backup.is_some()
    }

    pub fn reset_custom_order(&mut self) {
        if self.has_custom_order() {
            self.reset_backup = Some(LayoutOrderSnapshot {
                column_overrides: self.column_overrides.clone(),
                custom_order: self.custom_order.clone(),
                hero_paths: self.hero_paths.clone(),
                stage_origin: self.stage_origin,
                stage_positions: self.stage_positions.clone(),
            });
        }
        self.custom_order.clear();
        self.hero_paths.clear();
        self.column_overrides.clear();
        self.stage_origin = None;
        self.stage_positions.clear();
    }

    pub fn undo_reset_custom_order(&mut self) -> bool {
        let Some(snap) = self.reset_backup.take() else {
            return false;
        };
        self.column_overrides = snap.column_overrides;
        self.custom_order = snap.custom_order;
        self.hero_paths = snap.hero_paths;
        self.stage_origin = snap.stage_origin;
        self.stage_positions = snap.stage_positions;
        true
    }

    pub fn extra_path_set(&self) -> HashSet<String> {
        self.extra_paths
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .collect()
    }

    pub fn is_extra_path(&self, path_key: &str) -> bool {
        self.extra_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(path_key))
    }

    pub fn add_extra_path(&mut self, path: &Path) -> bool {
        let raw = path.to_string_lossy().to_string();
        if raw.trim().is_empty() {
            return false;
        }
        if self.extra_paths.iter().any(|p| p.eq_ignore_ascii_case(&raw)) {
            return false;
        }
        self.extra_paths.push(raw);
        true
    }

    pub fn remove_extra_path(&mut self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_ascii_lowercase();
        let before = self.extra_paths.len();
        self.extra_paths.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.extra_paths.len() != before
    }

    pub fn remove_path(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_ascii_lowercase();
        self.pinned_paths.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.desktop_visible_paths
            .retain(|p| !p.eq_ignore_ascii_case(&key));
        self.custom_order.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.hero_paths.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.extra_paths.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.column_overrides.remove(&key);
        self.stage_positions.remove(&key);
    }
}
