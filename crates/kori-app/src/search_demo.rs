#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kori_shell::pc_search::load_fast_search_index;
use std::path::PathBuf;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn run_bench_cli(out_path: Option<PathBuf>) {
    let (index, meta) = load_fast_search_index();
    let stats = index.stats();
    let rows = index.run_benchmark_suite();

    let mut report = String::new();
    report.push_str(&format!(
        "Kori FastSearchIndex Benchmark\n\
         Total Docs: {} (Desktop={}, PC={}, FromCache={})\n\
         Cache Load: {:.2} ms | Index Build: {:.2} ms\n\
         Index Keys: trigram={}, bigram={}, cjk={}, ext={}\n\n",
        stats.total_docs,
        meta.desktop_count,
        meta.pc_count,
        meta.from_cache,
        meta.cache_load_ms,
        meta.index_build_ms,
        stats.trigram_keys,
        stats.bigram_keys,
        stats.cjk_keys,
        stats.ext_keys
    ));
    report.push_str(&format!(
        "{:<12} | {:>9} | {:>10} | {:>8} | {:>9} | {:>6} | {}\n",
        "Query", "V2 (us)", "V1 (us)", "Speedup", "Pruned", "Hits", "Top Match"
    ));
    report.push_str(&"-".repeat(86));
    report.push('\n');

    let mut sum_speedup = 0.0f32;
    let mut sum_v2_us = 0u64;
    let mut sum_v1_us = 0u64;
    for r in &rows {
        sum_speedup += r.speedup;
        sum_v2_us += r.v2_us;
        sum_v1_us += r.v1_us;
        report.push_str(&format!(
            "{:<12} | {:>9} | {:>10} | {:>7.1}x | {:>8.2}% | {:>6} | {}\n",
            r.query, r.v2_us, r.v1_us, r.speedup, r.pruned_pct, r.v2_hits, r.top_name
        ));
    }
    let avg_speedup = if rows.is_empty() {
        0.0
    } else {
        sum_speedup / rows.len() as f32
    };
    let avg_v2_us = sum_v2_us as f64 / rows.len().max(1) as f64;
    let avg_v1_ms = (sum_v1_us as f64 / rows.len().max(1) as f64) / 1000.0;
    report.push_str(&format!(
        "\nSummary: Avg V2 = {:.1} us ({:.3} ms) | Avg V1 = {:.2} ms | Avg Speedup = {:.1}x\n",
        avg_v2_us,
        avg_v2_us / 1000.0,
        avg_v1_ms,
        avg_speedup
    ));

    if let Some(p) = out_path {
        let _ = std::fs::write(p, &report);
    } else {
        print!("{report}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        let out_path = args
            .windows(2)
            .find(|w| w[0] == "--bench-out")
            .map(|w| PathBuf::from(&w[1]));
        run_bench_cli(out_path);
        return;
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = OleInitialize(None);
    }

    if let Err(err) = kori_ui::run_search_demo() {
        eprintln!("Kori search demo failed: {err}");
    }

    unsafe {
        OleUninitialize();
    }
}
