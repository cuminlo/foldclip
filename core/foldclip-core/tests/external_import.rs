//! Integration tests for `foldclip_core::external_import` batch import and Clipy XML parsing.

use std::fs;

use foldclip_core::{
    create_snippet, create_snippet_group, import_external_batch, load_clip_image, load_clip_text,
    parse_clipy_snippets_xml, read_sidecar, scan_clips, scan_snippets, write_text_history_clip,
    ClipOrigin, ClipZone, CreateSnippetGroupRequest, CreateSnippetRequest, ExternalImportClip,
    ExternalImportClipPayload, ExternalImportRequest, ExternalImportSession, ExternalImportSnippet,
    ExternalImportSnippetGroup, FoldclipError, SidecarOption, SyncConfig, SyncFolder,
    WriteClipOptions,
};
use tempfile::TempDir;

const BASE_MS: i64 = 1_700_000_000_000;

const SAMPLE_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 184, 163, 161, 1, 0, 3, 16,
    1, 45, 46, 142, 37, 218, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn parse_clipy_xml_handles_cdata_entities_self_closing_and_preserves_whitespace() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<folders>
  <folder>
    <title>开发 &amp; 脚本</title>
    <snippets>
      <snippet>
        <title>带缩进模板</title>
        <content>  line one
	line two
  </content>
      </snippet>
      <snippet>
        <title>CDATA 片段</title>
        <content><![CDATA[  raw <xml> & "quotes"  ]]></content>
      </snippet>
      <snippet>
        <title>空正文</title>
        <content/>
      </snippet>
    </snippets>
  </folder>
  <folder>
    <title>空分组</title>
    <snippets/>
  </folder>
</folders>"#;

    let groups = parse_clipy_snippets_xml(xml).expect("valid Clipy XML");
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, "开发 & 脚本");
    assert_eq!(groups[0].order, Some(1));
    assert!(groups[0].enabled);
    assert_eq!(groups[0].snippets.len(), 3);
    assert_eq!(groups[0].snippets[0].title, "带缩进模板");
    assert_eq!(groups[0].snippets[0].body, "  line one\n\tline two\n  ");
    assert_eq!(groups[0].snippets[0].order, Some(1));
    assert_eq!(groups[0].snippets[1].title, "CDATA 片段");
    assert_eq!(groups[0].snippets[1].body, "  raw <xml> & \"quotes\"  ");
    assert_eq!(groups[0].snippets[1].order, Some(2));
    assert_eq!(groups[0].snippets[2].title, "空正文");
    assert_eq!(groups[0].snippets[2].body, "");
    assert_eq!(groups[1].name, "空分组");
    assert!(groups[1].snippets.is_empty());
}

#[test]
fn import_external_batch_writes_clips_sidecars_and_deduplicates_across_zones() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let mut config = SyncConfig::default();
    config.history.max_text_size_mb = 1;

    write_text_history_clip(
        &folder,
        &config,
        "already in history",
        &WriteClipOptions {
            created_at_ms: Some(BASE_MS - 10_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("seed existing clip");

    let oversized = "x".repeat(2 * 1024 * 1024);
    let request = ExternalImportRequest {
        clips: vec![
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("already in history".to_owned()),
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Disabled,
            },
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("imported history".to_owned()),
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.apple.Terminal".to_owned()),
                    source_app_name: Some("Terminal".to_owned()),
                    device: None,
                }),
            },
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("imported history".to_owned()),
                created_at_ms: Some(BASE_MS + 2_000),
                sidecar: SidecarOption::Disabled,
            },
            ExternalImportClip {
                zone: ClipZone::Pinned,
                payload: ExternalImportClipPayload::Image(SAMPLE_PNG.to_vec()),
                created_at_ms: Some(BASE_MS + 3_000),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.apple.Preview".to_owned()),
                    source_app_name: None,
                    device: Some("Mac".to_owned()),
                }),
            },
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text(oversized),
                created_at_ms: Some(BASE_MS + 4_000),
                sidecar: SidecarOption::Disabled,
            },
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Image(b"not a png".to_vec()),
                created_at_ms: Some(BASE_MS + 5_000),
                sidecar: SidecarOption::Disabled,
            },
            ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("negative ts".to_owned()),
                created_at_ms: Some(-42),
                sidecar: SidecarOption::Disabled,
            },
        ],
        snippet_groups: Vec::new(),
        clipy_snippets_xml: None,
    };

    let execution = import_external_batch(&folder, &config, &request).expect("batch import");
    assert_eq!(execution.report.history_clips_imported, 1);
    assert_eq!(execution.report.pinned_clips_imported, 1);
    assert_eq!(execution.report.clips_deduplicated, 2);
    assert_eq!(execution.report.clips_skipped, 3);
    assert_eq!(execution.written_relative_paths.len(), 4);

    let scanned = scan_clips(&folder, &config).expect("scan clips");
    assert_eq!(scanned.clips.len(), 3);

    let history_clip = scanned
        .clips
        .iter()
        .find(|clip| clip.zone == ClipZone::History && clip.created_at_ms == BASE_MS + 1_000)
        .expect("imported history clip");
    assert_eq!(
        load_clip_text(&folder, &config, &history_clip.relative_path).expect("load history text"),
        "imported history"
    );
    let history_sidecar = history_clip
        .sidecar_relative_path
        .as_deref()
        .expect("history sidecar");
    let parsed_sidecar = read_sidecar(&folder.root().join(history_sidecar)).expect("read sidecar");
    assert_eq!(
        parsed_sidecar.source_app.as_deref(),
        Some("com.apple.Terminal")
    );
    assert_eq!(parsed_sidecar.source_app_name.as_deref(), Some("Terminal"));
    assert_eq!(parsed_sidecar.created_at_ms, BASE_MS + 1_000);

    let pinned_clip = scanned
        .clips
        .iter()
        .find(|clip| clip.zone == ClipZone::Pinned)
        .expect("imported pinned clip");
    assert_eq!(pinned_clip.created_at_ms, BASE_MS + 3_000);
    assert_eq!(
        load_clip_image(&folder, &config, &pinned_clip.relative_path).expect("load pinned image"),
        SAMPLE_PNG
    );
}

#[test]
fn import_external_batch_merges_groups_deduplicates_and_suffixes_colliding_snippets() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let existing_group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "工作".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create existing group");

    create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: existing_group.id.clone(),
            title: "签名".to_owned(),
            body: "旧签名".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create existing snippet 1");

    create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: existing_group.id,
            title: "问候".to_owned(),
            body: "你好，很高兴联系你！".to_owned(),
            order: Some(2),
            enabled: true,
        },
    )
    .expect("create existing snippet 2");

    let xml = r#"<folders>
  <folder>
    <title>工作</title>
    <snippets>
      <snippet>
        <title>问候</title>
        <content>你好，很高兴联系你！</content>
      </snippet>
      <snippet>
        <title>签名</title>
        <content>  新签名内容  </content>
      </snippet>
      <snippet>
        <title>签名</title>
        <content>第三个签名</content>
      </snippet>
    </snippets>
  </folder>
  <folder>
    <title>个人</title>
    <snippets>
      <snippet>
        <title>地址</title>
        <content>上海市</content>
      </snippet>
    </snippets>
  </folder>
</folders>"#;

    let request = ExternalImportRequest {
        clips: Vec::new(),
        snippet_groups: vec![ExternalImportSnippetGroup {
            name: "   ".to_owned(),
            order: None,
            enabled: true,
            snippets: vec![ExternalImportSnippet {
                title: "Ignored".to_owned(),
                body: "Body".to_owned(),
                order: Some(1),
                enabled: true,
            }],
        }],
        clipy_snippets_xml: Some(xml.to_owned()),
    };

    let first_run = import_external_batch(&folder, &config, &request).expect("first import");
    assert_eq!(first_run.report.snippet_groups_created, 1);
    assert_eq!(first_run.report.snippet_groups_merged, 1);
    assert_eq!(first_run.report.snippets_imported, 3);
    assert_eq!(first_run.report.snippets_deduplicated, 1);
    assert_eq!(first_run.report.snippets_skipped, 1);

    let catalog = scan_snippets(&folder).expect("scan snippets");
    assert_eq!(catalog.groups.len(), 2);
    let work_snippets: Vec<_> = catalog
        .snippets
        .iter()
        .filter(|s| s.summary.group_name == "工作")
        .collect();
    assert_eq!(work_snippets.len(), 4);
    assert!(work_snippets
        .iter()
        .any(|s| s.summary.title == "签名 (2)" && s.body == "  新签名内容  "));
    assert!(work_snippets
        .iter()
        .any(|s| s.summary.title == "签名 (3)" && s.body == "第三个签名"));

    // Re-running the same XML import is idempotent and deduplicates suffixed titles too.
    let second_run = import_external_batch(
        &folder,
        &config,
        &ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some(xml.to_owned()),
        },
    )
    .expect("second import");
    assert_eq!(second_run.report.snippet_groups_created, 0);
    assert_eq!(second_run.report.snippet_groups_merged, 2);
    assert_eq!(second_run.report.snippets_imported, 0);
    assert_eq!(second_run.report.snippets_deduplicated, 4);
}

#[test]
fn pinned_clip_is_not_dropped_when_identical_payload_exists_in_history() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    write_text_history_clip(
        &folder,
        &config,
        "shared payload",
        &WriteClipOptions {
            created_at_ms: Some(BASE_MS),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("seed history clip");

    let execution = import_external_batch(
        &folder,
        &config,
        &ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::Pinned,
                payload: ExternalImportClipPayload::Text("shared payload".to_owned()),
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        },
    )
    .expect("import pinned clip");

    assert_eq!(execution.report.pinned_clips_imported, 1);
    assert_eq!(execution.report.clips_deduplicated, 0);

    // Importing the same pinned payload again deduplicates it.
    let second = import_external_batch(
        &folder,
        &config,
        &ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::Pinned,
                payload: ExternalImportClipPayload::Text("shared payload".to_owned()),
                created_at_ms: Some(BASE_MS + 2_000),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        },
    )
    .expect("re-import pinned clip");
    assert_eq!(second.report.pinned_clips_imported, 0);
    assert_eq!(second.report.clips_deduplicated, 1);
}

#[test]
fn snippet_body_resembling_whitelisted_frontmatter_roundtrips_idempotently() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let xml = r#"<folders>
  <folder>
    <title>YAML</title>
    <snippets>
      <snippet>
        <title>Template</title>
        <content>---
title: Inner
order: 99
---
actual body
</content>
      </snippet>
    </snippets>
  </folder>
</folders>"#;

    let first = import_external_batch(
        &folder,
        &config,
        &ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some(xml.to_owned()),
        },
    )
    .expect("first import");
    assert_eq!(first.report.snippets_imported, 1);

    let catalog = scan_snippets(&folder).expect("scan snippets");
    assert_eq!(catalog.snippets.len(), 1);
    assert_eq!(catalog.snippets[0].summary.title, "Template");
    assert_eq!(
        catalog.snippets[0].body,
        "---\ntitle: Inner\norder: 99\n---\nactual body\n"
    );

    let second = import_external_batch(
        &folder,
        &config,
        &ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some(xml.to_owned()),
        },
    )
    .expect("second import");
    assert_eq!(second.report.snippets_imported, 0);
    assert_eq!(second.report.snippets_deduplicated, 1);
}

#[test]
fn invalid_clipy_xml_aborts_before_writing_any_clips() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let request = ExternalImportRequest {
        clips: vec![ExternalImportClip {
            zone: ClipZone::History,
            payload: ExternalImportClipPayload::Text("should not be written".to_owned()),
            created_at_ms: Some(BASE_MS),
            sidecar: SidecarOption::Disabled,
        }],
        snippet_groups: Vec::new(),
        clipy_snippets_xml: Some("<folders><folder><title>Broken".to_owned()),
    };

    let err = import_external_batch(&folder, &config, &request).expect_err("malformed XML fails");
    assert!(matches!(err, FoldclipError::InvalidInput(_)));
    assert!(scan_clips(&folder, &config)
        .expect("scan clips")
        .clips
        .is_empty());
    assert!(!fs::read_dir(folder.history_dir())
        .into_iter()
        .flatten()
        .any(|_| true));
}

#[test]
fn external_import_session_deduplicates_clips_and_merges_snippets_across_chunks() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    write_text_history_clip(
        &folder,
        &config,
        "preexisting history",
        &WriteClipOptions {
            created_at_ms: Some(BASE_MS - 5_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("seed existing clip");

    let mut session = ExternalImportSession::new(folder.clone(), config.clone());

    // Chunk 1: one preexisting duplicate, one new history, one new pinned, and one snippet group.
    session
        .import_chunk(&ExternalImportRequest {
            clips: vec![
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("preexisting history".to_owned()),
                    created_at_ms: Some(BASE_MS),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk one history".to_owned()),
                    created_at_ms: Some(BASE_MS + 1_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::Pinned,
                    payload: ExternalImportClipPayload::Text("chunk one pinned".to_owned()),
                    created_at_ms: Some(BASE_MS + 2_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: vec![ExternalImportSnippetGroup {
                name: "Shared".to_owned(),
                order: Some(1),
                enabled: true,
                snippets: vec![ExternalImportSnippet {
                    title: "Greeting".to_owned(),
                    body: "Hello v1".to_owned(),
                    order: Some(1),
                    enabled: true,
                }],
            }],
            clipy_snippets_xml: None,
        })
        .expect("chunk 1 succeeds");

    // Chunk 2: duplicates chunk 1 history, duplicates chunk 1 pinned as history (cross-zone),
    // adds one new image clip, and merges into "Shared" snippet group with duplicate + colliding title.
    session
        .import_chunk(&ExternalImportRequest {
            clips: vec![
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk one history".to_owned()),
                    created_at_ms: Some(BASE_MS + 3_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk one pinned".to_owned()),
                    created_at_ms: Some(BASE_MS + 4_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Image(SAMPLE_PNG.to_vec()),
                    created_at_ms: Some(BASE_MS + 5_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: vec![ExternalImportSnippetGroup {
                name: "Shared".to_owned(),
                order: Some(2),
                enabled: true,
                snippets: vec![
                    ExternalImportSnippet {
                        title: "Greeting".to_owned(),
                        body: "Hello v1".to_owned(),
                        order: Some(1),
                        enabled: true,
                    },
                    ExternalImportSnippet {
                        title: "Greeting".to_owned(),
                        body: "Hello v2".to_owned(),
                        order: Some(2),
                        enabled: true,
                    },
                ],
            }],
            clipy_snippets_xml: None,
        })
        .expect("chunk 2 succeeds");

    let execution = session.into_execution();
    assert_eq!(execution.report.history_clips_imported, 2);
    assert_eq!(execution.report.pinned_clips_imported, 1);
    assert_eq!(execution.report.clips_deduplicated, 3);
    assert_eq!(execution.report.clips_skipped, 0);
    assert_eq!(execution.report.snippet_groups_created, 1);
    assert_eq!(execution.report.snippet_groups_merged, 1);
    assert_eq!(execution.report.snippets_imported, 2);
    assert_eq!(execution.report.snippets_deduplicated, 1);

    let scanned = scan_clips(&folder, &config).expect("scan clips");
    assert_eq!(scanned.clips.len(), 4);
    let catalog = scan_snippets(&folder).expect("scan snippets");
    assert_eq!(catalog.groups.len(), 1);
    assert_eq!(catalog.snippets.len(), 2);
    let titles: Vec<&str> = catalog
        .snippets
        .iter()
        .map(|s| s.summary.title.as_str())
        .collect();
    assert!(titles.contains(&"Greeting"));
    assert!(titles.contains(&"Greeting (2)"));
}

#[test]
fn external_import_session_preserves_prior_chunks_when_later_chunk_fails() {
    let temp = TempDir::new().expect("temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let mut session = ExternalImportSession::new(folder.clone(), config.clone());
    session
        .import_chunk(&ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("persisted before error".to_owned()),
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        })
        .expect("chunk 1 succeeds");

    let err = session
        .import_chunk(&ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text(
                    "should not write in failing chunk".to_owned(),
                ),
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some("<folders><unclosed>".to_owned()),
        })
        .expect_err("chunk 2 malformed XML fails");
    assert!(matches!(err, FoldclipError::InvalidInput(_)));

    assert_eq!(session.report().history_clips_imported, 1);
    assert_eq!(session.written_relative_paths().len(), 1);
    let scanned = scan_clips(&folder, &config).expect("scan clips");
    assert_eq!(scanned.clips.len(), 1);
    assert_eq!(
        load_clip_text(&folder, &config, &scanned.clips[0].relative_path).expect("load text"),
        "persisted before error"
    );
}
