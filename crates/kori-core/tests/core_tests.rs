use kori_core::{
    classify_column, cosine_sim_i8, embed_document, embed_query, hybrid_search_score,
    organize_columns, search_score, AppState, ColumnKind, DefaultRuleEngine, DesktopItem,
    FastDocInput, FastSearchIndex, HotCorner, ItemCategory, MatchKind, RuleEngine, SearchFilter,
    Theme, ThemeMode, UsageMemory, Vec128,
};
use std::path::PathBuf;

fn sample_item(name: &str, ext: &str, is_dir: bool, modified_unix: u64, pinned: bool) -> DesktopItem {
    let engine = DefaultRuleEngine;
    let file_name = if ext.is_empty() {
        name.to_string()
    } else {
        format!("{name}.{ext}")
    };
    DesktopItem {
        id: file_name.clone(),
        name: name.to_string(),
        path: PathBuf::from(format!(r"C:\Users\Test\Desktop\{file_name}")),
        ext: ext.to_string(),
        category: engine.categorize(ext, is_dir),
        size_bytes: 2048,
        modified_unix,
        is_dir,
        is_public: false,
        pinned,
    }
}

#[test]
fn categorizes_extensions_cleanly() {
    let engine = DefaultRuleEngine;
    assert_eq!(engine.categorize("lnk", false), ItemCategory::App);
    assert_eq!(engine.categorize("PDF", false), ItemCategory::Document);
    assert_eq!(engine.categorize("png", false), ItemCategory::Image);
    assert_eq!(engine.categorize("zip", false), ItemCategory::Archive);
    assert_eq!(engine.categorize("", true), ItemCategory::Folder);
    assert_eq!(engine.categorize("bin", false), ItemCategory::Other);
}

#[test]
fn organizes_all_view_into_structured_sections() {
    let engine = DefaultRuleEngine;
    let now = 1_000_000;
    let items = vec![
        sample_item("微信", "lnk", false, now - 500_000, true),
        sample_item("今日截图", "png", false, now - 600, false),
        sample_item("Chrome", "lnk", false, now - 900_000, false),
        sample_item("项目资料", "", true, now - 400_000, false),
    ];

    let sections = engine.organize(&items, ItemCategory::All, "", now);
    let titles: Vec<&str> = sections.iter().map(|s| s.title).collect();
    assert_eq!(titles, vec!["置顶常用", "最近活跃", "应用程序", "文件与文件夹"]);
}

#[test]
fn search_supports_english_and_pinyin_initials() {
    assert!(search_score("微信", "lnk", "wx").is_some());
    assert!(search_score("桌面文档", "docx", "zmwd").is_some());
    assert!(search_score("Screenshot_01", "png", "scr").is_some());
    assert!(search_score("Screenshot_01", "png", "zzz").is_none());
}

#[test]
fn app_state_roundtrip_and_wallpaper_theme() {
    let dir = std::env::temp_dir().join("kori_core_test_v4.json");
    let _ = std::fs::remove_file(&dir);

    let mut state = AppState::default();
    let p = PathBuf::from(r"C:\Users\Test\Desktop\微信.lnk");
    assert!(state.toggle_pin(&p));
    assert!(state.is_pinned(&p));
    state.theme_mode = ThemeMode::Dark;
    state.hot_corner = HotCorner::TopRight;
    state.list_view = true;
    assert!(state.toggle_desktop_visible(&p));
    assert!(state.is_desktop_visible(&p));
    state.save(&dir).expect("save state");

    let loaded = AppState::load(&dir);
    assert_eq!(loaded.theme_mode, ThemeMode::Dark);
    assert_eq!(loaded.hot_corner, HotCorner::TopRight);
    assert!(loaded.list_view);
    assert!(loaded.is_pinned(&p));
    assert!(loaded.is_desktop_visible(&p));

    let dark_theme = Theme::from_wallpaper(true, [0.8, 0.3, 0.2], [0.1, 0.1, 0.15]);
    assert!(dark_theme.is_dark);
    let light_theme = Theme::from_wallpaper(false, [0.2, 0.5, 0.8], [0.85, 0.9, 0.95]);
    assert!(!light_theme.is_dark);

    let _ = std::fs::remove_file(&dir);
}

#[test]
fn semantic_column_classification_and_overrides_work() {
    let now = 2_000_000;
    let cs2 = sample_item("Counter-Strike 2", "url", false, now - 900_000, false);
    let rbx_studio = sample_item("Roblox Studio", "lnk", false, now - 900_000, false);
    let cursor = sample_item("Cursor", "lnk", false, now - 900_000, false);
    let key_txt = sample_item("服务器key", "txt", false, now - 900_000, false);
    let pinned_game = sample_item("osu!", "lnk", false, now - 900_000, true);

    assert_eq!(classify_column(&cs2), ColumnKind::Games);
    assert_eq!(classify_column(&rbx_studio), ColumnKind::Tools);
    assert_eq!(classify_column(&cursor), ColumnKind::Tools);
    assert_eq!(classify_column(&key_txt), ColumnKind::Files);

    let mut state = AppState::default();
    state.set_column_override(&cs2.path, ColumnKind::Tools);
    assert_eq!(state.column_override(&cs2.path_key()), Some(ColumnKind::Tools));

    let items = vec![cs2.clone(), rbx_studio, cursor, key_txt, pinned_game];
    let cols = organize_columns(&items, &state.column_overrides, now);

    // Explicitly pinned item stays in Frequent and is not duplicated elsewhere
    assert!(cols[ColumnKind::Frequent.index()]
        .iter()
        .any(|i| i.name == "osu!"));
    assert!(!cols[ColumnKind::Games.index()]
        .iter()
        .any(|i| i.name == "osu!"));
    // Overridden Counter-Strike 2 moves to Tools
    assert!(cols[ColumnKind::Tools.index()]
        .iter()
        .any(|i| i.name == "Counter-Strike 2"));
}

#[test]
fn semantic_vector_search_understands_bilingual_concepts() {
    let cases = [
        ("Adobe Photoshop", "lnk", "修图软件"),
        ("网易云音乐", "lnk", "听歌"),
        ("Visual Studio Code", "lnk", "写代码"),
        ("Clash Verge", "lnk", "梯子"),
        ("2026报销", "xlsx", "财务发票"),
    ];

    let unrelated_vec = embed_document("回收站", "", "", true, "");

    for (doc_name, doc_ext, query) in cases {
        let doc_vec = embed_document(doc_name, doc_ext, "", false, "");
        let q_vec = embed_query(query);
        let sim = cosine_sim_i8(&doc_vec, &q_vec);
        let unrelated_sim = cosine_sim_i8(&unrelated_vec, &q_vec);
        assert!(
            sim >= 0.34,
            "expected semantic match for `{query}` -> `{doc_name}.{doc_ext}`, got sim={sim}"
        );
        assert!(
            sim > unrelated_sim,
            "expected `{doc_name}` (sim={sim}) > unrelated (sim={unrelated_sim}) for `{query}`"
        );
        assert!(
            hybrid_search_score(doc_name, doc_ext, &doc_vec, query, &q_vec).is_some(),
            "hybrid_search_score returned None for `{query}` -> `{doc_name}`"
        );
    }
}

#[test]
fn vector_search_scans_10k_items_in_realtime() {
    let docs: Vec<Vec128> = (0..10_000)
        .map(|i| embed_document(&format!("文档报告_{i}"), "pdf", "Documents", false, ""))
        .collect();
    let q_vec = embed_query("论文报告");
    let start = std::time::Instant::now();
    let mut hits = 0usize;
    for d in &docs {
        if cosine_sim_i8(d, &q_vec) >= 0.34 {
            hits += 1;
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(hits, 10_000);
    assert!(elapsed.as_millis() < 250, "10k vector scan too slow: {:?}", elapsed);
}

#[test]
fn app_state_new_flags_default_true_on_legacy_json() {
    let legacy = r#"{"pinned_paths":[],"desktop_visible_paths":[],"theme_mode":"Auto","hot_corner":"TopLeft","clean_desktop":true,"list_view":false,"column_overrides":{}}"#;
    let parsed: AppState = serde_json::from_str(legacy).expect("parse legacy state");
    assert!(parsed.auto_minimize_others);
    assert!(parsed.autostart_enforced);
    assert!(parsed.custom_order.is_empty());
    assert!(parsed.hero_paths.is_empty());
    assert!(parsed.stage_origin.is_none());
    assert!(parsed.extra_paths.is_empty());
}

#[test]
fn app_state_custom_order_hero_and_stage_roundtrip() {
    let dir = std::env::temp_dir().join("kori_core_test_v9_1.json");
    let _ = std::fs::remove_file(&dir);

    let mut state = AppState::default();
    let p1 = PathBuf::from(r"C:\Users\Test\Desktop\A.lnk");
    let p2 = PathBuf::from(r"C:\Users\Test\Desktop\B.lnk");
    state.custom_order = vec![
        p2.to_string_lossy().to_ascii_lowercase(),
        p1.to_string_lossy().to_ascii_lowercase(),
    ];
    state.set_hero_pinned(&p2, true);
    state.stage_origin = Some((120, 240));
    state
        .stage_positions
        .insert(p1.to_string_lossy().to_ascii_lowercase(), (0, 2));
    state.save(&dir).expect("save v9.1 state");

    let loaded = AppState::load(&dir);
    assert_eq!(loaded.custom_order_index(&p2.to_string_lossy().to_ascii_lowercase()), Some(0));
    assert_eq!(loaded.custom_order_index(&p1.to_string_lossy().to_ascii_lowercase()), Some(1));
    assert!(loaded.is_hero_pinned(&p2.to_string_lossy().to_ascii_lowercase()));
    assert_eq!(loaded.stage_origin, Some((120, 240)));
    assert_eq!(
        loaded
            .stage_positions
            .get(&p1.to_string_lossy().to_ascii_lowercase())
            .copied(),
        Some((0, 2))
    );

    let _ = std::fs::remove_file(&dir);
}

#[test]
fn app_state_remove_path_cleans_all_collections() {
    let mut state = AppState::default();
    let target = PathBuf::from(r"C:\Users\Test\Desktop\DeleteMe.lnk");
    let keep = PathBuf::from(r"C:\Users\Test\Desktop\KeepMe.lnk");
    let target_upper = PathBuf::from(r"c:\users\test\desktop\deleteme.lnk");

    state.toggle_pin(&target);
    state.toggle_pin(&keep);
    state.toggle_desktop_visible(&target);
    state.toggle_desktop_visible(&keep);
    state.custom_order = vec![
        target.to_string_lossy().to_string(),
        keep.to_string_lossy().to_ascii_lowercase(),
    ];
    state.set_hero_pinned(&target, true);
    state.set_hero_pinned(&keep, true);
    state.set_column_override(&target, ColumnKind::Games);
    state.set_column_override(&keep, ColumnKind::Tools);
    state
        .stage_positions
        .insert(target.to_string_lossy().to_ascii_lowercase(), (1, 3));
    state
        .stage_positions
        .insert(keep.to_string_lossy().to_ascii_lowercase(), (0, 0));

    state.remove_path(&target_upper);

    assert!(!state.is_pinned(&target));
    assert!(state.is_pinned(&keep));
    assert!(!state.is_desktop_visible(&target));
    assert!(state.is_desktop_visible(&keep));
    assert_eq!(
        state.custom_order_index(&target.to_string_lossy().to_ascii_lowercase()),
        None
    );
    assert_eq!(
        state.custom_order_index(&keep.to_string_lossy().to_ascii_lowercase()),
        Some(0)
    );
    assert!(!state.is_hero_pinned(&target.to_string_lossy().to_ascii_lowercase()));
    assert!(state.is_hero_pinned(&keep.to_string_lossy().to_ascii_lowercase()));
    assert_eq!(
        state.column_override(&target.to_string_lossy().to_ascii_lowercase()),
        None
    );
    assert_eq!(
        state.column_override(&keep.to_string_lossy().to_ascii_lowercase()),
        Some(ColumnKind::Tools)
    );
    assert_eq!(
        state
            .stage_positions
            .get(&target.to_string_lossy().to_ascii_lowercase())
            .copied(),
        None
    );
    assert_eq!(
        state
            .stage_positions
            .get(&keep.to_string_lossy().to_ascii_lowercase())
            .copied(),
        Some((0, 0))
    );
}

#[test]
fn app_state_extra_paths_add_dedup_roundtrip_and_remove() {
    let file = std::env::temp_dir().join("kori_core_test_extra_paths.json");
    let _ = std::fs::remove_file(&file);

    let mut state = AppState::default();
    let p1 = PathBuf::from(r"D:\Work\Notes\Quarterly.pdf");
    let p1_case = PathBuf::from(r"d:\work\notes\quarterly.pdf");
    let p2 = PathBuf::from(r"E:\Tools\MyProject");

    assert!(state.add_extra_path(&p1));
    assert!(!state.add_extra_path(&p1_case)); // case-insensitive dedup
    assert!(state.add_extra_path(&p2));
    assert_eq!(state.extra_paths.len(), 2);
    assert!(state.is_extra_path(&p1_case.to_string_lossy()));

    state.save(&file).expect("save extra paths");
    let mut loaded = AppState::load(&file);
    assert_eq!(loaded.extra_paths.len(), 2);
    assert!(loaded.extra_path_set().contains(&p2.to_string_lossy().to_ascii_lowercase()));

    assert!(loaded.remove_extra_path(&p1_case));
    assert!(!loaded.is_extra_path(&p1.to_string_lossy()));
    assert!(loaded.is_extra_path(&p2.to_string_lossy()));

    loaded.remove_path(&p2);
    assert!(loaded.extra_paths.is_empty());

    let _ = std::fs::remove_file(&file);
}

#[test]
fn app_state_reset_custom_order_supports_persistent_undo() {
    let file = std::env::temp_dir().join("kori_core_test_undo_reset.json");
    let _ = std::fs::remove_file(&file);

    let mut state = AppState::default();
    let p1 = PathBuf::from(r"C:\Users\Test\Desktop\Alpha.lnk");
    let p2 = PathBuf::from(r"C:\Users\Test\Desktop\Beta.lnk");
    state.custom_order = vec![
        p2.to_string_lossy().to_ascii_lowercase(),
        p1.to_string_lossy().to_ascii_lowercase(),
    ];
    state.set_hero_pinned(&p2, true);
    state.set_column_override(&p1, ColumnKind::Games);
    state.stage_origin = Some((48, 96));
    state
        .stage_positions
        .insert(p1.to_string_lossy().to_ascii_lowercase(), (1, 2));

    assert!(state.has_custom_order());
    assert!(!state.has_reset_backup());

    state.reset_custom_order();
    assert!(!state.has_custom_order());
    assert!(state.has_reset_backup());

    // Undo survives save/load across restarts.
    state.save(&file).expect("save reset backup");
    let mut loaded = AppState::load(&file);
    assert!(loaded.has_reset_backup());
    assert!(loaded.undo_reset_custom_order());
    assert!(!loaded.has_reset_backup());
    assert!(loaded.has_custom_order());
    assert_eq!(
        loaded.custom_order_index(&p2.to_string_lossy().to_ascii_lowercase()),
        Some(0)
    );
    assert!(loaded.is_hero_pinned(&p2.to_string_lossy().to_ascii_lowercase()));
    assert_eq!(
        loaded.column_override(&p1.to_string_lossy().to_ascii_lowercase()),
        Some(ColumnKind::Games)
    );
    assert_eq!(loaded.stage_origin, Some((48, 96)));
    assert_eq!(
        loaded
            .stage_positions
            .get(&p1.to_string_lossy().to_ascii_lowercase())
            .copied(),
        Some((1, 2))
    );
    assert!(!loaded.undo_reset_custom_order());

    let _ = std::fs::remove_file(&file);
}

#[test]
fn fast_index_supports_exact_pinyin_fuzzy_semantic_and_power_filters() {
    let inputs = vec![
        FastDocInput {
            name: "微信".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\Users\Test\Desktop\微信.lnk"),
            is_dir: false,
            size_bytes: 1024,
            modified_unix: 100,
            vec: None,
        },
        FastDocInput {
            name: "Adobe Photoshop".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Start Menu\Adobe Photoshop.lnk"),
            is_dir: false,
            size_bytes: 2048,
            modified_unix: 200,
            vec: None,
        },
        FastDocInput {
            name: "Visual Studio Code".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\Users\Test\Desktop\Visual Studio Code.lnk"),
            is_dir: false,
            size_bytes: 2048,
            modified_unix: 300,
            vec: None,
        },
        FastDocInput {
            name: "季度财务报告.pdf".into(),
            ext: "pdf".into(),
            path: PathBuf::from(r"C:\Users\Test\Documents\季度财务报告.pdf"),
            is_dir: false,
            size_bytes: 40960,
            modified_unix: 400,
            vec: None,
        },
        FastDocInput {
            name: "fast_index.rs".into(),
            ext: "rs".into(),
            path: PathBuf::from(r"E:\Code\Kori\crates\kori-core\src\fast_index.rs"),
            is_dir: false,
            size_bytes: 12000,
            modified_unix: 500,
            vec: None,
        },
    ];

    let idx = FastSearchIndex::build(inputs);

    // Pinyin initials
    let r_wx = idx.search("wx", SearchFilter::All, true, 10);
    assert!(!r_wx.hits.is_empty());
    assert_eq!(idx.doc(r_wx.hits[0].doc_id).unwrap().name, "微信");
    assert_eq!(r_wx.hits[0].match_kind, MatchKind::Pinyin);

    // Fuzzy scattered initials
    let r_vsc = idx.search("vsc", SearchFilter::All, true, 10);
    assert!(r_vsc
        .hits
        .iter()
        .any(|h| idx.doc(h.doc_id).unwrap().name == "Visual Studio Code"));

    // Semantic concept query
    let r_sem = idx.search("修图软件", SearchFilter::All, true, 10);
    assert!(r_sem
        .hits
        .iter()
        .any(|h| idx.doc(h.doc_id).unwrap().name == "Adobe Photoshop"));

    // Power filter `ext:pdf`
    let r_pdf = idx.search("ext:pdf", SearchFilter::All, true, 10);
    assert_eq!(r_pdf.hits.len(), 1);
    assert_eq!(idx.doc(r_pdf.hits[0].doc_id).unwrap().name, "季度财务报告.pdf");

    // Multi-term path + ext (`kori rs`)
    let r_multi = idx.search("kori rs", SearchFilter::All, true, 10);
    assert!(r_multi
        .hits
        .iter()
        .any(|h| idx.doc(h.doc_id).unwrap().name == "fast_index.rs"));
}

#[test]
fn fast_index_50k_docs_submillisecond_vs_linear() {
    let mut inputs = Vec::with_capacity(50_000);
    for i in 0..50_000 {
        let (name, ext) = match i {
            12345 => ("Microsoft Edge".to_string(), "lnk".to_string()),
            23456 => ("微信".to_string(), "lnk".to_string()),
            _ => (format!("archive_doc_item_{i}"), if i % 5 == 0 { "pdf" } else { "txt" }.to_string()),
        };
        inputs.push(FastDocInput {
            path: PathBuf::from(format!(r"D:\Data\Folder_{}\{}.{}", i % 100, name, ext)),
            name,
            ext,
            is_dir: false,
            size_bytes: 1024,
            modified_unix: 1_700_000_000 + i as u64,
            vec: None,
        });
    }

    let idx = FastSearchIndex::build(inputs);
    let r_v2 = idx.search("edge", SearchFilter::All, true, 20);
    let r_v1 = idx.search_linear_baseline("edge", SearchFilter::All, 20);

    assert!(!r_v2.hits.is_empty());
    assert_eq!(idx.doc(r_v2.hits[0].doc_id).unwrap().name, "Microsoft Edge");
    assert!(r_v2.pruned_pct > 99.0, "expected >99% pruning, got {}", r_v2.pruned_pct);
    assert!(
        r_v2.elapsed_us < r_v1.elapsed_us,
        "expected V2 ({}us) faster than V1 ({}us)",
        r_v2.elapsed_us,
        r_v1.elapsed_us
    );
}

#[test]
fn fast_index_smart_recommends_best_same_name_and_learns_usage() {
    let inputs = vec![
        FastDocInput {
            name: "wxpr.dll".into(),
            ext: "dll".into(),
            path: PathBuf::from(r"C:\Windows\System32\wxpr.dll"),
            is_dir: false,
            size_bytes: 500_000,
            modified_unix: 999_999,
            vec: None,
        },
        FastDocInput {
            name: "微信".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\微信\微信.lnk"),
            is_dir: false,
            size_bytes: 2048,
            modified_unix: 100,
            vec: None,
        },
        FastDocInput {
            name: "微信".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\Users\Test\Desktop\微信.lnk"),
            is_dir: false,
            size_bytes: 2048,
            modified_unix: 200,
            vec: None,
        },
        FastDocInput {
            name: "vsconfig.json".into(),
            ext: "json".into(),
            path: PathBuf::from(r"E:\Code\vsconfig.json"),
            is_dir: false,
            size_bytes: 512,
            modified_unix: 900,
            vec: None,
        },
        FastDocInput {
            name: "Visual Studio Code".into(),
            ext: "lnk".into(),
            path: PathBuf::from(r"C:\Users\Test\Desktop\Visual Studio Code.lnk"),
            is_dir: false,
            size_bytes: 2048,
            modified_unix: 300,
            vec: None,
        },
        FastDocInput {
            name: "484214 kors k - Playing With Fire".into(),
            ext: "mp3".into(),
            path: PathBuf::from(r"D:\Music\484214 kors k - Playing With Fire.mp3"),
            is_dir: false,
            size_bytes: 5_000_000,
            modified_unix: 800,
            vec: None,
        },
        FastDocInput {
            name: "fast_index.rs".into(),
            ext: "rs".into(),
            path: PathBuf::from(r"E:\Code\Kori\crates\kori-core\src\fast_index.rs"),
            is_dir: false,
            size_bytes: 12_000,
            modified_unix: 500,
            vec: None,
        },
        FastDocInput {
            name: "DemoReport".into(),
            ext: "pdf".into(),
            path: PathBuf::from(r"C:\Users\Test\Desktop\DemoReport.pdf"),
            is_dir: false,
            size_bytes: 4096,
            modified_unix: 300,
            vec: None,
        },
        FastDocInput {
            name: "DemoReport".into(),
            ext: "docx".into(),
            path: PathBuf::from(r"D:\Archive\DemoReport.docx"),
            is_dir: false,
            size_bytes: 8192,
            modified_unix: 400,
            vec: None,
        },
    ];

    let idx = FastSearchIndex::build(inputs);

    // 1) `wx` picks Desktop 微信.lnk over wxpr.dll and collapses StartMenu duplicate
    let r_wx = idx.search("wx", SearchFilter::All, true, 10);
    assert!(!r_wx.hits.is_empty());
    let top_wx = idx.doc(r_wx.hits[0].doc_id).unwrap();
    assert_eq!(top_wx.name, "微信");
    assert!(top_wx.path_lower.contains("desktop"));
    assert!(r_wx.hits[0].alt_count >= 1);
    assert!(r_wx.hits[0].is_recommended);
    assert_eq!(r_wx.hits[0].reason_tag, "桌面优选");

    // 2) `vsc` picks Visual Studio Code.lnk over vsconfig.json
    let r_vsc = idx.search("vsc", SearchFilter::All, true, 10);
    assert_eq!(
        idx.doc(r_vsc.hits[0].doc_id).unwrap().name,
        "Visual Studio Code"
    );

    // 3) `kori rs` picks real fast_index.rs over unrelated song
    let r_krs = idx.search("kori rs", SearchFilter::All, true, 10);
    assert_eq!(
        idx.doc(r_krs.hits[0].doc_id).unwrap().name,
        "fast_index.rs"
    );

    // 4) UsageMemory learns when user opens the second DemoReport and promotes it to #1
    let mut usage = UsageMemory::default();
    let docx_key = r"d:\archive\demoreport.docx";
    usage.record_open("DemoReport", docx_key, 1_000_000);
    let r_learned = idx.search_smart(
        "DemoReport",
        SearchFilter::All,
        true,
        true,
        Some(&usage),
        1_000_050,
        10,
    );
    assert_eq!(idx.doc(r_learned.hits[0].doc_id).unwrap().ext, "docx");
    assert_eq!(r_learned.hits[0].reason_tag, "常用首选");
}

#[test]
fn fast_index_incremental_append_and_search_works() {
    let mut idx = FastSearchIndex::build(vec![FastDocInput {
        name: "Notepad".into(),
        ext: "exe".into(),
        path: PathBuf::from(r"C:\Windows\System32\notepad.exe"),
        is_dir: false,
        size_bytes: 2048,
        modified_unix: 100,
        vec: None,
    }]);

    let id1 = idx.append_doc(FastDocInput {
        name: "321123trool".into(),
        ext: String::new(),
        path: PathBuf::from(r"F:\321123trool"),
        is_dir: true,
        size_bytes: 0,
        modified_unix: 200,
        vec: None,
    });
    let id2 = idx.append_doc(FastDocInput {
        name: "我的测试目录".into(),
        ext: String::new(),
        path: PathBuf::from(r"F:\我的测试目录"),
        is_dir: true,
        size_bytes: 0,
        modified_unix: 210,
        vec: None,
    });

    assert_eq!(idx.stats().total_docs, 3);

    let r_num = idx.search("321123", SearchFilter::All, true, 10);
    assert!(r_num.hits.iter().any(|h| h.doc_id == id1));

    let r_trool = idx.search("trool", SearchFilter::All, true, 10);
    assert!(r_trool.hits.iter().any(|h| h.doc_id == id1));

    let r_py = idx.search("wdcs", SearchFilter::All, true, 10);
    assert!(r_py.hits.iter().any(|h| h.doc_id == id2));
}
