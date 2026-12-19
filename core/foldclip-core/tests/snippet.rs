//! Integration tests for `foldclip_core::snippet` frontmatter parsing, scanning, and CRUD.

use std::fs;

use foldclip_core::{
    atomic_write, create_snippet, create_snippet_group, delete_snippet, delete_snippet_group,
    list_snippet_groups, list_snippets, move_snippet, move_snippet_group, parse_snippet_content,
    read_snippet, render_snippet_content, scan_snippets, update_snippet, update_snippet_group,
    write_folder_metadata, CreateSnippetGroupRequest, CreateSnippetRequest, FoldclipError,
    OrderUpdate, SnippetFrontmatter, SnippetGroupMetadata, SnippetGroupMove, SnippetMove,
    SnippetRenderInput, SnippetWarningKind, SyncFolder, UpdateSnippetGroupRequest,
    UpdateSnippetRequest, DEFAULT_SORT_ORDER, FOLDER_META_FILE_NAME, PLACEHOLDER_SNIPPET_TITLE,
    UNCATEGORIZED_GROUP_ID, UNCATEGORIZED_GROUP_NAME,
};
use tempfile::TempDir;

#[test]
fn parse_whitelisted_frontmatter_strips_metadata_and_keeps_exact_body() {
    let raw = "\
---
title: Git 强制同步远程分支
order: 20
enabled: true
foldclip:
  pinned_hint: false
---
git fetch --all && git reset --hard origin/main
echo {{date}}
";
    let parsed = parse_snippet_content(raw);
    let fm = parsed.frontmatter.expect("frontmatter should be parsed");
    assert_eq!(fm.title.as_deref(), Some("Git 强制同步远程分支"));
    assert_eq!(fm.order, Some(20));
    assert_eq!(fm.enabled, Some(true));
    assert!(fm.foldclip_yaml.is_some());
    assert_eq!(
        parsed.body,
        "git fetch --all && git reset --hard origin/main\necho {{date}}\n"
    );
}

#[test]
fn parse_whitelisted_frontmatter_supports_crlf_and_leading_blank_line_in_body() {
    let raw = "---\r\ntitle: Hello\r\n---\r\n\r\nbody line\r\n";
    let parsed = parse_snippet_content(raw);
    assert_eq!(
        parsed.frontmatter,
        Some(SnippetFrontmatter {
            title: Some("Hello".to_owned()),
            order: None,
            enabled: None,
            foldclip_yaml: None,
        })
    );
    assert_eq!(parsed.body, "\r\nbody line\r\n");
}

#[test]
fn parse_non_whitelisted_frontmatter_keeps_entire_markdown_template_verbatim() {
    let raw = "\
---
title: Weekly Report
author: Alice
tags:
  - engineering
date: 2026-12-15
---
# Weekly Report
Content here.
";
    let parsed = parse_snippet_content(raw);
    assert_eq!(parsed.frontmatter, None);
    assert_eq!(parsed.body, raw);
}

#[test]
fn parse_plain_horizontal_rules_and_invalid_delimiters_stay_verbatim() {
    for raw in [
        "---\n",
        "---\n---\n",
        "---\nJust a markdown section\n---\nMore text\n",
        " ---\ntitle: Indented\n---\nbody\n",
        "---\ntitle: Unclosed\nbody\n",
        "---\n- item1\n- item2\n---\nbody\n",
        "---\ntitle: 123\n---\nbody\n",
        "---\norder: \"not-an-int\"\n---\nbody\n",
        "---\nenabled: \"yes\"\n---\nbody\n",
        "---\ntitle: [broken\n---\nbody\n",
    ] {
        let parsed = parse_snippet_content(raw);
        assert_eq!(parsed.frontmatter, None, "input {raw:?}");
        assert_eq!(parsed.body, raw, "input {raw:?}");
    }
}

#[test]
fn render_snippet_restraint_rule_omits_frontmatter_when_redundant() {
    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: "01_个人邮箱.md",
        title: "个人邮箱",
        order: Some(1),
        enabled: true,
        foldclip_yaml: None,
        body: "me@example.com\n",
    });
    assert_eq!(rendered, "me@example.com\n");

    let rendered_unordered = render_snippet_content(&SnippetRenderInput {
        filename: "email.md",
        title: "email",
        order: None,
        enabled: true,
        foldclip_yaml: None,
        body: "---\nauthor: Bob\n---\nhello",
    });
    assert_eq!(rendered_unordered, "---\nauthor: Bob\n---\nhello");
}

#[test]
fn render_snippet_writes_minimal_frontmatter_when_needed_and_roundtrips_yaml_scalars() {
    for special_title in ["true: #prod/deploy", "0x10", "0o77", "+.inf", ".NaN"] {
        let rendered = render_snippet_content(&SnippetRenderInput {
            filename: "01_deploy.md",
            title: special_title,
            order: Some(1),
            enabled: false,
            foldclip_yaml: None,
            body: "kubectl apply -f app.yaml\n",
        });
        assert!(rendered.starts_with("---\n"));
        assert!(!rendered.contains("order: 1"));
        assert!(rendered.contains("enabled: false\n"));

        let reparsed = parse_snippet_content(&rendered);
        assert_eq!(
            reparsed.frontmatter,
            Some(SnippetFrontmatter {
                title: Some(special_title.to_owned()),
                order: None,
                enabled: Some(false),
                foldclip_yaml: None,
            }),
            "title {special_title:?}"
        );
        assert_eq!(reparsed.body, "kubectl apply -f app.yaml\n");
    }
}

#[test]
fn render_snippet_never_emits_empty_frontmatter_when_order_cleared_on_prefixed_file() {
    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: "01_email.md",
        title: "email",
        order: None,
        enabled: true,
        foldclip_yaml: None,
        body: "me@example.com\n",
    });
    assert_eq!(rendered, "me@example.com\n");
}

#[test]
fn update_snippet_preserves_foldclip_namespace_and_clears_numeric_prefix_order() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("ops"))
        .expect("create group");

    let rel = format!("{}/01_deploy.md", group.id);
    let raw = "\
---
title: Deploy Prod
foldclip:
  shortcut_hint: p1
---
kubectl apply
";
    atomic_write(&folder.root().join(&rel), raw.as_bytes()).expect("write seed");

    let updated = update_snippet(
        &folder,
        &rel,
        &UpdateSnippetRequest {
            body: Some("helm upgrade\n".to_owned()),
            order: OrderUpdate::Clear,
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("update snippet");

    assert_eq!(updated.summary.order, DEFAULT_SORT_ORDER);
    assert_eq!(updated.summary.title, "Deploy Prod");
    assert_eq!(updated.body, "helm upgrade\n");
    assert_ne!(updated.summary.relative_path, rel);

    let on_disk =
        fs::read_to_string(folder.root().join(&updated.summary.relative_path)).expect("read");
    let reparsed = parse_snippet_content(&on_disk);
    let fm = reparsed.frontmatter.expect("frontmatter preserved");
    assert!(fm.foldclip_yaml.is_some());
}

#[test]
fn update_snippet_renames_placeholder_filename_to_the_first_real_title() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("ops"))
        .expect("create group");

    let first = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, PLACEHOLDER_SNIPPET_TITLE, "hello\n"),
    )
    .expect("create placeholder snippet");
    assert_eq!(
        first.summary.relative_path,
        format!("{}/未命名片段.md", group.id)
    );
    let second = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, PLACEHOLDER_SNIPPET_TITLE, "second\n"),
    )
    .expect("create duplicate placeholder snippet");
    assert_eq!(
        second.summary.relative_path,
        format!("{}/未命名片段-2.md", group.id)
    );

    let updated = update_snippet(
        &folder,
        &first.summary.relative_path,
        &UpdateSnippetRequest {
            title: Some("理解问题1".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename placeholder");

    assert_eq!(
        updated.summary.relative_path,
        format!("{}/理解问题1.md", group.id)
    );
    assert_eq!(updated.summary.title, "理解问题1");
    assert_eq!(updated.body, "hello\n");
    let on_disk = fs::read_to_string(folder.root().join(format!("{}/理解问题1.md", group.id)))
        .expect("read renamed file");
    assert_eq!(on_disk, "hello\n");
    assert!(
        !folder.root().join(&first.summary.relative_path).exists(),
        "old placeholder file must be removed"
    );
    // The sibling placeholder keeps its file until it gets a real title of its own.
    assert!(folder.root().join(&second.summary.relative_path).exists());
}

#[test]
fn update_snippet_renames_the_file_to_follow_every_title_change() {
    // (seeded filename under `snippets/`, saved title, resulting filename, `title:` alias)
    let cases = [
        // Placeholder filenames are the first instance of the rule, not a special case.
        ("未命名片段-2.md", "理解问题1", "理解问题1.md", None),
        ("未命名片段 (2).md", "理解问题1", "理解问题1.md", None),
        ("snippet.md", "理解问题1", "理解问题1.md", None),
        ("snippet-3.txt", "理解问题1", "理解问题1.txt", None),
        ("03_未命名片段.md", "理解问题1", "03_理解问题1.md", None),
        // A file the user named follows its title too (ADR 0007, revised): the explicit order
        // rides along as the `NN_` prefix and the extension is kept.
        ("未命名片段技巧.md", "理解问题1", "理解问题1.md", None),
        (
            "01_工作邮箱.md",
            "工作邮箱（公司）",
            "01_工作邮箱（公司）.md",
            None,
        ),
        ("notes.txt", "Hello", "Hello.txt", None),
        // Renaming to the placeholder title is just another title change.
        ("01_工作邮箱.md", "未命名片段", "01_未命名片段.md", None),
        // Characters a filename cannot carry become `-`; the alias keeps the real title.
        ("notes.md", "a/b", "a-b.md", Some("a/b")),
        // An unchanged title whose filename already expresses it never renames, with or without
        // an explicit order prefix; a stale collision suffix heals once the plain name is free.
        ("01_工作邮箱.md", "工作邮箱", "01_工作邮箱.md", None),
        ("工作邮箱.md", "工作邮箱", "工作邮箱.md", None),
        ("查询-2.md", "查询", "查询.md", None),
        // A target differing from the current name only by letter case keeps the file: on a
        // case-insensitive volume the "renamed" path is the same entry, so deleting the old
        // name would delete the body. Any script, not just ASCII.
        ("snippet.md", "Snippet", "snippet.md", Some("Snippet")),
        ("03_snippet.md", "SNIPPET", "03_snippet.md", Some("SNIPPET")),
        ("Work.md", "work", "Work.md", Some("work")),
        ("Дома.md", "дома", "Дома.md", Some("дома")),
        ("Éclair.md", "éclair", "Éclair.md", Some("éclair")),
    ];

    for (seed, title, expected, alias) in cases {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let rel = format!("snippets/{seed}");
        atomic_write(&folder.root().join(&rel), b"body\n").expect("write seed");

        let updated = update_snippet(
            &folder,
            &rel,
            &UpdateSnippetRequest {
                title: Some(title.to_owned()),
                ..UpdateSnippetRequest::new()
            },
        )
        .expect("update snippet");

        let expected_rel = format!("snippets/{expected}");
        assert_eq!(updated.summary.relative_path, expected_rel, "{seed}");
        assert_eq!(updated.summary.title, title, "{seed}");
        let on_disk = fs::read_to_string(folder.root().join(&expected_rel)).expect("read result");
        assert_eq!(parse_snippet_content(&on_disk).body, "body\n", "{seed}");
        assert_eq!(
            parse_snippet_content(&on_disk)
                .frontmatter
                .and_then(|fm| fm.title)
                .as_deref(),
            alias,
            "{seed}: {on_disk}"
        );
        if seed == expected {
            assert!(folder.root().join(&rel).exists(), "{seed}");
        } else {
            assert!(!folder.root().join(&rel).exists(), "{seed}");
        }
    }
}

#[test]
fn update_snippet_rename_uses_allocator_for_collisions() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let dir = folder.snippets_dir();
    atomic_write(&dir.join("理解问题1.md"), b"existing\n").expect("write collision");
    atomic_write(&dir.join("查询.md"), b"mine\n").expect("write seed");

    // A taken name gets the allocator's `-2` suffix and keeps the title as a Frontmatter alias.
    let collided = update_snippet(
        &folder,
        "snippets/查询.md",
        &UpdateSnippetRequest {
            title: Some("理解问题1".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename into collision");
    assert_eq!(collided.summary.relative_path, "snippets/理解问题1-2.md");
    assert_eq!(collided.summary.title, "理解问题1");
    let on_disk = fs::read_to_string(dir.join("理解问题1-2.md")).expect("read");
    assert_eq!(
        parse_snippet_content(&on_disk)
            .frontmatter
            .and_then(|fm| fm.title)
            .as_deref(),
        Some("理解问题1")
    );
    assert_eq!(parse_snippet_content(&on_disk).body, "mine\n");
    assert_eq!(
        fs::read_to_string(dir.join("理解问题1.md")).expect("read existing"),
        "existing\n"
    );
    assert!(!dir.join("查询.md").exists());

    // Re-saving the same title while the collision stands keeps the suffixed name: no churn.
    let again = update_snippet(
        &folder,
        "snippets/理解问题1-2.md",
        &UpdateSnippetRequest {
            title: Some("理解问题1".to_owned()),
            body: Some("edited\n".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("re-save collided");
    assert_eq!(again.summary.relative_path, "snippets/理解问题1-2.md");
    assert_eq!(
        fs::read_to_string(dir.join("理解问题1-2.md")).expect("read"),
        "---\ntitle: 理解问题1\n---\nedited\n"
    );
}

#[test]
fn update_snippet_rename_sanitizes_unsafe_characters_and_keeps_the_extension() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let dir = folder.snippets_dir();
    atomic_write(&dir.join("notes.txt"), b"plain\n").expect("write seed");

    // Characters that cannot live in a filename become `-`; the `.txt` extension survives.
    let unsafe_title = "a/b\\c:d*e?f\"g<h>i|j";
    let sanitized = update_snippet(
        &folder,
        "snippets/notes.txt",
        &UpdateSnippetRequest {
            title: Some(unsafe_title.to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename with unsafe characters");
    assert_eq!(
        sanitized.summary.relative_path,
        "snippets/a-b-c-d-e-f-g-h-i-j.txt"
    );
    assert_eq!(sanitized.summary.title, unsafe_title);
    let on_disk = fs::read_to_string(dir.join("a-b-c-d-e-f-g-h-i-j.txt")).expect("read");
    let fm = parse_snippet_content(&on_disk)
        .frontmatter
        .expect("title alias");
    assert_eq!(fm.title.as_deref(), Some(unsafe_title));
    assert_eq!(fm.order, None);
    assert!(!dir.join("notes.txt").exists());
}

#[test]
fn update_snippet_rename_carries_explicit_order_as_prefix() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let dir = folder.snippets_dir();
    atomic_write(&dir.join("查询.md"), b"---\norder: 3\n---\nbody\n").expect("write seed");

    let updated = update_snippet(
        &folder,
        "snippets/查询.md",
        &UpdateSnippetRequest {
            title: Some("理解问题1".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename with order");
    assert_eq!(updated.summary.relative_path, "snippets/03_理解问题1.md");
    assert_eq!(updated.summary.order, 3);
    assert_eq!(updated.summary.title, "理解问题1");
    let on_disk = fs::read_to_string(dir.join("03_理解问题1.md")).expect("read");
    assert!(
        parse_snippet_content(&on_disk).frontmatter.is_none(),
        "{on_disk}"
    );
    assert_eq!(parse_snippet_content(&on_disk).body, "body\n");
    assert!(!dir.join("查询.md").exists());
}

#[test]
fn update_snippet_self_heals_legacy_placeholder_on_body_only_save_but_never_without_title() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let dir = folder.snippets_dir();

    // A request without a title (even one that edits the body) never renames.
    atomic_write(
        &dir.join("未命名片段.md"),
        "---\ntitle: 理解问题1\n---\nold\n".as_bytes(),
    )
    .expect("write legacy");
    let untouched = update_snippet(
        &folder,
        "snippets/未命名片段.md",
        &UpdateSnippetRequest {
            body: Some("edited\n".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("body-only update without title");
    assert_eq!(untouched.summary.relative_path, "snippets/未命名片段.md");
    assert!(dir.join("未命名片段.md").exists());
    assert!(!dir.join("理解问题1.md").exists());

    // Legacy placeholder carrying a `title:` alias heals on the next save that re-sends the
    // title (the macOS draft does this on every body-only save).
    let healed = update_snippet(
        &folder,
        "snippets/未命名片段.md",
        &UpdateSnippetRequest {
            title: Some("理解问题1".to_owned()),
            body: Some("new\n".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("self-heal rename");
    assert_eq!(healed.summary.relative_path, "snippets/理解问题1.md");
    assert_eq!(healed.summary.title, "理解问题1");
    let on_disk = fs::read_to_string(dir.join("理解问题1.md")).expect("read");
    assert_eq!(on_disk, "new\n");
    assert!(!dir.join("未命名片段.md").exists());
}

#[test]
fn update_snippet_follows_every_title_change_of_an_app_created_snippet() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Mihomo"))
        .expect("create group");
    let created = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "查询", "hello\n"),
    )
    .expect("create snippet");
    assert_eq!(
        created.summary.relative_path,
        format!("{}/查询.md", group.id)
    );

    let renamed = update_snippet(
        &folder,
        &created.summary.relative_path,
        &UpdateSnippetRequest {
            title: Some("查询并优化".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename to the second title");
    assert_eq!(
        renamed.summary.relative_path,
        format!("{}/查询并优化.md", group.id)
    );
    assert_eq!(renamed.body, "hello\n");
    assert_eq!(
        fs::read_to_string(folder.root().join(&renamed.summary.relative_path))
            .expect("read renamed"),
        "hello\n",
        "no title alias once the filename says it"
    );
    assert!(!folder.root().join(&created.summary.relative_path).exists());

    let again = update_snippet(
        &folder,
        &renamed.summary.relative_path,
        &UpdateSnippetRequest {
            title: Some("查询并优化 DNS".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("rename to the third title");
    assert_eq!(
        again.summary.relative_path,
        format!("{}/查询并优化 DNS.md", group.id)
    );
    assert!(!folder.root().join(&renamed.summary.relative_path).exists());
}

#[test]
fn update_snippet_self_heals_a_legacy_title_alias_on_the_next_save_that_carries_the_title() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let dir = folder.snippets_dir();
    // What earlier builds wrote for a user-named file whose title changed: the filename
    // stays, the title lives in Frontmatter.
    atomic_write(
        &dir.join("查询.md"),
        "---\ntitle: 查询并优化\n---\nold\n".as_bytes(),
    )
    .expect("write legacy");

    // A save without a title never renames: the alias stays as it is.
    let body_only = update_snippet(
        &folder,
        "snippets/查询.md",
        &UpdateSnippetRequest {
            body: Some("edited\n".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("body-only save");
    assert_eq!(body_only.summary.relative_path, "snippets/查询.md");
    assert_eq!(
        fs::read_to_string(dir.join("查询.md")).expect("read"),
        "---\ntitle: 查询并优化\n---\nedited\n"
    );

    // The next save that carries the title (even unchanged, as the App re-sends it) makes the
    // filename follow it; the alias disappears with the old name.
    let healed = update_snippet(
        &folder,
        "snippets/查询.md",
        &UpdateSnippetRequest {
            title: Some("查询并优化".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("heal legacy alias");
    assert_eq!(healed.summary.relative_path, "snippets/查询并优化.md");
    assert_eq!(healed.summary.title, "查询并优化");
    assert_eq!(
        fs::read_to_string(dir.join("查询并优化.md")).expect("read"),
        "edited\n"
    );
    assert!(!dir.join("查询.md").exists());

    // From then on the name expresses the title and the same save is a plain write.
    let settled = update_snippet(
        &folder,
        "snippets/查询并优化.md",
        &UpdateSnippetRequest {
            title: Some("查询并优化".to_owned()),
            body: Some("again\n".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("settled save");
    assert_eq!(settled.summary.relative_path, "snippets/查询并优化.md");
    assert_eq!(
        fs::read_to_string(dir.join("查询并优化.md")).expect("read"),
        "again\n"
    );
}

#[test]
fn scan_snippets_flattens_nested_dirs_preserves_parent_order_and_dot_ancestors() {
    let temp = TempDir::new().expect("create temp dir");
    // Dot-prefixed ancestor (e.g. ~/.config/foldclip) must never trigger ignore rules.
    let sync_root = temp.path().join(".config/foldclip");
    let folder = SyncFolder::init(&sync_root).expect("init sync folder");

    fs::write(folder.snippets_dir().join("99_root_note.txt"), "root body").expect("write root");
    fs::create_dir_all(folder.snippets_dir().join("01_开发/Docker")).expect("mkdir nested");
    fs::write(
        folder.snippets_dir().join("01_开发/Docker/01_查看日志.md"),
        "docker logs -f app",
    )
    .expect("write docker snippet");

    fs::create_dir_all(folder.snippets_dir().join("02_work")).expect("mkdir work");
    write_folder_metadata(
        &folder.snippets_dir().join("02_work"),
        &SnippetGroupMetadata {
            schema: 1,
            name: Some("工作常用".to_owned()),
            order: Some(0),
            enabled: Some(false),
        },
    )
    .expect("write folder meta");
    fs::write(
        folder.snippets_dir().join("02_work/01_个人邮箱.md"),
        "alice@company.com",
    )
    .expect("write work snippet");

    // Ignored dot-files must not show up.
    fs::write(folder.snippets_dir().join(".DS_Store"), "junk").expect("write ds store");

    let catalog = scan_snippets(&folder).expect("scan snippets");
    assert_eq!(catalog.groups.len(), 3);

    // First group: explicit order 0 from _folder.toml
    assert_eq!(catalog.groups[0].name, "工作常用");
    assert_eq!(catalog.groups[0].order, 0);
    assert!(!catalog.groups[0].enabled);
    assert_eq!(catalog.groups[0].snippet_count, 1);

    // Second group: flattened nested path 开发/Docker inherits ancestor order 1
    assert_eq!(catalog.groups[1].id, "snippets/01_开发/Docker");
    assert_eq!(catalog.groups[1].name, "开发/Docker");
    assert_eq!(catalog.groups[1].order, 1);
    assert!(catalog.groups[1].enabled);

    // Third group: virtual uncategorized group always sorted last
    assert_eq!(catalog.groups[2].id, UNCATEGORIZED_GROUP_ID);
    assert_eq!(catalog.groups[2].name, UNCATEGORIZED_GROUP_NAME);
    assert_eq!(catalog.groups[2].snippet_count, 1);

    assert_eq!(catalog.snippets.len(), 3);
    let work_snippet = catalog
        .snippets
        .iter()
        .find(|s| s.summary.title == "个人邮箱")
        .expect("find work snippet");
    assert!(!work_snippet.summary.enabled);
    assert_eq!(work_snippet.summary.group_name, "工作常用");

    let docker_snippet = catalog
        .snippets
        .iter()
        .find(|s| s.summary.title == "查看日志")
        .expect("find docker snippet");
    assert_eq!(docker_snippet.summary.group_name, "开发/Docker");
    assert_eq!(docker_snippet.body, "docker logs -f app");
}

#[test]
fn scan_snippets_detects_conflicts_and_tolerates_corrupt_meta_and_non_utf8_files() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group_dir = folder.snippets_dir().join("01_ops");
    fs::create_dir_all(&group_dir).expect("create ops dir");
    fs::write(group_dir.join(FOLDER_META_FILE_NAME), "not valid = toml [")
        .expect("write corrupt toml");
    fs::write(
        group_dir.join("_folder.sync-conflict-20261215-010203-ABCDEF.toml"),
        "schema = 1\nname = \"ops-conflict\"\n",
    )
    .expect("write folder conflict");
    fs::write(
        group_dir.join("01_restart.sync-conflict-20261215-010203-ABCDEF.md"),
        "systemctl restart nginx",
    )
    .expect("write conflict file");
    fs::write(group_dir.join("02_invalid_utf8.txt"), [0xFF, 0xFE, 0x00]).expect("write non-utf8");

    let catalog = scan_snippets(&folder).expect("scan snippets should tolerate bad files");
    assert_eq!(catalog.groups.len(), 1);
    assert_eq!(catalog.groups[0].name, "ops");
    assert_eq!(catalog.groups[0].order, 1);
    assert!(catalog.groups[0].enabled);

    assert_eq!(catalog.snippets.len(), 1);
    assert!(catalog.snippets[0].summary.has_conflict);

    assert_eq!(catalog.warnings.len(), 2);
    assert!(catalog
        .warnings
        .iter()
        .any(|w| w.kind == SnippetWarningKind::GroupMetadataConflict));
    assert!(catalog
        .warnings
        .iter()
        .any(|w| w.kind == SnippetWarningKind::SkippedFile));
}

#[test]
fn snippet_group_and_snippet_crud_lifecycle_respects_restraint_rule() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");

    let mut group_req = CreateSnippetGroupRequest::new("开发命令");
    group_req.order = Some(1);
    let created_group = create_snippet_group(&folder, &group_req).expect("create group");
    assert_eq!(created_group.id, "snippets/01_开发命令");
    assert_eq!(created_group.name, "开发命令");
    assert!(created_group.enabled);
    assert!(!folder
        .snippets_dir()
        .join("01_开发命令")
        .join(FOLDER_META_FILE_NAME)
        .exists());

    // Creating a snippet with matching title/order and enabled=true writes zero frontmatter.
    let mut s_req = CreateSnippetRequest::new(&created_group.id, "Git 清理", "git gc\n");
    s_req.order = Some(1);
    let s1 = create_snippet(&folder, &s_req).expect("create snippet");
    assert_eq!(
        s1.summary.relative_path,
        "snippets/01_开发命令/01_Git 清理.md"
    );
    assert_eq!(
        fs::read_to_string(folder.root().join(&s1.summary.relative_path)).expect("read raw"),
        "git gc\n"
    );

    // Creating duplicate title allocates a distinct filename while keeping clean title via frontmatter.
    let s2 = create_snippet(&folder, &s_req).expect("create duplicate snippet");
    assert_eq!(
        s2.summary.relative_path,
        "snippets/01_开发命令/01_Git 清理-2.md"
    );
    assert_eq!(s2.summary.title, "Git 清理");
    assert_eq!(s2.summary.order, 1);

    // Disable group -> writes _folder.toml; re-enable -> clears overrides without deleting existing file.
    let disabled = update_snippet_group(
        &folder,
        &created_group.id,
        &UpdateSnippetGroupRequest {
            enabled: Some(false),
            ..UpdateSnippetGroupRequest::new()
        },
    )
    .expect("disable group");
    assert!(!disabled.enabled);
    assert!(folder
        .snippets_dir()
        .join("01_开发命令")
        .join(FOLDER_META_FILE_NAME)
        .exists());

    let re_enabled = update_snippet_group(
        &folder,
        &created_group.id,
        &UpdateSnippetGroupRequest {
            enabled: Some(true),
            ..UpdateSnippetGroupRequest::new()
        },
    )
    .expect("re-enable group");
    assert!(re_enabled.enabled);
    assert_eq!(re_enabled.snippet_count, 2);

    // Update snippet body and enabled state, then delete it.
    let updated_s1 = update_snippet(
        &folder,
        &s1.summary.relative_path,
        &UpdateSnippetRequest {
            body: Some("git prune\n".to_owned()),
            enabled: Some(false),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("update snippet");
    assert!(!updated_s1.summary.enabled);
    assert_eq!(updated_s1.body, "git prune\n");

    delete_snippet(&folder, &s1.summary.relative_path).expect("delete snippet");
    assert!(matches!(
        read_snippet(&folder, &s1.summary.relative_path),
        Err(FoldclipError::NotFound(_))
    ));

    delete_snippet_group(&folder, &created_group.id).expect("delete group");
    assert!(list_snippet_groups(&folder).expect("list").is_empty());
}

#[test]
fn update_group_clear_order_strips_directory_prefix_without_writing_meta() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");

    let created = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Work".to_owned(),
            order: Some(5),
            enabled: true,
        },
    )
    .expect("create prefixed group");
    assert_eq!(created.id, "snippets/05_Work");

    let updated = update_snippet_group(
        &folder,
        &created.id,
        &UpdateSnippetGroupRequest {
            order: OrderUpdate::Clear,
            ..UpdateSnippetGroupRequest::new()
        },
    )
    .expect("clear group order");

    assert_eq!(updated.id, "snippets/Work");
    assert_eq!(updated.dir_name, "Work");
    assert_eq!(updated.order, DEFAULT_SORT_ORDER);
    assert!(folder.snippets_dir().join("Work").is_dir());
    assert!(!folder.snippets_dir().join("05_Work").exists());
    assert!(
        !folder
            .snippets_dir()
            .join("Work")
            .join(FOLDER_META_FILE_NAME)
            .exists(),
        "clearing the only prefix must not leave a schema-only _folder.toml"
    );
}

#[test]
fn crud_rejects_path_traversal_ignored_names_and_virtual_uncategorized_mutations() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");

    assert!(matches!(
        read_snippet(&folder, "snippets/../config.toml"),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        read_snippet(&folder, "history/2026-12-15/abc.txt"),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        delete_snippet_group(&folder, UNCATEGORIZED_GROUP_ID),
        Err(FoldclipError::InvalidInput(_))
    ));
    assert!(matches!(
        update_snippet_group(
            &folder,
            UNCATEGORIZED_GROUP_ID,
            &UpdateSnippetGroupRequest::new()
        ),
        Err(FoldclipError::InvalidInput(_))
    ));

    // Ignored OS filenames like Thumbs.db are sanitized away rather than creating a ghost group.
    let created = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Thumbs.db"))
        .expect("sanitized group should be scannable");
    assert_eq!(created.dir_name, "group");
    assert_eq!(list_snippet_groups(&folder).expect("list").len(), 1);
}

#[test]
fn create_snippet_avoids_case_only_collision_and_preserves_existing_file() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Work"))
        .expect("create group");

    let first = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: group.id.clone(),
            title: "Email".to_owned(),
            body: "first@example.com".to_owned(),
            order: None,
            enabled: true,
        },
    )
    .expect("create Email snippet");
    assert_eq!(first.summary.relative_path, "snippets/Work/Email.md");

    let second = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: group.id,
            title: "email".to_owned(),
            body: "second@example.com".to_owned(),
            order: None,
            enabled: true,
        },
    )
    .expect("create email snippet without overwriting Email.md");
    assert_eq!(second.summary.relative_path, "snippets/Work/email-2.md");
    assert_eq!(second.summary.title, "email");

    assert_eq!(
        read_snippet(&folder, &first.summary.relative_path)
            .expect("read Email")
            .body,
        "first@example.com"
    );
    assert_eq!(
        read_snippet(&folder, &second.summary.relative_path)
            .expect("read email-2")
            .body,
        "second@example.com"
    );
    assert_eq!(
        scan_snippets(&folder)
            .expect("scan snippets")
            .snippets
            .len(),
        2
    );
}

#[test]
fn update_group_clear_order_handles_target_collision_and_nested_parent_prefix() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");

    let unprefixed = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("work"))
        .expect("create unprefixed work");
    let prefixed = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "work".to_owned(),
            order: Some(1),
            enabled: false,
        },
    )
    .expect("create 01_work");
    assert_eq!(prefixed.id, "snippets/01_work");

    let cleared = update_snippet_group(
        &folder,
        &prefixed.id,
        &UpdateSnippetGroupRequest {
            order: OrderUpdate::Clear,
            ..UpdateSnippetGroupRequest::new()
        },
    )
    .expect("clear order with existing work directory");

    assert_eq!(cleared.id, "snippets/work-2");
    assert_eq!(cleared.dir_name, "work-2");
    assert_eq!(cleared.name, "work-2");
    assert!(!cleared.enabled);
    assert!(folder.snippets_dir().join("work").is_dir());
    assert!(folder.snippets_dir().join("work-2").is_dir());
    assert!(!folder.snippets_dir().join("01_work").exists());
    assert!(!folder
        .snippets_dir()
        .join("work")
        .join(FOLDER_META_FILE_NAME)
        .exists());
    assert!(folder
        .snippets_dir()
        .join("work-2")
        .join(FOLDER_META_FILE_NAME)
        .is_file());
    assert_eq!(unprefixed.id, "snippets/work");

    // Nested group: clearing order strips only the leaf directory's numeric prefix.
    fs::create_dir_all(folder.snippets_dir().join("01_parent/02_child"))
        .expect("create nested group");
    let nested_cleared = update_snippet_group(
        &folder,
        "snippets/01_parent/02_child",
        &UpdateSnippetGroupRequest {
            order: OrderUpdate::Clear,
            ..UpdateSnippetGroupRequest::new()
        },
    )
    .expect("clear nested group order");
    assert_eq!(nested_cleared.id, "snippets/01_parent/child");
    assert_eq!(nested_cleared.dir_name, "01_parent/child");
    assert!(folder.snippets_dir().join("01_parent/child").is_dir());
    assert!(!folder.snippets_dir().join("01_parent/02_child").exists());
}

#[test]
fn move_snippet_adjacent_swaps_explicit_orders_and_preserves_enabled_state() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("work"))
        .expect("create group");
    let make = |title: &str, order: i32, enabled: bool| {
        let mut req = CreateSnippetRequest::new(&group.id, title, format!("body {title}"));
        req.order = Some(order);
        req.enabled = enabled;
        create_snippet(&folder, &req).expect("create snippet")
    };
    let a = make("Alpha", 1, false);
    let b = make("Beta", 2, true);
    let _c = make("Gamma", 3, true);

    let outcome = move_snippet(
        &folder,
        &SnippetMove {
            group_id: group.id.clone(),
            relative_path: a.summary.relative_path.clone(),
            from_index: 0,
            to_index: 1,
        },
    )
    .expect("swap alpha and beta");

    // Both swapped files are rewritten in place; without a title in the request nothing renames.
    assert!(outcome.deleted_relative_paths.is_empty());
    for rewritten in [&a.summary.relative_path, &b.summary.relative_path] {
        assert!(outcome.written_relative_paths.contains(rewritten));
    }
    let snippets = list_snippets(&folder).expect("list snippets");
    assert_eq!(
        snippets
            .iter()
            .map(|s| (s.summary.title.as_str(), s.summary.order, s.summary.enabled))
            .collect::<Vec<_>>(),
        vec![("Beta", 1, true), ("Alpha", 2, false), ("Gamma", 3, true)]
    );
    assert_eq!(snippets[1].body, "body Alpha");
}

#[test]
fn move_snippet_non_adjacent_reindexes_ties_and_same_index_is_noop() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("work"))
        .expect("create group");
    for title in ["Alpha", "Beta", "Gamma"] {
        create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, title, format!("body {title}")),
        )
        .expect("create tied snippet");
    }

    let gamma_path = "snippets/work/Gamma.md";
    let same = move_snippet(
        &folder,
        &SnippetMove {
            group_id: group.id.clone(),
            relative_path: gamma_path.to_owned(),
            from_index: 2,
            to_index: 2,
        },
    )
    .expect("same index is a no-op");
    assert!(same.written_relative_paths.is_empty());
    assert!(same.deleted_relative_paths.is_empty());

    move_snippet(
        &folder,
        &SnippetMove {
            group_id: group.id.clone(),
            relative_path: gamma_path.to_owned(),
            from_index: 2,
            to_index: 0,
        },
    )
    .expect("move gamma to front");

    let snippets = list_snippets(&folder).expect("list snippets");
    assert_eq!(
        snippets
            .iter()
            .map(|s| (s.summary.title.as_str(), s.summary.order))
            .collect::<Vec<_>>(),
        vec![("Gamma", 0), ("Alpha", 1), ("Beta", 2)]
    );
    assert_eq!(snippets[0].body, "body Gamma");
}

#[test]
fn move_snippet_validates_membership_bounds_paths_and_stale_indexes() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let first_group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("one"))
        .expect("create first group");
    let second_group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("two"))
        .expect("create second group");
    let snippet = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&first_group.id, "Alpha", "body"),
    )
    .expect("create snippet");

    let stale = move_snippet(
        &folder,
        &SnippetMove {
            group_id: first_group.id.clone(),
            relative_path: snippet.summary.relative_path.clone(),
            from_index: 1,
            to_index: 0,
        },
    )
    .expect_err("stale from_index rejected");
    assert!(matches!(stale, FoldclipError::InvalidInput(_)));

    let out_of_bounds = move_snippet(
        &folder,
        &SnippetMove {
            group_id: first_group.id.clone(),
            relative_path: snippet.summary.relative_path.clone(),
            from_index: 0,
            to_index: 1,
        },
    )
    .expect_err("out of bounds rejected");
    assert!(matches!(out_of_bounds, FoldclipError::InvalidInput(_)));

    let wrong_group = move_snippet(
        &folder,
        &SnippetMove {
            group_id: second_group.id.clone(),
            relative_path: snippet.summary.relative_path.clone(),
            from_index: 0,
            to_index: 0,
        },
    )
    .expect_err("membership validated");
    assert!(matches!(wrong_group, FoldclipError::NotFound(_)));

    let bad_path = move_snippet(
        &folder,
        &SnippetMove {
            group_id: first_group.id.clone(),
            relative_path: "snippets/../escape.md".to_owned(),
            from_index: 0,
            to_index: 0,
        },
    )
    .expect_err("malformed path rejected");
    assert!(matches!(bad_path, FoldclipError::InvalidPath(_)));
}

#[test]
fn move_snippet_group_validates_and_reorders_reorderable_groups_only() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let one = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "One".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create one");
    let two = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Two".to_owned(),
            order: Some(2),
            enabled: false,
        },
    )
    .expect("create two");
    create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Three")).expect("create three");

    let uncategorized = move_snippet_group(
        &folder,
        &SnippetGroupMove {
            group_id: UNCATEGORIZED_GROUP_ID.to_owned(),
            from_index: 0,
            to_index: 0,
        },
    )
    .expect_err("uncategorized group is fixed");
    assert!(matches!(uncategorized, FoldclipError::InvalidInput(_)));

    let stale = move_snippet_group(
        &folder,
        &SnippetGroupMove {
            group_id: one.id.clone(),
            from_index: 1,
            to_index: 0,
        },
    )
    .expect_err("stale group index rejected");
    assert!(matches!(stale, FoldclipError::InvalidInput(_)));

    let out_of_bounds = move_snippet_group(
        &folder,
        &SnippetGroupMove {
            group_id: one.id.clone(),
            from_index: 0,
            to_index: 3,
        },
    )
    .expect_err("group bound rejected");
    assert!(matches!(out_of_bounds, FoldclipError::InvalidInput(_)));

    move_snippet_group(
        &folder,
        &SnippetGroupMove {
            group_id: one.id.clone(),
            from_index: 0,
            to_index: 1,
        },
    )
    .expect("adjacent group swap");

    let groups = list_snippet_groups(&folder).expect("list groups");
    assert_eq!(
        groups
            .iter()
            .map(|g| (g.name.as_str(), g.order, g.enabled))
            .collect::<Vec<_>>(),
        vec![
            ("Two", 1, false),
            ("One", 2, true),
            ("Three", DEFAULT_SORT_ORDER, true)
        ]
    );
    assert_eq!(groups[0].id, two.id);
}
