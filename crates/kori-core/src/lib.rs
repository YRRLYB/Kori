pub mod fast_index;
pub mod model;
pub mod rules;
pub mod search;
pub mod state;
pub mod theme;
pub mod vector_search;

pub use fast_index::{
    friendly_parent_path, BenchRow, FastDoc, FastDocInput, FastIndexStats, FastSearchIndex,
    MatchKind, SearchFilter, SearchHit, SearchReport, SourceTier, UsageMemory, UsageRecord,
};
pub use model::{format_size, ColumnKind, DesktopItem, ItemCategory, ItemSection, ItemSource};
pub use rules::{classify_column, organize_columns, DefaultRuleEngine, RuleEngine};
pub use search::{matches_query, pinyin_initials, search_score, search_score_precomputed};
pub use state::{AppState, HotCorner, ThemeMode};
pub use theme::{build_veil_bgra, Rgba, Theme};
pub use vector_search::{
    cosine_sim_i8, dot_norm_i8, embed_document, embed_query, hybrid_search_score,
    hybrid_search_score_precomputed, Vec128, VEC_DIM,
};
