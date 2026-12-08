use crate::model::ItemCategory;
use crate::rules::{DefaultRuleEngine, RuleEngine};
use crate::search::{pinyin_initials, search_score_precomputed};
use crate::vector_search::{
    dot_norm_i8, embed_document, embed_query, hybrid_search_score_precomputed, Vec128,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

const CONCEPT_AXIS_COUNT: usize = 48;
const CONCEPT_THRESHOLD: i8 = 22;
const MAX_SEMANTIC_CANDIDATES: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchFilter {
    All,
    Apps,
    Folders,
    Docs,
    Code,
    Images,
}

impl SearchFilter {
    pub const ALL: [SearchFilter; 6] = [
        SearchFilter::All,
        SearchFilter::Apps,
        SearchFilter::Folders,
        SearchFilter::Docs,
        SearchFilter::Code,
        SearchFilter::Images,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Apps => "应用",
            Self::Folders => "文件夹",
            Self::Docs => "文档",
            Self::Code => "代码",
            Self::Images => "图片",
        }
    }

    #[inline]
    pub fn matches(self, doc: &FastDoc) -> bool {
        match self {
            Self::All => true,
            Self::Apps => doc.category == ItemCategory::App,
            Self::Folders => doc.is_dir,
            Self::Docs => doc.category == ItemCategory::Document,
            Self::Code => doc.is_code,
            Self::Images => doc.category == ItemCategory::Image,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    Prefix,
    Substring,
    Pinyin,
    Fuzzy,
    Semantic,
    FilterOnly,
}

impl MatchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Exact => "精确",
            Self::Prefix => "前缀",
            Self::Substring => "包含",
            Self::Pinyin => "拼音",
            Self::Fuzzy => "模糊",
            Self::Semantic => "语义",
            Self::FilterOnly => "筛选",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTier {
    Desktop,
    StartMenu,
    UserSpace,
    Normal,
    SystemNoise,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageRecord {
    pub open_count: u32,
    pub last_opened_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageMemory {
    pub records: HashMap<String, UsageRecord>,
    pub query_picks: HashMap<String, HashMap<String, u32>>,
}

impl UsageMemory {
    pub fn default_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Kori").join("search_usage.json")
        } else {
            PathBuf::from("kori-search-usage.json")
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

    pub fn record_open(&mut self, query: &str, path_key: &str, now_unix: u64) {
        let key = path_key.to_ascii_lowercase();
        let rec = self.records.entry(key.clone()).or_default();
        rec.open_count = rec.open_count.saturating_add(1);
        rec.last_opened_unix = now_unix;

        let q_norm = query.trim().to_ascii_lowercase();
        if !q_norm.is_empty() {
            let map = self.query_picks.entry(q_norm).or_default();
            let cnt = map.entry(key).or_insert(0);
            *cnt = cnt.saturating_add(1);
        }
    }

    pub fn affinity_boost(&self, query_lower: &str, path_key: &str, now_unix: u64) -> (i32, bool) {
        let mut boost = 0i32;
        let mut learned = false;
        let q_norm = query_lower.trim();

        if !q_norm.is_empty() {
            if let Some(picks) = self.query_picks.get(q_norm) {
                if let Some(&cnt) = picks.get(path_key) {
                    if cnt > 0 {
                        learned = true;
                        boost += 420 + (cnt.min(10) as i32) * 45;
                    }
                }
            }
        }

        if let Some(rec) = self.records.get(path_key) {
            if rec.open_count > 0 {
                learned = true;
                boost += (rec.open_count.min(16) as i32) * 14;
                if now_unix >= rec.last_opened_unix && rec.last_opened_unix > 0 {
                    let age = now_unix - rec.last_opened_unix;
                    if age <= 86_400 {
                        boost += 120;
                    } else if age <= 7 * 86_400 {
                        boost += 70;
                    } else if age <= 30 * 86_400 {
                        boost += 30;
                    }
                }
            }
        }

        (boost, learned)
    }
}

#[derive(Debug, Clone)]
pub struct FastDocInput {
    pub name: String,
    pub ext: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub vec: Option<Vec128>,
}

#[derive(Debug, Clone)]
pub struct FastDoc {
    pub name: String,
    pub name_lower: String,
    pub stem_lower: String,
    pub ext: String,
    pub ext_lower: String,
    pub pinyin: String,
    pub word_initials: String,
    pub path: PathBuf,
    pub path_lower: String,
    pub category: ItemCategory,
    pub source_tier: SourceTier,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub is_dir: bool,
    pub is_code: bool,
    pub is_junk_ext: bool,
    pub is_utility_noise: bool,
    pub ascii_mask: u64,
    pub concept_mask: u64,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub doc_id: usize,
    pub score: i32,
    pub match_kind: MatchKind,
    pub highlight_utf16: Vec<(u32, u32)>,
    pub alt_count: u16,
    pub is_recommended: bool,
    pub reason_tag: &'static str,
}

#[derive(Debug, Clone)]
pub struct SearchReport {
    pub hits: Vec<SearchHit>,
    pub elapsed_us: u64,
    pub total_docs: usize,
    pub candidates_evaluated: usize,
    pub pruned_pct: f32,
    pub used_semantic: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct FastIndexStats {
    pub total_docs: usize,
    pub trigram_keys: usize,
    pub bigram_keys: usize,
    pub cjk_keys: usize,
    pub ext_keys: usize,
    pub build_ms: f64,
}

#[derive(Debug, Clone)]
pub struct BenchRow {
    pub query: String,
    pub v2_us: u64,
    pub v1_us: u64,
    pub v2_hits: usize,
    pub candidates: usize,
    pub pruned_pct: f32,
    pub speedup: f32,
    pub top_name: String,
}

pub struct FastSearchIndex {
    docs: Vec<FastDoc>,
    vectors: Vec<Vec128>,
    ascii_masks: Vec<u64>,
    trigrams: HashMap<u32, Vec<u32>>,
    bigrams: HashMap<u16, Vec<u32>>,
    first_char: [Vec<u32>; 36],
    cjk_chars: HashMap<u32, Vec<u32>>,
    ext_index: HashMap<String, Vec<u32>>,
    concept_axes: [Vec<u32>; CONCEPT_AXIS_COUNT],
    default_top: Vec<u32>,
    stats: FastIndexStats,
}

impl FastSearchIndex {
    pub fn build(inputs: Vec<FastDocInput>) -> Self {
        let t0 = Instant::now();
        let n = inputs.len();
        let engine = DefaultRuleEngine;

        let mut index = Self {
            docs: Vec::with_capacity(n),
            vectors: Vec::with_capacity(n),
            ascii_masks: Vec::with_capacity(n),
            trigrams: HashMap::with_capacity((n * 3).min(240_000)),
            bigrams: HashMap::with_capacity((n * 2).min(96_000)),
            first_char: std::array::from_fn(|_| Vec::new()),
            cjk_chars: HashMap::with_capacity(8192),
            ext_index: HashMap::with_capacity(1024),
            concept_axes: std::array::from_fn(|_| Vec::new()),
            default_top: Vec::new(),
            stats: FastIndexStats {
                total_docs: 0,
                trigram_keys: 0,
                bigram_keys: 0,
                cjk_keys: 0,
                ext_keys: 0,
                build_ms: 0.0,
            },
        };

        let mut ascii_buf = Vec::<u8>::with_capacity(64);
        for inp in inputs {
            index.push_doc_internal(inp, &engine, &mut ascii_buf);
        }

        // Precompute top 200 default items (Desktop/StartMenu apps & useful files)
        let empty_parsed = ParsedQuery::default();
        let mut ranked: Vec<(i64, u32)> = index
            .docs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let intent = intent_score(d, &empty_parsed) as i64 * 1_000_000;
                (intent + d.modified_unix as i64, i as u32)
            })
            .collect();
        if ranked.len() > 200 {
            ranked.select_nth_unstable_by(199, |a, b| b.0.cmp(&a.0));
            ranked.truncate(200);
        }
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        index.default_top = ranked.into_iter().map(|(_, id)| id).collect();

        index.refresh_stats(t0.elapsed().as_secs_f64() * 1000.0);
        index
    }

    /// Incrementally appends a single newly discovered or created entry in O(name_len) time
    /// while preserving sorted posting lists and all index structures.
    pub fn append_doc(&mut self, inp: FastDocInput) -> usize {
        let engine = DefaultRuleEngine;
        let mut ascii_buf = Vec::<u8>::with_capacity(64);
        let doc_id = self.push_doc_internal(inp, &engine, &mut ascii_buf);
        if self.default_top.len() < 200 {
            self.default_top.push(doc_id as u32);
        }
        self.refresh_stats(self.stats.build_ms);
        doc_id
    }

    fn push_doc_internal(
        &mut self,
        inp: FastDocInput,
        engine: &DefaultRuleEngine,
        ascii_buf: &mut Vec<u8>,
    ) -> usize {
        let idx = self.docs.len();
        let id = idx as u32;
        let name_lower = inp.name.to_ascii_lowercase();
        let ext_lower = inp.ext.to_ascii_lowercase();
        let stem_lower = compute_stem_lower(&name_lower, &ext_lower, inp.is_dir);
        let pinyin = pinyin_initials(&inp.name);
        let word_initials = extract_word_initials(&name_lower);
        let path_lower = inp.path.to_string_lossy().to_ascii_lowercase();
        let category = engine.categorize(&inp.ext, inp.is_dir);
        let is_code = !inp.is_dir && is_code_ext(&ext_lower);
        let source_tier = classify_source_tier(&path_lower);
        let is_junk_ext = !inp.is_dir && is_junk_extension(&ext_lower);
        let is_utility_noise = is_utility_noise_name(&name_lower);

        let vec = inp.vec.unwrap_or_else(|| {
            let parent = inp
                .path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("");
            embed_document(&inp.name, &inp.ext, parent, inp.is_dir, "")
        });

        let mut mask =
            ascii_bitmask(&name_lower) | ascii_bitmask(&pinyin) | ascii_bitmask(&word_initials);
        if !ext_lower.is_empty() {
            mask |= ascii_bitmask(&ext_lower);
            push_unique(&mut self.ext_index.entry(ext_lower.clone()).or_default(), id);
        }

        index_first_chars(&name_lower, &mut self.first_char, id);
        index_first_chars(&pinyin, &mut self.first_char, id);
        if word_initials.len() >= 2 {
            index_first_chars(&word_initials, &mut self.first_char, id);
        }

        for s in [name_lower.as_str(), pinyin.as_str(), word_initials.as_str()] {
            if !s.is_empty() {
                index_ascii_ngrams(
                    s,
                    id,
                    ascii_buf,
                    &mut self.bigrams,
                    &mut self.trigrams,
                );
            }
        }

        for ch in inp.name.chars() {
            if is_cjk(ch) {
                push_unique(&mut self.cjk_chars.entry(ch as u32).or_default(), id);
            }
        }

        let mut c_mask = 0u64;
        for (axis, bucket) in self.concept_axes.iter_mut().enumerate() {
            if vec[axis] >= CONCEPT_THRESHOLD {
                c_mask |= 1u64 << axis;
                bucket.push(id);
            }
        }

        self.docs.push(FastDoc {
            name: inp.name,
            name_lower,
            stem_lower,
            ext: inp.ext,
            ext_lower,
            pinyin,
            word_initials,
            path: inp.path,
            path_lower,
            category,
            source_tier,
            size_bytes: inp.size_bytes,
            modified_unix: inp.modified_unix,
            is_dir: inp.is_dir,
            is_code,
            is_junk_ext,
            is_utility_noise,
            ascii_mask: mask,
            concept_mask: c_mask,
        });
        self.vectors.push(vec);
        self.ascii_masks.push(mask);
        idx
    }

    fn refresh_stats(&mut self, build_ms: f64) {
        self.stats = FastIndexStats {
            total_docs: self.docs.len(),
            trigram_keys: self.trigrams.len(),
            bigram_keys: self.bigrams.len(),
            cjk_keys: self.cjk_chars.len(),
            ext_keys: self.ext_index.len(),
            build_ms,
        };
    }

    pub fn stats(&self) -> FastIndexStats {
        self.stats
    }

    pub fn doc(&self, id: usize) -> Option<&FastDoc> {
        self.docs.get(id)
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// Standard smart search entrypoint (with same-name deduplication enabled).
    pub fn search(
        &self,
        query: &str,
        filter: SearchFilter,
        semantic: bool,
        limit: usize,
    ) -> SearchReport {
        self.search_smart(query, filter, semantic, true, None, 0, limit)
    }

    /// Multi-index pruned hybrid search with user-intent scoring, same-name deduplication,
    /// and learned frecency ranking.
    #[allow(clippy::too_many_arguments)]
    pub fn search_smart(
        &self,
        query: &str,
        filter: SearchFilter,
        semantic: bool,
        dedupe: bool,
        usage: Option<&UsageMemory>,
        now_unix: u64,
        limit: usize,
    ) -> SearchReport {
        let t0 = Instant::now();
        let total = self.docs.len();
        if total == 0 || limit == 0 {
            return SearchReport {
                hits: Vec::new(),
                elapsed_us: t0.elapsed().as_micros() as u64,
                total_docs: total,
                candidates_evaluated: 0,
                pruned_pct: 100.0,
                used_semantic: false,
            };
        }

        let parsed = ParsedQuery::parse(query);
        if parsed.is_empty() {
            return self.empty_query_report(filter, usage, now_unix, limit, t0);
        }

        if parsed.terms.is_empty() {
            return self.filter_only_report(&parsed, filter, usage, now_unix, limit, t0);
        }

        let q_joined = parsed.terms.join(" ");
        let mut candidates_evaluated = 0usize;
        let mut used_semantic = false;

        // Phase 1: Intersect inverted posting lists across terms + ext filter
        let mut posting_lists: Vec<&[u32]> = Vec::new();
        let mut missing_posting = false;

        if let Some(first_ext) = parsed.exts.first() {
            if let Some(list) = self.ext_index.get(first_ext) {
                posting_lists.push(list.as_slice());
            } else {
                missing_posting = true;
            }
        }

        if !missing_posting {
            for term in &parsed.terms {
                if !self.collect_term_postings(term, &mut posting_lists) {
                    missing_posting = true;
                    break;
                }
            }
        }

        // (doc_id, score, match_kind, learned_usage)
        let mut hit_map: HashMap<usize, (i32, MatchKind, bool)> = HashMap::new();

        if !missing_posting && !posting_lists.is_empty() {
            posting_lists.sort_unstable_by_key(|l| l.len());
            let cand_ids = intersect_many(&posting_lists);
            candidates_evaluated += cand_ids.len();

            for &doc_u32 in &cand_ids {
                let doc_id = doc_u32 as usize;
                let doc = &self.docs[doc_id];
                if !passes_filters(doc, filter, &parsed) {
                    continue;
                }
                if let Some((sc, kind)) = score_doc_terms(doc, &parsed.terms) {
                    let (u_boost, learned) = usage
                        .map(|u| u.affinity_boost(&q_joined, &doc.path_lower, now_unix))
                        .unwrap_or((0, false));
                    let total_sc = sc + intent_score(doc, &parsed) + u_boost;
                    hit_map.insert(doc_id, (total_sc, kind, learned));
                }
            }
        }

        // Multi-term path fallback (e.g. "kori rs" matching *.rs inside E:\Code\Kori)
        if hit_map.len() < 8 && parsed.terms.len() >= 2 {
            let mut best_list: Option<&[u32]> = None;
            for term in &parsed.terms {
                if let Some(ext_list) = self.ext_index.get(term) {
                    if best_list.map(|b| ext_list.len() < b.len()).unwrap_or(true) {
                        best_list = Some(ext_list.as_slice());
                    }
                }
                let mut t_lists = Vec::new();
                if self.collect_term_postings(term, &mut t_lists) && !t_lists.is_empty() {
                    t_lists.sort_unstable_by_key(|l| l.len());
                    if best_list.map(|b| t_lists[0].len() < b.len()).unwrap_or(true) {
                        best_list = Some(t_lists[0]);
                    }
                }
            }
            if let Some(list) = best_list {
                for &doc_u32 in list.iter().take(6000) {
                    let doc_id = doc_u32 as usize;
                    candidates_evaluated += 1;
                    if hit_map.contains_key(&doc_id) {
                        continue;
                    }
                    let doc = &self.docs[doc_id];
                    if !passes_filters(doc, filter, &parsed) {
                        continue;
                    }
                    if let Some((sc, kind)) = score_doc_terms(doc, &parsed.terms) {
                        let (u_boost, learned) = usage
                            .map(|u| u.affinity_boost(&q_joined, &doc.path_lower, now_unix))
                            .unwrap_or((0, false));
                        let total_sc = sc + intent_score(doc, &parsed) + u_boost;
                        hit_map.insert(doc_id, (total_sc, kind, learned));
                    }
                }
            }
        }

        // Phase 2: Fast 64-bit ASCII bitmask scan for fuzzy scattered initials (e.g. `vsc`)
        if hit_map.len() < 8 && parsed.terms.len() == 1 {
            let t = &parsed.terms[0];
            let has_cjk = t.chars().any(is_cjk);
            let ascii_len = t.bytes().filter(|b| b.is_ascii_alphanumeric()).count();
            if !has_cjk && ascii_len >= 2 {
                let q_mask = ascii_bitmask(t);
                for (doc_id, &mask) in self.ascii_masks.iter().enumerate() {
                    if (mask & q_mask) != q_mask {
                        continue;
                    }
                    candidates_evaluated += 1;
                    if hit_map.contains_key(&doc_id) {
                        continue;
                    }
                    let doc = &self.docs[doc_id];
                    if !passes_filters(doc, filter, &parsed) {
                        continue;
                    }
                    if let Some((sc, kind)) = score_doc_terms(doc, &parsed.terms) {
                        let (u_boost, learned) = usage
                            .map(|u| u.affinity_boost(&q_joined, &doc.path_lower, now_unix))
                            .unwrap_or((0, false));
                        let total_sc = sc + intent_score(doc, &parsed) + u_boost;
                        hit_map.insert(doc_id, (total_sc, kind, learned));
                    }
                }
            }
        }

        // Phase 3: Concept-axis inverted semantic retrieval
        if semantic && hit_map.len() < 8 {
            let q_vec = embed_query(&q_joined);
            let mut active_axes: Vec<(usize, i8)> = (0..CONCEPT_AXIS_COUNT)
                .filter_map(|a| (q_vec[a] >= CONCEPT_THRESHOLD).then_some((a, q_vec[a])))
                .collect();
            active_axes.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            active_axes.truncate(4);

            if !active_axes.is_empty() {
                used_semantic = true;
                let mut seen_sem = HashSet::<u32>::with_capacity(1024);
                for &(axis, _) in &active_axes {
                    for &doc_u32 in &self.concept_axes[axis] {
                        if seen_sem.len() >= MAX_SEMANTIC_CANDIDATES {
                            break;
                        }
                        if !seen_sem.insert(doc_u32) {
                            continue;
                        }
                        let doc_id = doc_u32 as usize;
                        if hit_map.contains_key(&doc_id) {
                            continue;
                        }
                        let doc = &self.docs[doc_id];
                        if !passes_filters(doc, filter, &parsed) {
                            continue;
                        }
                        candidates_evaluated += 1;
                        let sim = dot_norm_i8(&self.vectors[doc_id], &q_vec);
                        if sim >= 0.34 {
                            let (u_boost, learned) = usage
                                .map(|u| u.affinity_boost(&q_joined, &doc.path_lower, now_unix))
                                .unwrap_or((0, false));
                            let sc = (sim * 520.0) as i32 + intent_score(doc, &parsed) + u_boost;
                            hit_map.insert(doc_id, (sc, MatchKind::Semantic, learned));
                        }
                    }
                    if seen_sem.len() >= MAX_SEMANTIC_CANDIDATES {
                        break;
                    }
                }
            }
        }

        let mut scored: Vec<(usize, i32, MatchKind, bool)> = hit_map
            .into_iter()
            .map(|(doc_id, (sc, kind, learned))| (doc_id, sc, kind, learned))
            .collect();

        let cmp_hit = |a: &(usize, i32, MatchKind, bool), b: &(usize, i32, MatchKind, bool)| {
            let da = &self.docs[a.0];
            let db = &self.docs[b.0];
            b.1.cmp(&a.1)
                .then_with(|| db.modified_unix.cmp(&da.modified_unix))
                .then_with(|| da.name.len().cmp(&db.name.len()))
        };

        let pool_cap = if dedupe {
            (limit.saturating_mul(6)).max(360)
        } else {
            limit
        };
        if scored.len() > pool_cap {
            scored.select_nth_unstable_by(pool_cap - 1, cmp_hit);
            scored.truncate(pool_cap);
        }
        scored.sort_unstable_by(cmp_hit);

        let do_dedupe = dedupe && parsed.exts.is_empty();
        let mut hits: Vec<SearchHit> = Vec::with_capacity(limit.min(scored.len()));
        if do_dedupe {
            let mut key_to_hit_idx: HashMap<(String, bool), usize> =
                HashMap::with_capacity(limit.min(scored.len()));
            for (doc_id, score, match_kind, learned) in scored {
                let doc = &self.docs[doc_id];
                let dkey = (doc.stem_lower.clone(), doc.is_dir);
                if let Some(&existing_idx) = key_to_hit_idx.get(&dkey) {
                    hits[existing_idx].alt_count = hits[existing_idx].alt_count.saturating_add(1);
                    continue;
                }
                if hits.len() >= limit {
                    continue;
                }
                let idx_out = hits.len();
                key_to_hit_idx.insert(dkey, idx_out);
                let hl = compute_highlight_utf16(&doc.name, &parsed.terms);
                let reason_tag = if idx_out == 0 {
                    pick_reason_tag(doc, learned, 0)
                } else {
                    ""
                };
                hits.push(SearchHit {
                    doc_id,
                    score,
                    match_kind,
                    highlight_utf16: hl,
                    alt_count: 0,
                    is_recommended: idx_out == 0,
                    reason_tag,
                });
            }
            if let Some(first) = hits.first_mut() {
                if first.alt_count > 0 && first.reason_tag.is_empty() {
                    first.reason_tag = "同源优选";
                }
            }
        } else {
            for (idx_out, (doc_id, score, match_kind, learned)) in
                scored.into_iter().take(limit).enumerate()
            {
                let doc = &self.docs[doc_id];
                let hl = compute_highlight_utf16(&doc.name, &parsed.terms);
                let reason_tag = if idx_out == 0 {
                    pick_reason_tag(doc, learned, 0)
                } else {
                    ""
                };
                hits.push(SearchHit {
                    doc_id,
                    score,
                    match_kind,
                    highlight_utf16: hl,
                    alt_count: 0,
                    is_recommended: idx_out == 0,
                    reason_tag,
                });
            }
        }

        let pruned_pct = if total > 0 {
            ((total.saturating_sub(candidates_evaluated)) as f32 / total as f32) * 100.0
        } else {
            100.0
        };

        SearchReport {
            hits,
            elapsed_us: t0.elapsed().as_micros().max(1) as u64,
            total_docs: total,
            candidates_evaluated,
            pruned_pct: pruned_pct.clamp(0.0, 100.0),
            used_semantic,
        }
    }

    /// V1 brute-force linear baseline across all documents for honest benchmarking & comparison.
    pub fn search_linear_baseline(
        &self,
        query: &str,
        filter: SearchFilter,
        limit: usize,
    ) -> SearchReport {
        let t0 = Instant::now();
        let total = self.docs.len();
        if total == 0 || limit == 0 {
            return SearchReport {
                hits: Vec::new(),
                elapsed_us: t0.elapsed().as_micros() as u64,
                total_docs: total,
                candidates_evaluated: 0,
                pruned_pct: 0.0,
                used_semantic: false,
            };
        }

        let parsed = ParsedQuery::parse(query);
        if parsed.is_empty() {
            return self.empty_query_report(filter, None, 0, limit, t0);
        }

        let joined = parsed.terms.join(" ");
        let q_vec = embed_query(&joined);
        let mut hits_raw: Vec<(usize, i32, MatchKind)> = Vec::new();

        for (doc_id, doc) in self.docs.iter().enumerate() {
            if !passes_filters(doc, filter, &parsed) {
                continue;
            }
            if parsed.terms.is_empty() {
                hits_raw.push((doc_id, 500 + intent_score(doc, &parsed), MatchKind::FilterOnly));
                continue;
            }
            if parsed.terms.len() == 1 {
                if let Some(sc) = hybrid_search_score_precomputed(
                    &doc.name_lower,
                    &doc.ext_lower,
                    &doc.pinyin,
                    &self.vectors[doc_id],
                    &parsed.terms[0],
                    &q_vec,
                ) {
                    let kind = if search_score_precomputed(
                        &doc.name_lower,
                        &doc.ext_lower,
                        &doc.pinyin,
                        &parsed.terms[0],
                    )
                    .is_some()
                    {
                        MatchKind::Substring
                    } else {
                        MatchKind::Semantic
                    };
                    hits_raw.push((doc_id, sc + intent_score(doc, &parsed), kind));
                }
            } else if let Some((sc, kind)) = score_doc_terms(doc, &parsed.terms) {
                hits_raw.push((doc_id, sc + intent_score(doc, &parsed), kind));
            }
        }

        let cmp_hit = |a: &(usize, i32, MatchKind), b: &(usize, i32, MatchKind)| {
            let da = &self.docs[a.0];
            let db = &self.docs[b.0];
            b.1.cmp(&a.1)
                .then_with(|| db.modified_unix.cmp(&da.modified_unix))
                .then_with(|| da.name.len().cmp(&db.name.len()))
        };

        if hits_raw.len() > limit {
            hits_raw.select_nth_unstable_by(limit - 1, cmp_hit);
            hits_raw.truncate(limit);
        }
        hits_raw.sort_unstable_by(cmp_hit);

        let hits = hits_raw
            .into_iter()
            .enumerate()
            .map(|(i, (doc_id, score, match_kind))| SearchHit {
                doc_id,
                score,
                match_kind,
                highlight_utf16: compute_highlight_utf16(&self.docs[doc_id].name, &parsed.terms),
                alt_count: 0,
                is_recommended: i == 0,
                reason_tag: "",
            })
            .collect();

        SearchReport {
            hits,
            elapsed_us: t0.elapsed().as_micros().max(1) as u64,
            total_docs: total,
            candidates_evaluated: total,
            pruned_pct: 0.0,
            used_semantic: !parsed.terms.is_empty(),
        }
    }

    pub fn run_benchmark_suite(&self) -> Vec<BenchRow> {
        const QUERIES: &[&str] = &[
            "edge",
            "chrome",
            "wx",
            "微信",
            "kori",
            "ext:pdf",
            "ext:rs",
            "kori rs",
            "vsc",
            "修图软件",
            "听歌",
            "写代码",
        ];

        QUERIES
            .iter()
            .map(|&q| {
                let r2 = self.search(q, SearchFilter::All, true, 50);
                let r1 = self.search_linear_baseline(q, SearchFilter::All, 50);
                let top_name = r2
                    .hits
                    .first()
                    .and_then(|h| self.docs.get(h.doc_id))
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "—".to_string());
                let speedup = r1.elapsed_us as f32 / r2.elapsed_us.max(1) as f32;
                BenchRow {
                    query: q.to_string(),
                    v2_us: r2.elapsed_us,
                    v1_us: r1.elapsed_us,
                    v2_hits: r2.hits.len(),
                    candidates: r2.candidates_evaluated,
                    pruned_pct: r2.pruned_pct,
                    speedup,
                    top_name,
                }
            })
            .collect()
    }

    fn empty_query_report(
        &self,
        filter: SearchFilter,
        usage: Option<&UsageMemory>,
        now_unix: u64,
        limit: usize,
        t0: Instant,
    ) -> SearchReport {
        let mut raw: Vec<(usize, i32, bool)> = Vec::with_capacity(limit.min(80));
        let mut evaluated = 0usize;
        let mut seen = HashSet::new();

        if let Some(u) = usage {
            for (path_key, rec) in &u.records {
                if rec.open_count == 0 {
                    continue;
                }
                if let Some((doc_id, doc)) = self
                    .docs
                    .iter()
                    .enumerate()
                    .find(|(_, d)| d.path_lower == *path_key)
                {
                    evaluated += 1;
                    if filter.matches(doc) && seen.insert(doc_id) {
                        let (ub, _) = u.affinity_boost("", &doc.path_lower, now_unix);
                        raw.push((doc_id, 900 + ub, true));
                    }
                }
            }
        }

        for &id in &self.default_top {
            evaluated += 1;
            let doc_id = id as usize;
            let doc = &self.docs[doc_id];
            if filter.matches(doc) && seen.insert(doc_id) {
                raw.push((doc_id, 300 + intent_score(doc, &ParsedQuery::default()), false));
                if raw.len() >= limit * 2 {
                    break;
                }
            }
        }
        if raw.len() < limit && filter != SearchFilter::All {
            for (doc_id, doc) in self.docs.iter().enumerate() {
                evaluated += 1;
                if filter.matches(doc) && seen.insert(doc_id) {
                    raw.push((doc_id, 150 + intent_score(doc, &ParsedQuery::default()), false));
                    if raw.len() >= limit {
                        break;
                    }
                }
            }
        }

        raw.sort_unstable_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| self.docs[b.0].modified_unix.cmp(&self.docs[a.0].modified_unix))
        });
        raw.truncate(limit);

        let hits = raw
            .into_iter()
            .enumerate()
            .map(|(i, (doc_id, score, learned))| SearchHit {
                doc_id,
                score,
                match_kind: MatchKind::FilterOnly,
                highlight_utf16: Vec::new(),
                alt_count: 0,
                is_recommended: i == 0 && learned,
                reason_tag: if i == 0 && learned { "常用首选" } else { "" },
            })
            .collect();

        SearchReport {
            hits,
            elapsed_us: t0.elapsed().as_micros().max(1) as u64,
            total_docs: self.docs.len(),
            candidates_evaluated: evaluated,
            pruned_pct: if self.docs.is_empty() {
                100.0
            } else {
                ((self.docs.len().saturating_sub(evaluated)) as f32 / self.docs.len() as f32)
                    * 100.0
            },
            used_semantic: false,
        }
    }

    fn filter_only_report(
        &self,
        parsed: &ParsedQuery,
        filter: SearchFilter,
        usage: Option<&UsageMemory>,
        now_unix: u64,
        limit: usize,
        t0: Instant,
    ) -> SearchReport {
        let total = self.docs.len();
        let mut candidates = 0usize;
        let mut raw: Vec<(usize, i32, bool)> = Vec::new();

        if let Some(first_ext) = parsed.exts.first() {
            if let Some(list) = self.ext_index.get(first_ext) {
                for &id in list {
                    candidates += 1;
                    let doc = &self.docs[id as usize];
                    if passes_filters(doc, filter, parsed) {
                        let (ub, learned) = usage
                            .map(|u| u.affinity_boost("", &doc.path_lower, now_unix))
                            .unwrap_or((0, false));
                        raw.push((id as usize, 500 + intent_score(doc, parsed) + ub, learned));
                    }
                }
            }
        } else {
            for (doc_id, doc) in self.docs.iter().enumerate() {
                candidates += 1;
                if passes_filters(doc, filter, parsed) {
                    let (ub, learned) = usage
                        .map(|u| u.affinity_boost("", &doc.path_lower, now_unix))
                        .unwrap_or((0, false));
                    raw.push((doc_id, 500 + intent_score(doc, parsed) + ub, learned));
                }
            }
        }

        let cmp_hit = |a: &(usize, i32, bool), b: &(usize, i32, bool)| {
            let da = &self.docs[a.0];
            let db = &self.docs[b.0];
            b.1.cmp(&a.1)
                .then_with(|| db.modified_unix.cmp(&da.modified_unix))
                .then_with(|| da.name.len().cmp(&db.name.len()))
        };
        if raw.len() > limit {
            raw.select_nth_unstable_by(limit - 1, cmp_hit);
            raw.truncate(limit);
        }
        raw.sort_unstable_by(cmp_hit);

        let hits = raw
            .into_iter()
            .enumerate()
            .map(|(i, (doc_id, score, learned))| {
                let doc = &self.docs[doc_id];
                SearchHit {
                    doc_id,
                    score,
                    match_kind: MatchKind::FilterOnly,
                    highlight_utf16: Vec::new(),
                    alt_count: 0,
                    is_recommended: i == 0,
                    reason_tag: if i == 0 {
                        pick_reason_tag(doc, learned, 0)
                    } else {
                        ""
                    },
                }
            })
            .collect();

        let pruned_pct = if total > 0 {
            ((total.saturating_sub(candidates)) as f32 / total as f32) * 100.0
        } else {
            100.0
        };

        SearchReport {
            hits,
            elapsed_us: t0.elapsed().as_micros().max(1) as u64,
            total_docs: total,
            candidates_evaluated: candidates,
            pruned_pct: pruned_pct.clamp(0.0, 100.0),
            used_semantic: false,
        }
    }

    fn collect_term_postings<'a>(&'a self, term: &str, out: &mut Vec<&'a [u32]>) -> bool {
        for ch in term.chars() {
            if is_cjk(ch) {
                let Some(list) = self.cjk_chars.get(&(ch as u32)) else {
                    return false;
                };
                out.push(list.as_slice());
            }
        }

        let ascii: Vec<u8> = term
            .bytes()
            .filter(|b| b.is_ascii_alphanumeric())
            .map(|b| b.to_ascii_lowercase())
            .collect();
        if ascii.len() >= 3 {
            let mut tri_lists: Vec<&[u32]> = Vec::new();
            for w in ascii.windows(3) {
                let key = pack_tri(w[0], w[1], w[2]);
                let Some(list) = self.trigrams.get(&key) else {
                    return false;
                };
                tri_lists.push(list.as_slice());
            }
            tri_lists.sort_unstable_by_key(|l| l.len());
            for list in tri_lists.into_iter().take(4) {
                out.push(list);
            }
        } else if ascii.len() == 2 {
            let key = pack_bi(ascii[0], ascii[1]);
            let Some(list) = self.bigrams.get(&key) else {
                return false;
            };
            out.push(list.as_slice());
        } else if ascii.len() == 1 {
            if let Some(idx) = char_bucket_idx(ascii[0]) {
                let list = &self.first_char[idx];
                if list.is_empty() {
                    return false;
                }
                out.push(list.as_slice());
            }
        }

        true
    }
}

#[derive(Default)]
struct ParsedQuery {
    exts: Vec<String>,
    path_terms: Vec<String>,
    inline_filter: Option<SearchFilter>,
    terms: Vec<String>,
}

impl ParsedQuery {
    fn is_empty(&self) -> bool {
        self.exts.is_empty()
            && self.path_terms.is_empty()
            && self.inline_filter.is_none()
            && self.terms.is_empty()
    }

    fn parse(raw: &str) -> Self {
        let mut out = Self::default();
        for tok in raw.split_whitespace() {
            let low = tok.to_ascii_lowercase();
            if let Some(rest) = low.strip_prefix("ext:") {
                let ext = rest.trim_start_matches('.').trim();
                if !ext.is_empty() {
                    out.exts.push(ext.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("*.") {
                let ext = rest.trim();
                if !ext.is_empty() {
                    out.exts.push(ext.to_string());
                }
            } else if low.starts_with('.')
                && low.len() >= 2
                && low[1..].chars().all(|c| c.is_ascii_alphanumeric())
            {
                out.exts.push(low[1..].to_string());
            } else if let Some(rest) = low.strip_prefix("in:") {
                if !rest.is_empty() {
                    out.path_terms.push(rest.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("path:") {
                if !rest.is_empty() {
                    out.path_terms.push(rest.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("app:") {
                out.inline_filter = Some(SearchFilter::Apps);
                if !rest.is_empty() {
                    out.terms.push(rest.to_string());
                }
            } else if let Some(rest) = low
                .strip_prefix("dir:")
                .or_else(|| low.strip_prefix("folder:"))
            {
                out.inline_filter = Some(SearchFilter::Folders);
                if !rest.is_empty() {
                    out.terms.push(rest.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("doc:") {
                out.inline_filter = Some(SearchFilter::Docs);
                if !rest.is_empty() {
                    out.terms.push(rest.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("code:") {
                out.inline_filter = Some(SearchFilter::Code);
                if !rest.is_empty() {
                    out.terms.push(rest.to_string());
                }
            } else if let Some(rest) = low.strip_prefix("img:") {
                out.inline_filter = Some(SearchFilter::Images);
                if !rest.is_empty() {
                    out.terms.push(rest.to_string());
                }
            } else {
                out.terms.push(low);
            }
        }
        out
    }
}

#[inline]
fn passes_filters(doc: &FastDoc, filter: SearchFilter, parsed: &ParsedQuery) -> bool {
    if !filter.matches(doc) {
        return false;
    }
    if let Some(inf) = parsed.inline_filter {
        if !inf.matches(doc) {
            return false;
        }
    }
    if !parsed.exts.is_empty() && !parsed.exts.iter().any(|e| doc.ext_lower == *e) {
        return false;
    }
    for pt in &parsed.path_terms {
        if !doc.path_lower.contains(pt.as_str()) {
            return false;
        }
    }
    true
}

fn intent_score(doc: &FastDoc, parsed: &ParsedQuery) -> i32 {
    let mut score = match doc.source_tier {
        SourceTier::Desktop => 340,
        SourceTier::StartMenu => 290,
        SourceTier::UserSpace => 140,
        SourceTier::Normal => 0,
        SourceTier::SystemNoise => -320,
    };

    let explicit_ext = !doc.ext_lower.is_empty()
        && (parsed.exts.iter().any(|e| e == &doc.ext_lower)
            || parsed.terms.iter().any(|t| t == &doc.ext_lower || t.contains(&format!(".{}", doc.ext_lower))));

    if doc.is_junk_ext && !explicit_ext {
        score -= 480;
    } else if doc.ext_lower == "lnk" || doc.ext_lower == "url" {
        score += 220;
    } else if doc.ext_lower == "exe" {
        score += 130;
    } else if doc.category == ItemCategory::Document || doc.is_code || doc.category == ItemCategory::Image {
        score += 85;
    } else if doc.is_dir && doc.source_tier != SourceTier::SystemNoise {
        score += 45;
    }

    if doc.is_utility_noise {
        let wants_util = parsed.terms.iter().any(|t| {
            t.contains("uninst")
                || t.contains("卸载")
                || t.contains("update")
                || t.contains("更新")
                || t.contains("setup")
                || t.contains("helper")
        });
        if !wants_util {
            score -= 340;
        }
    }

    score
}

fn pick_reason_tag(doc: &FastDoc, learned: bool, alt_count: u16) -> &'static str {
    if learned {
        "常用首选"
    } else if doc.source_tier == SourceTier::Desktop {
        "桌面优选"
    } else if doc.source_tier == SourceTier::StartMenu
        || doc.ext_lower == "lnk"
        || doc.ext_lower == "exe"
    {
        "应用优选"
    } else if alt_count > 0 {
        "同源优选"
    } else {
        "智能推荐"
    }
}

fn score_doc_terms(doc: &FastDoc, terms: &[String]) -> Option<(i32, MatchKind)> {
    let mut total_score = 0i32;
    let mut best_kind = MatchKind::Fuzzy;
    let mut matched_name_or_ext = false;
    let multi = terms.len() >= 2;

    for (idx, term) in terms.iter().enumerate() {
        let (sc, kind, is_name_hit) = if doc.name_lower == *term || doc.stem_lower == *term {
            (1000, MatchKind::Exact, true)
        } else if doc.name_lower.starts_with(term.as_str()) {
            (
                850 - (doc.name_lower.len() as i32).min(200),
                MatchKind::Prefix,
                true,
            )
        } else if !doc.pinyin.is_empty() && doc.pinyin == *term {
            (860, MatchKind::Pinyin, true)
        } else if !doc.word_initials.is_empty() && doc.word_initials == *term && term.len() >= 2 {
            (840, MatchKind::Prefix, true)
        } else if let Some(pos) = doc.name_lower.find(term.as_str()) {
            let word_start =
                pos == 0 || !doc.name_lower.as_bytes()[pos - 1].is_ascii_alphanumeric();
            let base = if word_start { 760 } else { 700 };
            (
                base - (pos as i32 * 4).min(200),
                MatchKind::Substring,
                true,
            )
        } else if !doc.ext_lower.is_empty() && doc.ext_lower == *term {
            (if multi { 800 } else { 640 }, MatchKind::Substring, true)
        } else if !doc.pinyin.is_empty() && doc.pinyin.starts_with(term.as_str()) {
            (720, MatchKind::Pinyin, true)
        } else if !doc.word_initials.is_empty()
            && doc.word_initials.starts_with(term.as_str())
            && term.len() >= 2
        {
            (680, MatchKind::Prefix, true)
        } else if !doc.pinyin.is_empty() && doc.pinyin.contains(term.as_str()) {
            (540, MatchKind::Pinyin, true)
        } else if !multi {
            if let Some(lex) =
                search_score_precomputed(&doc.name_lower, &doc.ext_lower, &doc.pinyin, term)
            {
                let kind = if lex >= 360 {
                    MatchKind::Pinyin
                } else {
                    MatchKind::Fuzzy
                };
                (lex, kind, true)
            } else {
                return None;
            }
        } else if doc.path_lower.contains(&format!("\\{term}\\")) {
            (460, MatchKind::Substring, false)
        } else if doc.path_lower.contains(term.as_str()) {
            (320, MatchKind::Substring, false)
        } else {
            return None;
        };

        if is_name_hit {
            matched_name_or_ext = true;
        }
        total_score += sc;
        if idx == 0 || kind_priority(kind) > kind_priority(best_kind) {
            best_kind = kind;
        }
    }

    if !matched_name_or_ext {
        return None;
    }
    Some((total_score / terms.len().max(1) as i32, best_kind))
}

#[inline]
fn kind_priority(k: MatchKind) -> u8 {
    match k {
        MatchKind::Exact => 6,
        MatchKind::Prefix => 5,
        MatchKind::Substring => 4,
        MatchKind::Pinyin => 3,
        MatchKind::Fuzzy => 2,
        MatchKind::Semantic => 1,
        MatchKind::FilterOnly => 0,
    }
}

pub fn friendly_parent_path(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    let s = parent.to_string_lossy();
    let low = s.to_ascii_lowercase();

    if low.ends_with("\\desktop") {
        return "桌面".to_string();
    }
    if low.contains("\\start menu\\programs") {
        let tail = s
            .split_once("Programs\\")
            .or_else(|| s.split_once("programs\\"))
            .map(|(_, r)| r)
            .unwrap_or("");
        return if tail.is_empty() {
            "开始菜单".to_string()
        } else {
            format!("开始菜单 · {tail}")
        };
    }
    if low.contains("\\start menu") {
        return "开始菜单".to_string();
    }
    if low.ends_with("\\documents") {
        return "我的文档".to_string();
    }
    if low.ends_with("\\downloads") {
        return "下载".to_string();
    }
    if low.ends_with("\\pictures") {
        return "图片".to_string();
    }

    let parts: Vec<&str> = s.split('\\').filter(|p| !p.is_empty()).collect();
    if parts.len() > 4 {
        format!(
            "{}\\{}\\...\\{}\\{}",
            parts[0],
            parts[1],
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        )
    } else {
        s.into_owned()
    }
}

fn compute_stem_lower(name_lower: &str, ext_lower: &str, is_dir: bool) -> String {
    if is_dir || ext_lower.is_empty() {
        return name_lower.to_string();
    }
    let suffix = format!(".{ext_lower}");
    name_lower
        .strip_suffix(&suffix)
        .unwrap_or(name_lower)
        .to_string()
}

fn extract_word_initials(name_lower: &str) -> String {
    let mut out = String::new();
    let mut at_start = true;
    for b in name_lower.bytes() {
        if b.is_ascii_alphanumeric() {
            if at_start {
                out.push(b as char);
                at_start = false;
            }
        } else {
            at_start = true;
        }
    }
    out
}

fn classify_source_tier(path_lower: &str) -> SourceTier {
    if path_lower.contains("\\desktop\\") || path_lower.ends_with("\\desktop") {
        SourceTier::Desktop
    } else if path_lower.contains("\\start menu\\") || path_lower.contains("\\开始菜单\\") {
        SourceTier::StartMenu
    } else if path_lower.contains("\\windows\\")
        || path_lower.contains("\\system32\\")
        || path_lower.contains("\\syswow64\\")
        || path_lower.contains("\\winsxs\\")
        || path_lower.contains("\\appdata\\")
        || path_lower.contains("\\node_modules\\")
        || path_lower.contains("\\.git\\")
        || path_lower.contains("\\target\\")
        || path_lower.contains("\\cache\\")
        || path_lower.contains("\\temp\\")
    {
        SourceTier::SystemNoise
    } else if path_lower.contains("\\documents\\")
        || path_lower.contains("\\downloads\\")
        || path_lower.contains("\\pictures\\")
        || path_lower.contains("\\videos\\")
        || path_lower.contains("\\music\\")
        || path_lower.contains("\\users\\")
        || path_lower.contains("\\code\\")
    {
        SourceTier::UserSpace
    } else {
        SourceTier::Normal
    }
}

#[inline]
fn is_junk_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "dll"
            | "sys"
            | "mui"
            | "cat"
            | "tlb"
            | "ocx"
            | "lib"
            | "pdb"
            | "obj"
            | "o"
            | "rlib"
            | "rmeta"
            | "d"
            | "pyc"
            | "class"
            | "pak"
            | "dat"
            | "bin"
            | "idx"
            | "tmp"
            | "log"
            | "manifest"
            | "mum"
            | "nls"
            | "winmd"
            | "pri"
            | "xbf"
            | "asar"
            | "map"
            | "lock"
            | "node"
            | "so"
            | "a"
    )
}

#[inline]
fn is_utility_noise_name(name_lower: &str) -> bool {
    name_lower.contains("uninstall")
        || name_lower.contains("unins000")
        || name_lower.contains("crashpad")
        || name_lower.contains("updater")
        || name_lower.contains("helper")
        || name_lower.contains("repair")
        || name_lower.contains("卸载")
        || name_lower.contains("更新程序")
}

fn intersect_many(lists: &[&[u32]]) -> Vec<u32> {
    if lists.is_empty() {
        return Vec::new();
    }
    let mut acc = lists[0].to_vec();
    for &next in &lists[1..] {
        if acc.is_empty() {
            break;
        }
        acc = intersect_sorted(&acc, next);
    }
    acc
}

fn intersect_sorted(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if small.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(small.len().min(512));
    if large.len() > small.len().saturating_mul(16) {
        let mut pos = 0usize;
        for &x in small {
            if pos >= large.len() {
                break;
            }
            match large[pos..].binary_search(&x) {
                Ok(rel) => {
                    out.push(x);
                    pos += rel + 1;
                }
                Err(rel) => {
                    pos += rel;
                }
            }
        }
    } else {
        let (mut i, mut j) = (0usize, 0usize);
        while i < small.len() && j < large.len() {
            let va = small[i];
            let vb = large[j];
            if va == vb {
                out.push(va);
                i += 1;
                j += 1;
            } else if va < vb {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out
}

fn compute_highlight_utf16(name: &str, terms: &[String]) -> Vec<(u32, u32)> {
    if terms.is_empty() || name.is_empty() {
        return Vec::new();
    }
    let name_chars: Vec<(char, u32, u32)> = {
        let mut out = Vec::new();
        let mut u16_pos = 0u32;
        for ch in name.chars() {
            let len16 = ch.len_utf16() as u32;
            out.push((ch.to_ascii_lowercase(), u16_pos, len16));
            u16_pos += len16;
        }
        out
    };
    let lower_chars: String = name_chars.iter().map(|&(c, _, _)| c).collect();

    let mut spans: Vec<(u32, u32)> = Vec::new();
    for term in terms {
        if term.is_empty() {
            continue;
        }
        if let Some(byte_pos) = lower_chars.find(term.as_str()) {
            let char_start = lower_chars[..byte_pos].chars().count();
            let char_len = term.chars().count();
            if char_start + char_len <= name_chars.len() && char_len > 0 {
                let start16 = name_chars[char_start].1;
                let end_entry = name_chars[char_start + char_len - 1];
                let len16 = (end_entry.1 + end_entry.2).saturating_sub(start16);
                if len16 > 0 {
                    spans.push((start16, len16));
                    continue;
                }
            }
        }
        let mut cursor = 0usize;
        for tc in term.chars() {
            while cursor < name_chars.len() {
                let (hc, pos16, len16) = name_chars[cursor];
                cursor += 1;
                if hc == tc {
                    spans.push((pos16, len16));
                    break;
                }
            }
        }
    }

    if spans.len() <= 1 {
        return spans;
    }
    spans.sort_unstable_by_key(|s| s.0);
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(spans.len());
    for (s, l) in spans {
        if let Some(last) = merged.last_mut() {
            let last_end = last.0 + last.1;
            if s <= last_end {
                let new_end = last_end.max(s + l);
                last.1 = new_end - last.0;
                continue;
            }
        }
        merged.push((s, l));
    }
    merged
}

#[inline]
fn is_cjk(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch)
}

#[inline]
fn is_code_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "rs" | "py"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "php"
            | "lua"
            | "sh"
            | "ps1"
            | "bat"
            | "cmd"
            | "toml"
            | "yaml"
            | "yml"
            | "json"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "sql"
    )
}

#[inline]
fn char_bucket_idx(b: u8) -> Option<usize> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as usize),
        b'a'..=b'z' => Some((10 + (b - b'a')) as usize),
        b'A'..=b'Z' => Some((10 + (b - b'A')) as usize),
        _ => None,
    }
}

#[inline]
fn ascii_bitmask(s: &str) -> u64 {
    let mut m = 0u64;
    for b in s.bytes() {
        if let Some(idx) = char_bucket_idx(b) {
            m |= 1u64 << idx;
        }
    }
    m
}

#[inline]
fn pack_bi(a: u8, b: u8) -> u16 {
    ((a as u16) << 8) | (b as u16)
}

#[inline]
fn pack_tri(a: u8, b: u8, c: u8) -> u32 {
    ((a as u32) << 16) | ((b as u32) << 8) | (c as u32)
}

#[inline]
fn push_unique(vec: &mut Vec<u32>, id: u32) {
    if vec.last().copied() != Some(id) {
        vec.push(id);
    }
}

fn index_first_chars(s: &str, buckets: &mut [Vec<u32>; 36], id: u32) {
    let mut at_word_start = true;
    for b in s.bytes() {
        if let Some(idx) = char_bucket_idx(b) {
            if at_word_start {
                push_unique(&mut buckets[idx], id);
                at_word_start = false;
            }
        } else {
            at_word_start = true;
        }
    }
}

fn index_ascii_ngrams(
    s: &str,
    id: u32,
    buf: &mut Vec<u8>,
    bigrams: &mut HashMap<u16, Vec<u32>>,
    trigrams: &mut HashMap<u32, Vec<u32>>,
) {
    buf.clear();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() {
            buf.push(b.to_ascii_lowercase());
        }
    }
    if buf.len() >= 2 {
        for w in buf.windows(2) {
            push_unique(bigrams.entry(pack_bi(w[0], w[1])).or_default(), id);
        }
    }
    if buf.len() >= 3 {
        for w in buf.windows(3) {
            push_unique(trigrams.entry(pack_tri(w[0], w[1], w[2])).or_default(), id);
        }
    }
}
