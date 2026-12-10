use crate::{wide_null, WM_APP_SEARCH_READY};
use kori_core::{
    embed_document, embed_query, friendly_parent_path, hybrid_search_score_precomputed,
    pinyin_initials, DefaultRuleEngine, DesktopItem, FastDocInput, FastSearchIndex, RuleEngine,
    SearchFilter, UsageMemory, Vec128, VEC_DIM,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, ReadDirectoryChangesW, FILE_ACTION_ADDED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::CancelIoEx;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const MAX_INDEXED_ENTRIES: usize = 150_000;
const DRIVE_FIXED: u32 = 3;
const CACHE_MAGIC: &[u8; 4] = b"KVEC";
const CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub(crate) struct IndexedEntry {
    pub name: String,
    pub name_lower: String,
    pub ext: String,
    pub ext_lower: String,
    pub pinyin: String,
    pub path: PathBuf,
    pub path_key: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

#[derive(Default)]
struct VectorStore {
    entries: Vec<IndexedEntry>,
    vectors: Vec<Vec128>,
}

struct FastStore {
    fast: FastSearchIndex,
    active_ids: HashMap<String, usize>,
    removed_keys: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct PcSearchHit {
    pub item: DesktopItem,
    pub score: i32,
    pub recommended_tag: &'static str,
    pub alt_count: u16,
    pub sub_hint: String,
    pub is_best: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PcSearchOutput {
    pub hits: Vec<PcSearchHit>,
    pub elapsed_us: u64,
    pub pruned_pct: u8,
    pub total_docs: usize,
    pub scanned_docs: usize,
}

type ReuseMap = HashMap<String, (u64, u64, Vec128)>;

struct AsyncSearchReq {
    target_hwnd: isize,
    gen: usize,
    query: String,
    filter: SearchFilter,
    exclude_keys: HashSet<String>,
    usage: UsageMemory,
    now_unix: u64,
    limit: usize,
}

#[derive(Default)]
struct SearchWorkerState {
    pending: Option<AsyncSearchReq>,
    latest_gen: usize,
    latest_result: Option<(usize, String, PcSearchOutput)>,
}

pub struct PcSearchIndex {
    store: Arc<RwLock<VectorStore>>,
    fast_store: Arc<RwLock<Option<FastStore>>>,
    pending_upserts: Arc<Mutex<Vec<PathBuf>>>,
    stop: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    rebuilding: Arc<AtomicBool>,
    watch_handles: Arc<Mutex<Vec<isize>>>,
    search_worker: Arc<(Mutex<SearchWorkerState>, Condvar)>,
}

impl PcSearchIndex {
    pub fn start() -> Self {
        let store = Arc::new(RwLock::new(VectorStore {
            entries: Vec::with_capacity(1024),
            vectors: Vec::with_capacity(1024),
        }));
        let fast_store = Arc::new(RwLock::new(None));
        let pending_upserts = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let rebuilding = Arc::new(AtomicBool::new(false));
        let watch_handles = Arc::new(Mutex::new(Vec::new()));
        let search_worker = Arc::new((Mutex::new(SearchWorkerState::default()), Condvar::new()));

        let s_clone = store.clone();
        let f_clone = fast_store.clone();
        let p_clone = pending_upserts.clone();
        let stop_clone = stop.clone();
        let ready_clone = ready.clone();
        let reb_clone = rebuilding.clone();

        std::thread::Builder::new()
            .name("kori-pc-vector-indexer".into())
            .spawn(move || {
                build_index(&s_clone, &f_clone, &p_clone, &stop_clone, &ready_clone, false);
                reb_clone.store(false, Ordering::Relaxed);
            })
            .ok();

        start_drive_watchers(&store, &fast_store, &pending_upserts, &stop, &watch_handles);
        start_async_search_worker(
            store.clone(),
            fast_store.clone(),
            stop.clone(),
            search_worker.clone(),
        );

        Self {
            store,
            fast_store,
            pending_upserts,
            stop,
            ready,
            rebuilding,
            watch_handles,
            search_worker,
        }
    }

    /// Queue a non-blocking full-PC search on the dedicated background worker thread.
    /// Rapid keystrokes are automatically debounced (28 ms) and stale generations skipped.
    /// When ready, posts `WM_APP_SEARCH_READY` with `WPARAM(gen)` to `target_hwnd` (if non-zero).
    #[allow(clippy::too_many_arguments)]
    pub fn request_search_async(
        &self,
        target_hwnd: isize,
        gen: usize,
        query: String,
        filter: SearchFilter,
        exclude_keys: HashSet<String>,
        usage: UsageMemory,
        now_unix: u64,
        limit: usize,
    ) {
        let (lock, cvar) = &*self.search_worker;
        if let Ok(mut st) = lock.lock() {
            st.latest_gen = gen;
            st.pending = Some(AsyncSearchReq {
                target_hwnd,
                gen,
                query,
                filter,
                exclude_keys,
                usage,
                now_unix,
                limit,
            });
            cvar.notify_one();
        }
    }

    /// Retrieve the completed async search output if its generation matches `gen`.
    pub fn take_async_result(&self, gen: usize) -> Option<(String, PcSearchOutput)> {
        let (lock, _) = &*self.search_worker;
        let mut st = lock.lock().ok()?;
        let matches = st
            .latest_result
            .as_ref()
            .map(|(g, _, _)| *g == gen)
            .unwrap_or(false);
        if matches {
            st.latest_result.take().map(|(_, q, out)| (q, out))
        } else {
            None
        }
    }

    pub fn indexed_count(&self) -> usize {
        if let Ok(guard) = self.fast_store.read() {
            if let Some(fs) = guard.as_ref() {
                return fs.active_ids.len();
            }
        }
        self.store.read().map(|v| v.entries.len()).unwrap_or(0)
    }

    pub fn is_scan_done(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    pub fn sweep_roots_async(&self) {
        let f_clone = self.fast_store.clone();
        let p_clone = self.pending_upserts.clone();
        let stop_clone = self.stop.clone();
        std::thread::Builder::new()
            .name("kori-pc-root-sweep".into())
            .spawn(move || {
                sweep_drive_roots(&f_clone, &p_clone, &stop_clone);
            })
            .ok();
    }

    pub fn trigger_rebuild(&self) {
        if self
            .rebuilding
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.ready.store(false, Ordering::Relaxed);
        let s_clone = self.store.clone();
        let f_clone = self.fast_store.clone();
        let p_clone = self.pending_upserts.clone();
        let stop_clone = self.stop.clone();
        let ready_clone = self.ready.clone();
        let reb_clone = self.rebuilding.clone();
        std::thread::Builder::new()
            .name("kori-pc-vector-rebuild".into())
            .spawn(move || {
                build_index(&s_clone, &f_clone, &p_clone, &stop_clone, &ready_clone, true);
                reb_clone.store(false, Ordering::Relaxed);
            })
            .ok();
    }

    pub fn remove_path(&self, path_key: &str) {
        remove_path_from_stores(&self.store, &self.fast_store, path_key);
    }

    pub fn cache_path() -> PathBuf {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            PathBuf::from(local).join("Kori").join("vector_index.kvec")
        } else if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Kori").join("vector_index.kvec")
        } else {
            PathBuf::from("vector_index.kvec")
        }
    }

    /// Performs Search V2 multi-index pruned search with intent recommendations,
    /// same-name deduplication, and frecency ranking.
    pub fn search_smart(
        &self,
        query: &str,
        filter: SearchFilter,
        exclude_keys: &HashSet<String>,
        usage: Option<&UsageMemory>,
        now_unix: u64,
        limit: usize,
    ) -> PcSearchOutput {
        search_smart_inner(
            &self.store,
            &self.fast_store,
            query,
            filter,
            exclude_keys,
            usage,
            now_unix,
            limit,
        )
    }

    /// Performs real-time hybrid lexical + 128-dim pre-computed cosine vector search.
    pub fn search(
        &self,
        query: &str,
        exclude_keys: &HashSet<String>,
        limit: usize,
    ) -> Vec<DesktopItem> {
        search_vector_store(&self.store, query, exclude_keys, limit)
    }
}

impl Drop for PcSearchIndex {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let (_, cvar) = &*self.search_worker;
        cvar.notify_all();
        if let Ok(mut handles) = self.watch_handles.lock() {
            for h in handles.drain(..) {
                if h != 0 {
                    unsafe {
                        let _ = CancelIoEx(HANDLE(h as _), None);
                    }
                }
            }
        }
    }
}

fn start_async_search_worker(
    store: Arc<RwLock<VectorStore>>,
    fast_store: Arc<RwLock<Option<FastStore>>>,
    stop: Arc<AtomicBool>,
    worker: Arc<(Mutex<SearchWorkerState>, Condvar)>,
) {
    std::thread::Builder::new()
        .name("kori-pc-search-worker".into())
        .spawn(move || {
            let (lock, cvar) = &*worker;
            loop {
                let req = {
                    let Ok(mut st) = lock.lock() else {
                        return;
                    };
                    while st.pending.is_none() && !stop.load(Ordering::Relaxed) {
                        let Ok(next) = cvar.wait(st) else {
                            return;
                        };
                        st = next;
                    }
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    // Short 28 ms debounce so rapid typing coalesces cleanly into one search.
                    let (mut st, _) = match cvar.wait_timeout(st, Duration::from_millis(28)) {
                        Ok(pair) => pair,
                        Err(_) => return,
                    };
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    st.pending.take()
                };

                let Some(req) = req else {
                    continue;
                };

                // Skip immediately if a newer generation already superseded this request.
                if let Ok(st) = lock.lock() {
                    if st.latest_gen != req.gen {
                        continue;
                    }
                }

                let output = search_smart_inner(
                    &store,
                    &fast_store,
                    &req.query,
                    req.filter,
                    &req.exclude_keys,
                    Some(&req.usage),
                    req.now_unix,
                    req.limit,
                );

                let should_notify = {
                    let Ok(mut st) = lock.lock() else {
                        return;
                    };
                    if st.latest_gen == req.gen {
                        st.latest_result = Some((req.gen, req.query.clone(), output));
                        true
                    } else {
                        false
                    }
                };

                if should_notify && req.target_hwnd != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(req.target_hwnd as _),
                            WM_APP_SEARCH_READY,
                            WPARAM(req.gen),
                            LPARAM(0),
                        );
                    }
                }
            }
        })
        .ok();
}

#[allow(clippy::too_many_arguments)]
fn search_smart_inner(
    store: &Arc<RwLock<VectorStore>>,
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    query: &str,
    filter: SearchFilter,
    exclude_keys: &HashSet<String>,
    usage: Option<&UsageMemory>,
    now_unix: u64,
    limit: usize,
) -> PcSearchOutput {
    let q = query.trim();
    if q.is_empty() || limit == 0 {
        return PcSearchOutput::default();
    }
    if let Ok(guard) = fast_store.read() {
        if let Some(fs) = guard.as_ref() {
            let engine = DefaultRuleEngine;
            let request_limit = (limit + exclude_keys.len().min(32) + 16).min(96);
            // Skip 128-dim semantic vector scoring on single ASCII characters to keep typing instant.
            let use_semantic = !(q.chars().count() == 1 && q.is_ascii());
            let report = fs.fast.search_smart(
                q,
                filter,
                use_semantic,
                true,
                usage,
                now_unix,
                request_limit,
            );
            let mut hits = Vec::with_capacity(limit);
            for h in report.hits {
                let Some(doc) = fs.fast.doc(h.doc_id) else {
                    continue;
                };
                let key_lower = doc.path_lower.clone();
                if fs.active_ids.get(&key_lower).copied() != Some(h.doc_id)
                    || fs.removed_keys.contains(&key_lower)
                    || exclude_keys.contains(&key_lower)
                {
                    continue;
                }
                let item = DesktopItem {
                    id: key_lower,
                    name: doc.name.clone(),
                    path: doc.path.clone(),
                    ext: doc.ext.clone(),
                    category: engine.categorize(&doc.ext, doc.is_dir),
                    size_bytes: doc.size_bytes,
                    modified_unix: doc.modified_unix,
                    is_dir: doc.is_dir,
                    is_public: false,
                    pinned: false,
                };
                hits.push(PcSearchHit {
                    item,
                    score: h.score,
                    recommended_tag: h.reason_tag,
                    alt_count: h.alt_count,
                    sub_hint: friendly_parent_path(&doc.path),
                    is_best: h.is_recommended,
                });
                if hits.len() >= limit {
                    break;
                }
            }
            return PcSearchOutput {
                hits,
                elapsed_us: report.elapsed_us,
                pruned_pct: report.pruned_pct.round().clamp(0.0, 100.0) as u8,
                total_docs: report.total_docs,
                scanned_docs: report.candidates_evaluated,
            };
        }
    }

    // Cold-start fallback while initial crawl is still populating VectorStore.
    let t0 = std::time::Instant::now();
    let fallback_items = search_vector_store(store, q, exclude_keys, limit);
    let hits = fallback_items
        .into_iter()
        .enumerate()
        .map(|(i, item)| PcSearchHit {
            sub_hint: friendly_parent_path(&item.path),
            score: 1000_i32.saturating_sub(i as i32 * 40),
            recommended_tag: if i == 0 { "最佳匹配" } else { "" },
            alt_count: 0,
            is_best: i == 0,
            item,
        })
        .collect();
    let total = store.read().map(|v| v.entries.len()).unwrap_or(0);
    PcSearchOutput {
        hits,
        elapsed_us: t0.elapsed().as_micros() as u64,
        pruned_pct: 0,
        total_docs: total,
        scanned_docs: total,
    }
}

fn search_vector_store(
    store: &Arc<RwLock<VectorStore>>,
    query: &str,
    exclude_keys: &HashSet<String>,
    limit: usize,
) -> Vec<DesktopItem> {
    let q = query.trim();
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    let Ok(guard) = store.read() else {
        return Vec::new();
    };

    let q_vec = embed_query(q);
    let q_lower = q.to_ascii_lowercase();
    let engine = DefaultRuleEngine;
    let len = guard.entries.len().min(guard.vectors.len());
    let mut hits: Vec<(i32, usize)> = Vec::new();

    for idx in 0..len {
        let entry = &guard.entries[idx];
        if exclude_keys.contains(&entry.path_key) {
            continue;
        }
        if let Some(mut score) = hybrid_search_score_precomputed(
            &entry.name_lower,
            &entry.ext_lower,
            &entry.pinyin,
            &guard.vectors[idx],
            &q_lower,
            &q_vec,
        ) {
            if entry.ext.eq_ignore_ascii_case("lnk") {
                score += 65;
            } else if entry.ext.eq_ignore_ascii_case("exe") {
                score += 35;
            }
            if !entry.is_dir {
                score += 10;
            }
            hits.push((score, idx));
        }
    }

    let cmp_hit = |a: &(i32, usize), b: &(i32, usize)| {
        let ea = &guard.entries[a.1];
        let eb = &guard.entries[b.1];
        b.0.cmp(&a.0)
            .then_with(|| eb.modified_unix.cmp(&ea.modified_unix))
            .then_with(|| ea.name.len().cmp(&eb.name.len()))
    };

    if hits.len() > limit {
        hits.select_nth_unstable_by(limit - 1, cmp_hit);
        hits.truncate(limit);
    }
    hits.sort_unstable_by(cmp_hit);

    hits.into_iter()
        .map(|(_, idx)| {
            let e = &guard.entries[idx];
            DesktopItem {
                id: e.path_key.clone(),
                name: e.name.clone(),
                path: e.path.clone(),
                ext: e.ext.clone(),
                category: engine.categorize(&e.ext, e.is_dir),
                size_bytes: e.size_bytes,
                modified_unix: e.modified_unix,
                is_dir: e.is_dir,
                is_public: false,
                pinned: false,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub struct FastLoadMeta {
    pub cache_load_ms: f64,
    pub index_build_ms: f64,
    pub desktop_count: usize,
    pub pc_count: usize,
    pub from_cache: bool,
}

/// Loads live Desktop items plus the precomputed PC vector cache (or a fast fallback crawl)
/// into a `FastSearchIndex` while preserving existing 128-dim embeddings.
pub fn load_fast_search_index() -> (FastSearchIndex, FastLoadMeta) {
    let t_load = std::time::Instant::now();
    let desktop_items = crate::desktop::scan_desktop(&HashSet::new());
    let desktop_count = desktop_items.len();

    let mut seen: HashSet<String> = HashSet::with_capacity(desktop_count + 4096);
    let mut inputs: Vec<FastDocInput> = Vec::with_capacity(desktop_count + 4096);

    for it in desktop_items {
        let key = it.path_key();
        if seen.insert(key) {
            inputs.push(FastDocInput {
                name: it.name,
                ext: it.ext,
                path: it.path,
                is_dir: it.is_dir,
                size_bytes: it.size_bytes,
                modified_unix: it.modified_unix,
                vec: None,
            });
        }
    }

    let cache_file = PcSearchIndex::cache_path();
    let mut pc_count = 0usize;
    let mut from_cache = false;

    if let Some(cached) = load_cache(&cache_file) {
        if !cached.entries.is_empty() && cached.entries.len() == cached.vectors.len() {
            from_cache = true;
            for (e, v) in cached.entries.into_iter().zip(cached.vectors.into_iter()) {
                if seen.insert(e.path_key) {
                    pc_count += 1;
                    inputs.push(FastDocInput {
                        name: e.name,
                        ext: e.ext,
                        path: e.path,
                        is_dir: e.is_dir,
                        size_bytes: e.size_bytes,
                        modified_unix: e.modified_unix,
                        vec: Some(v),
                    });
                }
            }
        }
    }

    if !from_cache {
        let fallback_store = Arc::new(RwLock::new(VectorStore::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let reuse = HashMap::new();
        let mut batch_e = Vec::new();
        let mut batch_v = Vec::new();
        let mut entries_out = Vec::with_capacity(8192);
        let mut vectors_out = Vec::with_capacity(8192);
        let mut visited_dirs = HashSet::new();
        let mut seen_files = HashSet::new();
        let mut total = 0usize;
        let mut queue = VecDeque::new();

        if let Ok(appdata) = std::env::var("APPDATA") {
            queue.push_back((PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"), 0u8));
        }
        if let Ok(progdata) = std::env::var("ProgramData") {
            queue.push_back((PathBuf::from(progdata).join(r"Microsoft\Windows\Start Menu\Programs"), 0u8));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(profile);
            queue.push_back((p.join("Downloads"), 0u8));
            queue.push_back((p.join("Documents"), 0u8));
        }
        crawl_queue(
            &mut queue,
            4,
            false,
            &reuse,
            &fallback_store,
            false,
            15_000,
            &mut batch_e,
            &mut batch_v,
            &mut entries_out,
            &mut vectors_out,
            &mut visited_dirs,
            &mut seen_files,
            &mut total,
            &stop,
        );
        for (e, v) in entries_out
            .into_iter()
            .zip(vectors_out.into_iter())
            .take(15_000)
        {
            if seen.insert(e.path_key) {
                pc_count += 1;
                inputs.push(FastDocInput {
                    name: e.name,
                    ext: e.ext,
                    path: e.path,
                    is_dir: e.is_dir,
                    size_bytes: e.size_bytes,
                    modified_unix: e.modified_unix,
                    vec: Some(v),
                });
            }
        }
    }

    let cache_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let index = FastSearchIndex::build(inputs);
    let index_build_ms = index.stats().build_ms;

    (
        index,
        FastLoadMeta {
            cache_load_ms,
            index_build_ms,
            desktop_count,
            pc_count,
            from_cache,
        },
    )
}

fn build_fast_from_vecs(entries: Vec<IndexedEntry>, vectors: Vec<Vec128>) -> FastSearchIndex {
    let inputs: Vec<FastDocInput> = entries
        .into_iter()
        .zip(vectors.into_iter())
        .map(|(e, v)| FastDocInput {
            name: e.name,
            ext: e.ext,
            path: e.path,
            is_dir: e.is_dir,
            size_bytes: e.size_bytes,
            modified_unix: e.modified_unix,
            vec: Some(v),
        })
        .collect();
    FastSearchIndex::build(inputs)
}

fn publish_fast_index(
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    store: &Arc<RwLock<VectorStore>>,
    entries: Vec<IndexedEntry>,
    vectors: Vec<Vec128>,
    clear_legacy: bool,
) {
    let fast = build_fast_from_vecs(entries, vectors);
    let mut active_ids = HashMap::with_capacity(fast.len());
    for id in 0..fast.len() {
        if let Some(d) = fast.doc(id) {
            active_ids.insert(d.path_lower.clone(), id);
        }
    }
    if let Ok(mut guard) = fast_store.write() {
        *guard = Some(FastStore {
            fast,
            active_ids,
            removed_keys: HashSet::new(),
        });
    }
    if clear_legacy {
        if let Ok(mut legacy) = store.write() {
            legacy.entries.clear();
            legacy.entries.shrink_to_fit();
            legacy.vectors.clear();
            legacy.vectors.shrink_to_fit();
        }
    }
}

fn remove_path_from_stores(
    store: &Arc<RwLock<VectorStore>>,
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    path_key: &str,
) {
    let key_lower = path_key.trim_end_matches('\\').to_ascii_lowercase();
    if key_lower.is_empty() {
        return;
    }
    let child_prefix = format!("{key_lower}\\");
    if let Ok(mut guard) = fast_store.write() {
        if let Some(fs) = guard.as_mut() {
            fs.removed_keys.insert(key_lower.clone());
            fs.active_ids.remove(&key_lower);
            let sub_keys: Vec<String> = fs
                .active_ids
                .keys()
                .filter(|k| k.starts_with(&child_prefix))
                .cloned()
                .collect();
            for sk in sub_keys {
                fs.active_ids.remove(&sk);
                fs.removed_keys.insert(sk);
            }
        }
    }
    if let Ok(mut guard) = store.write() {
        let mut i = 0;
        while i < guard.entries.len() {
            let ek = &guard.entries[i].path_key;
            if ek.eq_ignore_ascii_case(&key_lower)
                || ek.to_ascii_lowercase().starts_with(&child_prefix)
            {
                guard.entries.swap_remove(i);
                if i < guard.vectors.len() {
                    guard.vectors.swap_remove(i);
                }
            } else {
                i += 1;
            }
        }
    }
}

fn should_skip_watched_path(path: &Path) -> bool {
    let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    if fname.starts_with('.')
        || fname.starts_with("~$")
        || fname.eq_ignore_ascii_case("desktop.ini")
        || fname.eq_ignore_ascii_case("thumbs.db")
    {
        return true;
    }
    if path.components().count() > 10 {
        return true;
    }
    let path_lower = path.to_string_lossy().to_ascii_lowercase();
    let in_start_menu = path_lower.contains(r"\microsoft\windows\start menu\programs");

    if !in_start_menu {
        for comp in path.components() {
            if let std::path::Component::Normal(seg) = comp {
                if let Some(s) = seg.to_str() {
                    let sl = s.to_ascii_lowercase();
                    if matches!(
                        sl.as_str(),
                        "windows"
                            | "$recycle.bin"
                            | "system volume information"
                            | "programdata"
                            | "appdata"
                            | "winsxs"
                            | "node_modules"
                            | ".git"
                            | "target"
                            | "__pycache__"
                            | ".venv"
                            | "venv"
                            | "cache"
                            | "gpucache"
                            | "code cache"
                            | ".cargo"
                            | "recovery"
                            | "perflogs"
                            | "msocache"
                            | "temp"
                            | "tmp"
                            | "$windows.~bt"
                            | "system32"
                            | "syswow64"
                    ) {
                        return true;
                    }
                }
            }
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if matches!(
            ext.to_ascii_lowercase().as_str(),
            "tmp"
                | "temp"
                | "log"
                | "etl"
                | "evtx"
                | "pf"
                | "crdownload"
                | "part"
                | "download"
                | "ldb"
                | "db-wal"
                | "db-shm"
                | "cab"
                | "sys"
                | "dll"
                | "mui"
                | "cat"
        ) {
            return true;
        }
    }

    false
}

fn upsert_path_into_fast(
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
    path: &Path,
    depth_budget: u8,
) {
    if should_skip_watched_path(path) {
        return;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let is_dir = meta.is_dir();
    let key_lower = path.to_string_lossy().to_ascii_lowercase();
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if fname.is_empty() {
        return;
    }
    let ext = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let name = if !is_dir && (ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")) {
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(fname)
    } else {
        fname
    };
    let size_bytes = if is_dir { 0 } else { meta.len() };
    let modified_unix = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    {
        let Ok(mut guard) = fast_store.write() else {
            return;
        };
        let Some(fs) = guard.as_mut() else {
            if let Ok(mut pending) = pending_upserts.lock() {
                if pending.len() < 4096 {
                    pending.push(path.to_path_buf());
                }
            }
            return;
        };
        if !fs.active_ids.contains_key(&key_lower) || fs.removed_keys.contains(&key_lower) {
            let doc_id = fs.fast.append_doc(FastDocInput {
                name,
                ext,
                path: path.to_path_buf(),
                is_dir,
                size_bytes,
                modified_unix,
                vec: None,
            });
            fs.removed_keys.remove(&key_lower);
            fs.active_ids.insert(key_lower, doc_id);
        }
    }

    if is_dir && depth_budget > 0 {
        if let Ok(rd) = std::fs::read_dir(path) {
            for entry in rd.flatten().take(64) {
                if let Ok(ft) = entry.file_type() {
                    if !ft.is_symlink() {
                        upsert_path_into_fast(
                            fast_store,
                            pending_upserts,
                            &entry.path(),
                            depth_budget - 1,
                        );
                    }
                }
            }
        }
    }
}

fn flush_pending_and_sweep_roots(
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
    stop: &Arc<AtomicBool>,
) {
    let drained: Vec<PathBuf> = pending_upserts
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    for p in drained {
        upsert_path_into_fast(fast_store, pending_upserts, &p, 1);
    }
    sweep_drive_roots(fast_store, pending_upserts, stop);
}

fn sweep_drive_roots(
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
    stop: &Arc<AtomicBool>,
) {
    let mut roots = fixed_drives();
    if let Ok(appdata) = std::env::var("APPDATA") {
        roots.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(progdata) = std::env::var("ProgramData") {
        roots.push(PathBuf::from(progdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }

    for root in roots {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(ft) = entry.file_type() {
                if !ft.is_symlink() {
                    upsert_path_into_fast(fast_store, pending_upserts, &entry.path(), 0);
                }
            }
        }
    }
}

fn start_drive_watchers(
    store: &Arc<RwLock<VectorStore>>,
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
    stop: &Arc<AtomicBool>,
    watch_handles: &Arc<Mutex<Vec<isize>>>,
) {
    for (idx, drive) in fixed_drives().into_iter().enumerate() {
        let store_c = store.clone();
        let fast_c = fast_store.clone();
        let pending_c = pending_upserts.clone();
        let stop_c = stop.clone();
        let handles_c = watch_handles.clone();
        std::thread::Builder::new()
            .name(format!("kori-drive-watch-{idx}"))
            .spawn(move || {
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let wide = wide_null(&drive.to_string_lossy());
                let handle = unsafe {
                    CreateFileW(
                        PCWSTR(wide.as_ptr()),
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
                if let Ok(mut list) = handles_c.lock() {
                    list.push(handle.0 as isize);
                }

                let mut buffer = vec![0u32; 8_192];
                let mut bytes_returned = 0u32;

                while !stop_c.load(Ordering::Relaxed) {
                    let ok = unsafe {
                        ReadDirectoryChangesW(
                            handle,
                            buffer.as_mut_ptr() as _,
                            (buffer.len() * std::mem::size_of::<u32>()) as u32,
                            true,
                            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
                            Some(&mut bytes_returned),
                            None,
                            None,
                        )
                    };
                    if ok.is_err() || stop_c.load(Ordering::Relaxed) {
                        break;
                    }
                    if bytes_returned == 0 {
                        // Notification overflow: catch up root entries quickly.
                        sweep_drive_roots(&fast_c, &pending_c, &stop_c);
                        continue;
                    }
                    let raw_bytes = unsafe {
                        std::slice::from_raw_parts(
                            buffer.as_ptr() as *const u8,
                            (bytes_returned as usize).min(buffer.len() * 4),
                        )
                    };
                    process_drive_notifications(raw_bytes, &drive, &store_c, &fast_c, &pending_c);
                }

                if let Ok(mut list) = handles_c.lock() {
                    list.retain(|&h| h != handle.0 as isize);
                }
                unsafe {
                    let _ = CloseHandle(handle);
                }
            })
            .ok();
    }
}

fn process_drive_notifications(
    buf: &[u8],
    drive: &Path,
    store: &Arc<RwLock<VectorStore>>,
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
) {
    const FNI_HEADER_LEN: usize = 12;
    let mut offset = 0usize;
    while offset + FNI_HEADER_LEN <= buf.len() {
        let info = unsafe { &*(buf.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
        let byte_len = info.FileNameLength as usize;
        let name_len = byte_len / 2;
        if offset + FNI_HEADER_LEN + byte_len <= buf.len() {
            let name_slice = unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), name_len) };
            let rel = String::from_utf16_lossy(name_slice);
            if !rel.is_empty() {
                let full_path = drive.join(&rel);
                match info.Action {
                    FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => {
                        let key = full_path.to_string_lossy().to_string();
                        remove_path_from_stores(store, fast_store, &key);
                    }
                    FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME => {
                        upsert_path_into_fast(fast_store, pending_upserts, &full_path, 1);
                    }
                    _ => {}
                }
            }
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        offset += info.NextEntryOffset as usize;
    }
}

fn build_index(
    store: &Arc<RwLock<VectorStore>>,
    fast_store: &Arc<RwLock<Option<FastStore>>>,
    pending_upserts: &Arc<Mutex<Vec<PathBuf>>>,
    stop: &Arc<AtomicBool>,
    ready: &Arc<AtomicBool>,
    force_rebuild: bool,
) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let cache_file = PcSearchIndex::cache_path();
    let cache_is_fresh = !force_rebuild
        && std::fs::metadata(&cache_file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age < Duration::from_secs(6 * 3600))
            .unwrap_or(false);

    let mut reuse: ReuseMap = HashMap::new();
    let had_cache = if let Some(cached) = load_cache(&cache_file) {
        let cached_count = cached.entries.len();
        if cached_count > 0 && cached_count == cached.vectors.len() {
            if cache_is_fresh && cached_count >= 1000 {
                publish_fast_index(fast_store, store, cached.entries, cached.vectors, true);
                flush_pending_and_sweep_roots(fast_store, pending_upserts, stop);
                ready.store(true, Ordering::Relaxed);
                return;
            }
            for (e, v) in cached.entries.iter().zip(cached.vectors.iter()) {
                reuse.insert(e.path_key.clone(), (e.modified_unix, e.size_bytes, *v));
            }
            if !force_rebuild {
                publish_fast_index(fast_store, store, cached.entries, cached.vectors, true);
                flush_pending_and_sweep_roots(fast_store, pending_upserts, stop);
                ready.store(true, Ordering::Relaxed);
            }
            true
        } else {
            false
        }
    } else {
        false
    };

    if had_cache {
        for _ in 0..12 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    let mut visited_dirs = HashSet::<String>::new();
    let mut seen_files = HashSet::<String>::new();
    let mut entries_out = Vec::<IndexedEntry>::with_capacity(reuse.len().max(4096));
    let mut vectors_out = Vec::<Vec128>::with_capacity(reuse.len().max(4096));
    let mut batch_e = Vec::<IndexedEntry>::with_capacity(512);
    let mut batch_v = Vec::<Vec128>::with_capacity(512);
    let mut total = 0usize;

    // Phase 1: High-value roots first (Start Menu Programs, User Folders, Program Files)
    let mut priority_roots = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        priority_roots.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(progdata) = std::env::var("ProgramData") {
        priority_roots.push(PathBuf::from(progdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile);
        priority_roots.push(p.join("Downloads"));
        priority_roots.push(p.join("Documents"));
        priority_roots.push(p.join("Pictures"));
        priority_roots.push(p.join("Videos"));
        priority_roots.push(p.join("Music"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        priority_roots.push(PathBuf::from(pf));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        priority_roots.push(PathBuf::from(pf86));
    }

    let mut queue = VecDeque::new();
    for r in priority_roots {
        if r.exists() {
            queue.push_back((r, 0u8));
        }
    }

    crawl_queue(
        &mut queue,
        4,
        true,
        &reuse,
        store,
        !had_cache,
        MAX_INDEXED_ENTRIES,
        &mut batch_e,
        &mut batch_v,
        &mut entries_out,
        &mut vectors_out,
        &mut visited_dirs,
        &mut seen_files,
        &mut total,
        stop,
    );

    // Phase 2: Fair-quota breadth-first crawl across every fixed drive so large early
    // drives (C/D/E) never starve F:\ or later drives.
    let drives = fixed_drives();
    for (idx, drive) in drives.iter().enumerate() {
        if stop.load(Ordering::Relaxed) || total >= MAX_INDEXED_ENTRIES {
            break;
        }
        let remaining = MAX_INDEXED_ENTRIES.saturating_sub(total);
        let drives_left = (drives.len() - idx).max(1);
        let drive_limit = (total + (remaining / drives_left).max(1)).min(MAX_INDEXED_ENTRIES);
        queue.clear();
        queue.push_back((drive.clone(), 0u8));
        crawl_queue(
            &mut queue,
            6,
            false,
            &reuse,
            store,
            !had_cache,
            drive_limit,
            &mut batch_e,
            &mut batch_v,
            &mut entries_out,
            &mut vectors_out,
            &mut visited_dirs,
            &mut seen_files,
            &mut total,
            stop,
        );
    }

    if stop.load(Ordering::Relaxed) {
        return;
    }

    if !had_cache {
        flush_live_batch(store, &mut batch_e, &mut batch_v);
    }

    if entries_out.len() == vectors_out.len() && !entries_out.is_empty() {
        let _ = save_cache(&cache_file, &entries_out, &vectors_out);
        publish_fast_index(fast_store, store, entries_out, vectors_out, true);
        flush_pending_and_sweep_roots(fast_store, pending_upserts, stop);
    }

    ready.store(true, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn crawl_queue(
    queue: &mut VecDeque<(PathBuf, u8)>,
    max_depth: u8,
    read_snippets: bool,
    reuse: &ReuseMap,
    store: &Arc<RwLock<VectorStore>>,
    stream_live: bool,
    entry_limit: usize,
    batch_e: &mut Vec<IndexedEntry>,
    batch_v: &mut Vec<Vec128>,
    entries_out: &mut Vec<IndexedEntry>,
    vectors_out: &mut Vec<Vec128>,
    visited_dirs: &mut HashSet<String>,
    seen_files: &mut HashSet<String>,
    total: &mut usize,
    stop: &Arc<AtomicBool>,
) {
    while let Some((dir, depth)) = queue.pop_front() {
        if stop.load(Ordering::Relaxed) || *total >= entry_limit {
            break;
        }
        let dir_key = dir.to_string_lossy().to_ascii_lowercase();
        if !visited_dirs.insert(dir_key) {
            continue;
        }
        if depth > 0 && should_skip_dir(&dir) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let parent_hint = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        for entry in rd.flatten() {
            if stop.load(Ordering::Relaxed) || *total >= entry_limit {
                break;
            }
            let path = entry.path();
            let Some(fname_os) = path.file_name() else {
                continue;
            };
            let fname = fname_os.to_string_lossy().to_string();
            if fname.starts_with('.')
                || fname.starts_with("~$")
                || fname.eq_ignore_ascii_case("desktop.ini")
                || fname.eq_ignore_ascii_case("thumbs.db")
            {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }

            let is_dir = ft.is_dir();
            if is_dir && should_skip_dir(&path) {
                continue;
            }

            let path_key = path.to_string_lossy().to_ascii_lowercase();
            if !seen_files.insert(path_key.clone()) {
                continue;
            }

            let ext = if is_dir {
                String::new()
            } else {
                path.extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_default()
            };
            let name =
                if !is_dir && (ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url"))
                {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or(fname)
                } else {
                    fname
                };

            let (size_bytes, modified_unix) = entry
                .metadata()
                .map(|m| {
                    let sz = if is_dir { 0 } else { m.len() };
                    let ts = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    (sz, ts)
                })
                .unwrap_or((0, 0));

            let vec = if let Some(&(c_mod, c_size, c_vec)) = reuse.get(&path_key) {
                if c_mod == modified_unix && c_size == size_bytes {
                    c_vec
                } else {
                    let snip = if read_snippets && !is_dir {
                        read_text_snippet(&path, &ext, size_bytes)
                    } else {
                        String::new()
                    };
                    embed_document(&name, &ext, &parent_hint, is_dir, &snip)
                }
            } else {
                let snip = if read_snippets && !is_dir {
                    read_text_snippet(&path, &ext, size_bytes)
                } else {
                    String::new()
                };
                embed_document(&name, &ext, &parent_hint, is_dir, &snip)
            };

            let name_lower = name.to_ascii_lowercase();
            let ext_lower = ext.to_ascii_lowercase();
            let pinyin = pinyin_initials(&name);
            let item = IndexedEntry {
                name,
                name_lower,
                ext,
                ext_lower,
                pinyin,
                path: path.clone(),
                path_key,
                is_dir,
                size_bytes,
                modified_unix,
            };

            if stream_live {
                batch_e.push(item.clone());
                batch_v.push(vec);
                if batch_e.len() >= 512 {
                    flush_live_batch(store, batch_e, batch_v);
                }
            }
            entries_out.push(item);
            vectors_out.push(vec);
            *total += 1;

            if is_dir && depth < max_depth {
                queue.push_back((path, depth + 1));
            }
        }
    }
}

fn read_text_snippet(path: &Path, ext: &str, size_bytes: u64) -> String {
    if size_bytes == 0 || size_bytes > 32 * 1024 {
        return String::new();
    }
    let ext_l = ext.to_ascii_lowercase();
    if !matches!(
        ext_l.as_str(),
        "txt" | "md" | "toml" | "json" | "rs" | "py" | "js" | "ts" | "yaml" | "yml"
    ) {
        return String::new();
    }
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let mut buf = [0u8; 512];
    let Ok(n) = f.read(&mut buf) else {
        return String::new();
    };
    let slice = &buf[..n];
    match std::str::from_utf8(slice) {
        Ok(s) => s.to_string(),
        Err(e) => std::str::from_utf8(&slice[..e.valid_up_to()])
            .unwrap_or("")
            .to_string(),
    }
}

fn flush_live_batch(
    store: &Arc<RwLock<VectorStore>>,
    batch_e: &mut Vec<IndexedEntry>,
    batch_v: &mut Vec<Vec128>,
) {
    if batch_e.is_empty() {
        return;
    }
    if batch_e.len() != batch_v.len() {
        batch_e.clear();
        batch_v.clear();
        return;
    }
    if let Ok(mut guard) = store.write() {
        guard.entries.append(batch_e);
        guard.vectors.append(batch_v);
    } else {
        batch_e.clear();
        batch_v.clear();
    }
}

fn save_cache(path: &Path, entries: &[IndexedEntry], vectors: &[Vec128]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("kvec.tmp");
    let count = entries.len().min(vectors.len());
    {
        let file = File::create(&tmp).map_err(|e| e.to_string())?;
        let mut w = BufWriter::new(file);
        w.write_all(CACHE_MAGIC).map_err(|e| e.to_string())?;
        w.write_all(&CACHE_VERSION.to_le_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&(count as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;

        for i in 0..count {
            let e = &entries[i];
            let v = &vectors[i];
            write_str16(&mut w, &e.name)?;
            write_str16(&mut w, &e.ext)?;
            write_str16(&mut w, &e.path.to_string_lossy())?;
            w.write_all(&e.size_bytes.to_le_bytes())
                .map_err(|err| err.to_string())?;
            w.write_all(&e.modified_unix.to_le_bytes())
                .map_err(|err| err.to_string())?;
            w.write_all(&[u8::from(e.is_dir)])
                .map_err(|err| err.to_string())?;
            let raw_vec =
                unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, VEC_DIM) };
            w.write_all(raw_vec).map_err(|err| err.to_string())?;
        }
        w.flush().map_err(|e| e.to_string())?;
    }
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

fn load_cache(path: &Path) -> Option<VectorStore> {
    let file = File::open(path).ok()?;
    let mut r = BufReader::new(file);

    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).ok()?;
    if &magic != CACHE_MAGIC {
        return None;
    }

    let mut u32_buf = [0u8; 4];
    r.read_exact(&mut u32_buf).ok()?;
    if u32::from_le_bytes(u32_buf) != CACHE_VERSION {
        return None;
    }

    r.read_exact(&mut u32_buf).ok()?;
    let count = (u32::from_le_bytes(u32_buf) as usize).min(MAX_INDEXED_ENTRIES);

    let mut entries = Vec::with_capacity(count);
    let mut vectors = Vec::with_capacity(count);

    for _ in 0..count {
        let name = read_str16(&mut r)?;
        let ext = read_str16(&mut r)?;
        let path_str = read_str16(&mut r)?;
        let mut u64_buf = [0u8; 8];
        r.read_exact(&mut u64_buf).ok()?;
        let size_bytes = u64::from_le_bytes(u64_buf);
        r.read_exact(&mut u64_buf).ok()?;
        let modified_unix = u64::from_le_bytes(u64_buf);
        let mut flag = [0u8; 1];
        r.read_exact(&mut flag).ok()?;
        let is_dir = flag[0] != 0;

        let mut raw_vec = [0u8; VEC_DIM];
        r.read_exact(&mut raw_vec).ok()?;
        let mut vec = [0i8; VEC_DIM];
        for (dst, &src) in vec.iter_mut().zip(raw_vec.iter()) {
            *dst = src as i8;
        }

        let path_key = path_str.to_ascii_lowercase();
        let name_lower = name.to_ascii_lowercase();
        let ext_lower = ext.to_ascii_lowercase();
        let pinyin = pinyin_initials(&name);
        entries.push(IndexedEntry {
            name,
            name_lower,
            ext,
            ext_lower,
            pinyin,
            path: PathBuf::from(path_str),
            path_key,
            is_dir,
            size_bytes,
            modified_unix,
        });
        vectors.push(vec);
    }

    Some(VectorStore { entries, vectors })
}

fn write_str16<W: Write>(w: &mut W, s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize);
    w.write_all(&(len as u16).to_le_bytes())
        .map_err(|e| e.to_string())?;
    w.write_all(&bytes[..len]).map_err(|e| e.to_string())?;
    Ok(())
}

fn read_str16<R: Read>(r: &mut R) -> Option<String> {
    let mut len_buf = [0u8; 2];
    r.read_exact(&mut len_buf).ok()?;
    let len = u16::from_le_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn should_skip_dir(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "windows"
            | "$recycle.bin"
            | "system volume information"
            | "programdata"
            | "appdata"
            | "winsxs"
            | "node_modules"
            | ".git"
            | "target"
            | "__pycache__"
            | ".venv"
            | "venv"
            | "cache"
            | "gpucache"
            | "code cache"
            | ".cargo"
            | "recovery"
            | "perflogs"
            | "msocache"
    )
}

fn fixed_drives() -> Vec<PathBuf> {
    let mut drives = Vec::new();
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if (mask & (1 << i)) != 0 {
                let letter = (b'A' + i as u8) as char;
                let root = format!("{letter}:\\");
                let wide = wide_null(&root);
                if GetDriveTypeW(PCWSTR(wide.as_ptr())) == DRIVE_FIXED {
                    drives.push(PathBuf::from(root));
                }
            }
        }
    }
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_path_filter_allows_drive_folders_and_skips_noise() {
        assert!(!should_skip_watched_path(Path::new(r"F:\321123trool")));
        assert!(!should_skip_watched_path(Path::new(
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\TestApp.lnk"
        )));
        assert!(should_skip_watched_path(Path::new(
            r"C:\Users\Test\AppData\Local\Temp\cache.tmp"
        )));
        assert!(should_skip_watched_path(Path::new(
            r"E:\Code\Repo\.git\objects\aa"
        )));
    }

    #[test]
    fn live_drive_watcher_and_sweep_find_new_folder() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let idx = PcSearchIndex::start();
        for _ in 0..300 {
            if idx.is_scan_done() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(idx.is_scan_done(), "PcSearchIndex initial load did not finish in time");

        let target_base = if Path::new(r"F:\").exists() {
            PathBuf::from(r"F:\")
        } else {
            std::env::temp_dir()
        };
        let unique_name = format!("kori_live_watch_{}", std::process::id());
        let unique_dir = target_base.join(&unique_name);
        let _guard = TempDirGuard(unique_dir.clone());
        std::fs::create_dir_all(&unique_dir).expect("create temp watched dir");

        let empty_excl = HashSet::new();
        let mut found = false;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(50));
            let out = idx.search_smart(&unique_name, SearchFilter::All, &empty_excl, None, 0, 10);
            if out.hits.iter().any(|h| h.item.path == unique_dir) {
                found = true;
                break;
            }
        }
        assert!(found, "ReadDirectoryChangesW should index newly created dir {unique_dir:?}");

        if Path::new(r"F:\321123trool").exists() {
            let out_321 = idx.search_smart("321123trool", SearchFilter::All, &empty_excl, None, 0, 10);
            assert!(
                out_321
                    .hits
                    .iter()
                    .any(|h| h.item.path == Path::new(r"F:\321123trool")),
                "startup root sweep should index F:\\321123trool"
            );
        }
    }

    #[test]
    fn async_search_worker_coalesces_and_delivers_latest_generation() {
        let idx = PcSearchIndex::start();
        for _ in 0..300 {
            if idx.is_scan_done() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(idx.is_scan_done(), "PcSearchIndex initial load did not finish");

        // Fire two rapid requests; generation 2 should supersede generation 1.
        idx.request_search_async(
            0,
            1,
            "a".to_string(),
            SearchFilter::All,
            HashSet::new(),
            UsageMemory::default(),
            0,
            10,
        );
        idx.request_search_async(
            0,
            2,
            "windows".to_string(),
            SearchFilter::All,
            HashSet::new(),
            UsageMemory::default(),
            0,
            10,
        );

        let mut got = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(20));
            if let Some(res) = idx.take_async_result(2) {
                got = Some(res);
                break;
            }
        }
        let (q, _out) = got.expect("async search worker should deliver generation 2 result");
        assert_eq!(q, "windows");
        assert!(idx.take_async_result(1).is_none());
    }
}
