//! Guard benchmarks for the `Local Cache`: they run as an ordinary test so CI catches
//! regressions, and print the measured numbers when run with `-- --nocapture`:
//!
//! ```shell
//! cargo test -p foldclip-core --test benchmarks -- --nocapture
//! ```
//!
//! Both phases live in one test so the RSS reading is not polluted by a second test running
//! in parallel inside the same process, and so the timing and memory numbers describe the
//! same dataset.

use std::process::Command;
use std::time::{Duration, Instant};

use foldclip_core::{
    atomic_write, blake3_hex, history_relative_path, load_clip_text, LocalCache, SearchOptions,
    SearchScope, SyncConfig, SyncFolder,
};
use tempfile::TempDir;

/// Number of `History Clip` files in the benchmark `Sync Folder`.
const CLIP_COUNT: usize = 10_000;
/// Payload per clip; large enough to make preview and search work realistic, small enough to
/// stay fully indexed by FTS5.
const CLIP_BYTES: usize = 4 * 1024;
/// Filler words for the payload; the `clip <n>` prefix keeps every clip searchable and unique.
const FILLER: &str = "lorem ipsum dolor sit amet ";
/// Timing guard per `History Clip` for a no-change `Reconcile`: one stat per file plus
/// path allocation dominates, so cost is linear in `CLIP_COUNT`. CI measures ≈10.4 µs
/// per clip at 10 000 clips; 15 µs keeps headroom while a per-file regression (an extra
/// read or parse per clip) doubles it and fails.
const RECONCILE_BUDGET_PER_FILE: Duration = Duration::from_micros(15);
/// 捕获分配失控，不是产品承诺：仅用于发现基准测试中的异常内存分配。
const MEMORY_GUARD_BYTES: u64 = 512 * 1024 * 1024;
/// Base fixture timestamp (2023-11-14T22:13:20Z); fixtures step by one second.
const BASE_MS: i64 = 1_700_000_000_000;

fn benchmark_folder(clip_count: usize) -> (TempDir, TempDir, SyncFolder) {
    let sync = TempDir::new().expect("sync temp dir");
    let cache = TempDir::new().expect("cache temp dir");
    let folder = SyncFolder::init(sync.path()).expect("init sync folder");
    let filler = FILLER.repeat(CLIP_BYTES / FILLER.len() + 1);
    for index in 0..clip_count {
        let mut text = format!("clip {index} ");
        text.push_str(&filler);
        text.truncate(CLIP_BYTES);
        assert_eq!(text.len(), CLIP_BYTES);
        let relative = history_relative_path(
            BASE_MS + index as i64 * 1_000,
            &blake3_hex(text.as_bytes()),
            "txt",
        )
        .expect("history relative path");
        atomic_write(&folder.root().join(relative), text.as_bytes()).expect("write fixture");
    }
    (sync, cache, folder)
}

/// Resident set size of this process in bytes, read through `ps` (KiB on Linux and macOS).
fn resident_bytes() -> u64 {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("run ps");
    let kib: u64 = String::from_utf8(output.stdout)
        .expect("ps output is UTF-8")
        .trim()
        .parse()
        .expect("ps prints the RSS in KiB");
    kib * 1024
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

#[test]
fn reconcile_and_query_guards() {
    let (_sync, _cache, folder) = benchmark_folder(CLIP_COUNT);
    let config = SyncConfig::default();
    let mut cache = LocalCache::open(&folder, _cache.path()).expect("open local cache");
    let initial = cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    assert_eq!(initial.clips_added, CLIP_COUNT);

    // One warm-up run, then timed runs; the median is reported so a single scheduler hiccup
    // cannot fail the limit.
    cache
        .reconcile(&folder, &config)
        .expect("warm-up reconcile");
    let mut samples: Vec<Duration> = Vec::with_capacity(15);
    for _ in 0..15 {
        let start = Instant::now();
        let report = cache
            .reconcile(&folder, &config)
            .expect("no-change reconcile");
        samples.push(start.elapsed());
        assert_eq!(report.clips_added, 0);
        assert_eq!(report.clips_updated, 0);
        assert_eq!(report.clips_removed, 0);
        assert_eq!(report.clips_unchanged, CLIP_COUNT);
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    let budget = RECONCILE_BUDGET_PER_FILE * u32::try_from(CLIP_COUNT).expect("clip count fits");
    println!(
        "no-change reconcile of {CLIP_COUNT} files: median {:.2} ms (min {:.2}, max {:.2}) over {} runs; limit {:.0} ms",
        median.as_secs_f64() * 1000.0,
        samples[0].as_secs_f64() * 1000.0,
        samples[samples.len() - 1].as_secs_f64() * 1000.0,
        samples.len(),
        budget.as_secs_f64() * 1000.0,
    );
    assert!(
        median < budget,
        "no-change reconcile of {CLIP_COUNT} files took {median:?} (median), limit {budget:?}"
    );

    let after_reconcile = resident_bytes();
    // The heaviest client paths: the panel overview, a search returning every clip, and
    // loading every full payload (what a "select all → copy" would do).
    let mut results = None;
    for _ in 0..20 {
        let overview = cache
            .query_history_overview(&config.display)
            .expect("history overview");
        assert_eq!(overview.visible_history.len(), 10);
        results = Some(
            cache
                .search(
                    "clip",
                    SearchOptions {
                        scope: SearchScope::ClipsAndSnippets,
                        limit: CLIP_COUNT,
                    },
                )
                .expect("search"),
        );
    }
    let clips = results.expect("search ran").clips;
    assert_eq!(clips.len(), CLIP_COUNT);
    for clip in &clips {
        let text = load_clip_text(&folder, &config, &clip.relative_path).expect("load clip text");
        assert_eq!(text.len(), CLIP_BYTES);
    }
    let stats = cache.stats().expect("stats");
    assert_eq!(stats.history_count, CLIP_COUNT);
    let after_queries = resident_bytes();
    cache.trim_memory().expect("trim memory");
    let after_trim = resident_bytes();

    println!(
        "{CLIP_COUNT}-clip dataset ({:.1} MB on disk): RSS {:.1} MB after reconcile, {:.1} MB after 20 overview + full search rounds and loading every payload, {:.1} MB after trim_memory; guard {:.0} MB",
        (CLIP_COUNT * CLIP_BYTES) as f64 / (1024.0 * 1024.0),
        megabytes(after_reconcile),
        megabytes(after_queries),
        megabytes(after_trim),
        megabytes(MEMORY_GUARD_BYTES),
    );
    assert!(
        after_queries < MEMORY_GUARD_BYTES,
        "queries over {CLIP_COUNT} clips pushed RSS to {:.1} MB, guard {:.0} MB",
        megabytes(after_queries),
        megabytes(MEMORY_GUARD_BYTES)
    );

    let mut gc_config = config;
    gc_config.history.max_items = u32::try_from(CLIP_COUNT - 100).expect("gc limit fits u32");
    gc_config.history.max_age_days = 0;
    let gc_start = Instant::now();
    let gc_report = cache
        .run_gc_at(
            &folder,
            &gc_config,
            BASE_MS + i64::try_from(CLIP_COUNT).expect("count fits i64") * 1_000 + 1_000,
        )
        .expect("gc 100 of 10000 clips");
    let gc_elapsed = gc_start.elapsed();
    assert_eq!(gc_report.clips_removed, 100);
    println!(
        "index-based gc (removing 100 of {CLIP_COUNT} clips): {:.2} ms",
        gc_elapsed.as_secs_f64() * 1000.0
    );
}
