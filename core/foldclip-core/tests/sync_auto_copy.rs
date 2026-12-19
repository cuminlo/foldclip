//! Integration tests for `SyncAutoCopyCandidate` emission boundaries and ordering.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use foldclip_core::{
    write_text_history_clip, ClipKind, ClipWriteOutcome, CoreEvent, CoreEventListener,
    ExternalImportClip, ExternalImportClipPayload, ExternalImportRequest, FoldclipEngine,
    SidecarOption, SyncConfig, SyncFolder, WriteClipOptions,
};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;
const WAIT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct RecordingListener {
    events: Mutex<Vec<CoreEvent>>,
}

impl CoreEventListener for RecordingListener {
    fn on_event(&self, event: CoreEvent) {
        self.events.lock().expect("lock events").push(event);
    }
}

impl RecordingListener {
    fn clear(&self) {
        self.events.lock().expect("lock events").clear();
    }

    fn snapshot(&self) -> Vec<CoreEvent> {
        self.events.lock().expect("lock events").clone()
    }

    fn candidate_count(&self) -> usize {
        self.snapshot()
            .iter()
            .filter(|event| matches!(event, CoreEvent::SyncAutoCopyCandidate { .. }))
            .count()
    }

    fn wait_for_candidate(&self) -> CoreEvent {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            if let Some(candidate) = self
                .snapshot()
                .into_iter()
                .find(|event| matches!(event, CoreEvent::SyncAutoCopyCandidate { .. }))
            {
                return candidate;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for SyncAutoCopyCandidate; events: {:?}",
                self.snapshot()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn setup_engine() -> (
    TempDir,
    TempDir,
    SyncFolder,
    Arc<RecordingListener>,
    FoldclipEngine,
) {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let recorder = Arc::new(RecordingListener::default());
    let listener: Arc<dyn CoreEventListener> = recorder.clone();
    let engine =
        FoldclipEngine::open(sync_temp.path(), cache_temp.path(), listener).expect("open engine");
    (sync_temp, cache_temp, folder, recorder, engine)
}

fn external_text_write(folder: &SyncFolder, text: &str, created_at_ms: i64) -> String {
    let options = WriteClipOptions {
        created_at_ms: Some(created_at_ms),
        sidecar: SidecarOption::Disabled,
    };
    match write_text_history_clip(folder, &SyncConfig::default(), text, &options)
        .expect("write external history clip")
    {
        ClipWriteOutcome::Written(written) => written.relative_path,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    }
}

#[test]
fn startup_baseline_is_silent_but_later_external_clip_emits_candidate() {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let existing_path = external_text_write(&folder, "existing synced clip", BASE_TS_MS);

    let recorder = Arc::new(RecordingListener::default());
    let listener: Arc<dyn CoreEventListener> = recorder.clone();
    let engine =
        FoldclipEngine::open(sync_temp.path(), cache_temp.path(), listener).expect("open engine");

    let baseline = recorder.snapshot();
    assert!(
        baseline
            .iter()
            .any(|event| matches!(event, CoreEvent::HistoryChanged { added: 1, .. })),
        "expected baseline HistoryChanged, got {baseline:?}"
    );
    assert_eq!(recorder.candidate_count(), 0, "baseline: {baseline:?}");
    assert!(
        !existing_path.is_empty(),
        "existing path should be tracked by baseline"
    );
    recorder.clear();

    let new_path = external_text_write(&folder, "new synced clip", BASE_TS_MS + 2000);
    let candidate = recorder.wait_for_candidate();
    assert_eq!(
        candidate,
        CoreEvent::SyncAutoCopyCandidate {
            relative_path: new_path,
            created_at_ms: BASE_TS_MS + 2000,
            kind: ClipKind::Text,
        }
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        recorder.candidate_count(),
        1,
        "idle reconcile must not duplicate candidate: {:?}",
        recorder.snapshot()
    );

    drop(engine);
}

#[test]
fn manual_reconcile_emits_candidate_but_local_writes_imports_and_deletes_do_not() {
    let (_sync_temp, _cache_temp, folder, recorder, engine) = setup_engine();
    recorder.clear();

    let external_path = external_text_write(&folder, "manual reconcile clip", BASE_TS_MS + 1000);
    engine.reconcile().expect("manual reconcile");
    let candidate = recorder.wait_for_candidate();
    assert_eq!(
        candidate,
        CoreEvent::SyncAutoCopyCandidate {
            relative_path: external_path,
            created_at_ms: BASE_TS_MS + 1000,
            kind: ClipKind::Text,
        }
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        recorder.candidate_count(),
        1,
        "manual + watcher reconciling same addition must emit once: {:?}",
        recorder.snapshot()
    );
    recorder.clear();

    let local = engine
        .write_text_clip(
            "local capture",
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 2000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write local text");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        matches!(local, ClipWriteOutcome::Written(_)),
        "expected local write to succeed"
    );
    assert_eq!(
        recorder.candidate_count(),
        0,
        "local capture must not emit candidate: {:?}",
        recorder.snapshot()
    );
    recorder.clear();

    let import_request = ExternalImportRequest {
        clips: vec![ExternalImportClip {
            zone: foldclip_core::ClipZone::History,
            payload: ExternalImportClipPayload::Text("imported clip".to_owned()),
            created_at_ms: Some(BASE_TS_MS + 3000),
            sidecar: SidecarOption::Disabled,
        }],
        snippet_groups: Vec::new(),
        clipy_snippets_xml: None,
    };
    let report = engine
        .import_external_batch(&import_request)
        .expect("import external batch");
    assert_eq!(report.history_clips_imported, 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        recorder.candidate_count(),
        0,
        "external import finish must not emit candidate: {:?}",
        recorder.snapshot()
    );
    recorder.clear();

    let written = match engine
        .write_text_clip(
            "pin and delete target",
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 4000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write local text 2")
    {
        ClipWriteOutcome::Written(written) => written,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    };
    recorder.clear();

    let pinned = engine.pin_clip(&written.relative_path).expect("pin clip");
    assert_eq!(
        engine
            .unpin_clip(&pinned.to_relative_path)
            .expect("unpin clip")
            .to_relative_path,
        written.relative_path
    );
    engine
        .delete_clip(&written.relative_path)
        .expect("delete clip");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        recorder.candidate_count(),
        0,
        "pin/unpin/delete must not emit candidate: {:?}",
        recorder.snapshot()
    );
    recorder.clear();

    engine.clear_history().expect("clear history");
    engine.run_gc().expect("run gc");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        recorder.candidate_count(),
        0,
        "clear history and GC must not emit candidate: {:?}",
        recorder.snapshot()
    );
}

#[test]
fn batch_with_multiple_external_additions_emits_only_newest() {
    let (_sync_temp, _cache_temp, folder, recorder, engine) = setup_engine();
    recorder.clear();

    let older_path = external_text_write(&folder, "older batch clip", BASE_TS_MS + 1000);
    let newer_path = external_text_write(&folder, "newer batch clip", BASE_TS_MS + 2000);
    assert_ne!(older_path, newer_path);
    engine.reconcile().expect("manual reconcile");

    let candidate = recorder.wait_for_candidate();
    assert_eq!(
        candidate,
        CoreEvent::SyncAutoCopyCandidate {
            relative_path: newer_path,
            created_at_ms: BASE_TS_MS + 2000,
            kind: ClipKind::Text,
        }
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        recorder.candidate_count(),
        1,
        "multi-add batch must emit only the newest candidate: {:?}",
        recorder.snapshot()
    );
}

#[test]
fn system_generated_local_file_clip_suppresses_older_external_candidate() {
    let (_sync_temp, _cache_temp, folder, recorder, engine) = setup_engine();
    recorder.clear();

    engine
        .write_file_clip(
            &["/tmp/foldclip-sync-auto-copy-test.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 5000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write local file clip");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(recorder.candidate_count(), 0);
    recorder.clear();

    let _older_path = external_text_write(&folder, "older backfilled clip", BASE_TS_MS + 1000);
    engine.reconcile().expect("manual reconcile");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        recorder
            .snapshot()
            .iter()
            .any(|event| matches!(event, CoreEvent::HistoryChanged { added: 1, .. })),
        "expected external addition history event: {:?}",
        recorder.snapshot()
    );
    assert_eq!(
        recorder.candidate_count(),
        0,
        "older external clip must be suppressed by newer local file clip: {:?}",
        recorder.snapshot()
    );
}
