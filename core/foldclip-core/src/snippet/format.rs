use std::fmt::Write as _;
use std::io;
use std::path::Path;

use toml::Value;
use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

use super::path::{parse_snippet_filename, read_bounded_utf8_file};
use super::{
    ParsedSnippetContent, SnippetFrontmatter, SnippetGroupMetadata, SnippetRenderInput,
    CURRENT_FOLDER_META_SCHEMA, FOLDER_META_FILE_NAME,
};
use crate::error::FoldclipError;
use crate::model::ClipKind;
use crate::sync_folder::atomic_write;

/// Maximum `_folder.toml` metadata size read into memory (256 KiB).
const FOLDER_META_READ_LIMIT_BYTES: u64 = 256 * 1024;
const SUPPORTED_SNIPPET_EXTENSIONS: &[&str] = &["md", "txt"];

/// Returns `true` if `ext` (without leading dot) is a supported `Snippet` extension.
#[must_use]
pub fn is_supported_snippet_extension(ext: &str) -> bool {
    SUPPORTED_SNIPPET_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Parses an optional `<digits>_<name>` sorting prefix from a filename stem or directory name.
#[must_use]
pub fn parse_order_prefix(name: &str) -> (Option<i32>, &str) {
    let Some((prefix, rest)) = name.split_once('_') else {
        return (None, name);
    };
    if prefix.is_empty() || rest.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return (None, name);
    }
    match prefix.parse::<i32>() {
        Ok(order) => (Some(order), rest),
        Err(_) => (None, name),
    }
}

/// Parses a `Snippet` file's raw text under the strict whitelisted YAML frontmatter rule.
///
/// Frontmatter is stripped **only** when:
/// 1. Line 1 is exact `---` (followed by `\n` or `\r\n`),
/// 2. A subsequent standalone closing line is exact `---`,
/// 3. The enclosed block parses as a non-empty YAML mapping, and
/// 4. Every top-level key belongs to `{title, order, enabled, foldclip}` with valid types.
///
/// Otherwise, the entire input string is returned verbatim as the static paste `body`.
#[must_use]
pub fn parse_snippet_content(raw: &str) -> ParsedSnippetContent {
    let fallback = || ParsedSnippetContent {
        frontmatter: None,
        body: raw.to_owned(),
    };

    let Some(after_open) = strip_exact_delimiter_line(raw) else {
        return fallback();
    };

    let Some((yaml_block, after_close)) = find_closing_delimiter(after_open) else {
        return fallback();
    };

    if yaml_block.trim().is_empty() {
        return fallback();
    }

    let Ok(mut docs) = YamlLoader::load_from_str(yaml_block) else {
        return fallback();
    };
    if docs.len() != 1 {
        return fallback();
    }
    let Some(Yaml::Hash(map)) = docs.pop() else {
        return fallback();
    };
    if map.is_empty() {
        return fallback();
    }

    let mut fm = SnippetFrontmatter::default();
    for (key, value) in map {
        let Yaml::String(key_str) = key else {
            return fallback();
        };
        match key_str.as_str() {
            "title" => {
                let Yaml::String(title) = value else {
                    return fallback();
                };
                if !title.trim().is_empty() {
                    fm.title = Some(title);
                }
            }
            "order" => {
                let Yaml::Integer(num) = value else {
                    return fallback();
                };
                let Ok(order) = i32::try_from(num) else {
                    return fallback();
                };
                fm.order = Some(order);
            }
            "enabled" => {
                let Yaml::Boolean(enabled) = value else {
                    return fallback();
                };
                fm.enabled = Some(enabled);
            }
            "foldclip" => {
                let Some(serialized) = emit_yaml_field_suffix("foldclip", value) else {
                    return fallback();
                };
                fm.foldclip_yaml = Some(serialized);
            }
            _ => return fallback(),
        }
    }

    ParsedSnippetContent {
        frontmatter: Some(fm),
        body: after_close.to_owned(),
    }
}

/// Renders a `Snippet` file following the restraint rule.
///
/// When `enabled == true`, `title` matches the filename-derived title, `order` matches (or is
/// absent alongside) the filename numeric prefix, and `foldclip_yaml` is absent, no YAML
/// frontmatter is emitted and `input.body` is returned directly.
#[must_use]
pub fn render_snippet_content(input: &SnippetRenderInput<'_>) -> String {
    let (filename_order, filename_title) = parse_snippet_filename(input.filename);

    let needs_frontmatter_guard = parse_snippet_content(input.body).frontmatter.is_some();
    let needs_title = input.title != filename_title || needs_frontmatter_guard;
    let explicit_order_to_write = match (input.order, filename_order) {
        (Some(order), Some(file_order)) if order == file_order => None,
        (Some(order), _) => Some(order),
        (None, _) => None,
    };
    let needs_order = explicit_order_to_write.is_some();
    let needs_enabled = !input.enabled;
    let foldclip_yaml = input.foldclip_yaml.filter(|s| !s.trim().is_empty());
    let needs_foldclip = foldclip_yaml.is_some();

    if !needs_title && !needs_order && !needs_enabled && !needs_foldclip {
        return input.body.to_owned();
    }

    let mut out = String::from("---\n");
    if needs_title {
        out.push_str("title: ");
        out.push_str(&format_yaml_string(input.title));
        out.push('\n');
    }
    if let Some(order) = explicit_order_to_write {
        let _ = writeln!(out, "order: {order}");
    }
    if needs_enabled {
        out.push_str("enabled: false\n");
    }
    if let Some(raw_foldclip) = foldclip_yaml {
        append_yaml_key_value(&mut out, "foldclip", raw_foldclip);
    }
    out.push_str("---\n");
    out.push_str(input.body);
    out
}

/// Reads optional `_folder.toml` inside `dir`, falling back to defaults on malformed fields.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if reading an existing `_folder.toml` fails,
/// [`FoldclipError::PayloadTooLarge`] if `_folder.toml` exceeds 256 KiB, or
/// [`FoldclipError::InvalidUtf8`] if `_folder.toml` is not valid UTF-8.
pub fn read_folder_metadata(dir: &Path) -> Result<Option<SnippetGroupMetadata>, FoldclipError> {
    let path = dir.join(FOLDER_META_FILE_NAME);
    let relative_path = dir.file_name().map_or_else(
        || FOLDER_META_FILE_NAME.to_owned(),
        |name| {
            format!(
                "snippets/{}/{FOLDER_META_FILE_NAME}",
                name.to_string_lossy()
            )
        },
    );
    let raw = match read_bounded_utf8_file(
        &path,
        &relative_path,
        FOLDER_META_READ_LIMIT_BYTES,
        ClipKind::Text,
    ) {
        Ok(content) => content,
        Err(FoldclipError::Io(err)) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };

    let Ok(Value::Table(table)) = toml::from_str::<Value>(&raw) else {
        return Ok(Some(SnippetGroupMetadata::default()));
    };

    let schema = table
        .get("schema")
        .and_then(Value::as_integer)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v > 0)
        .unwrap_or(CURRENT_FOLDER_META_SCHEMA);

    let name = table
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let order = table
        .get("order")
        .and_then(Value::as_integer)
        .and_then(|v| i32::try_from(v).ok());

    let enabled = table.get("enabled").and_then(Value::as_bool);

    Ok(Some(SnippetGroupMetadata {
        schema,
        name,
        order,
        enabled,
    }))
}

/// Atomically writes `_folder.toml` inside `dir`.
///
/// # Errors
///
/// Returns [`FoldclipError::SnippetGroupMetadataSerialize`] if TOML serialization fails, or
/// [`FoldclipError::Io`] / [`FoldclipError::InvalidPath`] on filesystem write failure.
pub fn write_folder_metadata(
    dir: &Path,
    metadata: &SnippetGroupMetadata,
) -> Result<(), FoldclipError> {
    let rendered =
        toml::to_string_pretty(metadata).map_err(FoldclipError::SnippetGroupMetadataSerialize)?;
    atomic_write(&dir.join(FOLDER_META_FILE_NAME), rendered.as_bytes())
}

fn strip_exact_delimiter_line(input: &str) -> Option<&str> {
    if let Some(rest) = input.strip_prefix("---\r\n") {
        Some(rest)
    } else {
        input.strip_prefix("---\n")
    }
}

fn find_closing_delimiter(after_open: &str) -> Option<(&str, &str)> {
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        let line_without_nl = line.strip_suffix('\n').unwrap_or(line);
        let line_trimmed_eol = line_without_nl
            .strip_suffix('\r')
            .unwrap_or(line_without_nl);
        if line_trimmed_eol == "---" {
            let yaml_block = &after_open[..offset];
            let after_close = &after_open[offset + line.len()..];
            return Some((yaml_block, after_close));
        }
        offset += line.len();
    }
    None
}

fn emit_yaml_field_suffix(key: &str, value: Yaml) -> Option<String> {
    let mut wrapper = yaml_rust2::yaml::Hash::new();
    wrapper.insert(Yaml::String(key.to_owned()), value);
    let mut out = String::new();
    let mut emitter = YamlEmitter::new(&mut out);
    emitter.dump(&Yaml::Hash(wrapper)).ok()?;
    let without_doc = out.strip_prefix("---\n").unwrap_or(&out);
    let prefix = format!("{key}:");
    let suffix = without_doc.strip_prefix(&prefix)?;
    Some(suffix.trim_end_matches('\n').to_owned())
}

fn append_yaml_key_value(out: &mut String, key: &str, raw_value: &str) {
    if raw_value.starts_with('\n') || raw_value.starts_with(' ') {
        let _ = writeln!(out, "{key}:{raw_value}");
    } else if raw_value.contains('\n') || raw_value.contains(':') {
        let _ = writeln!(out, "{key}:");
        for line in raw_value.lines() {
            let _ = writeln!(out, "  {line}");
        }
    } else {
        let _ = writeln!(out, "{key}: {raw_value}");
    }
}

fn format_yaml_string(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value.starts_with(' ')
        || value.ends_with(' ')
        || matches!(
            value.as_bytes()[0],
            b'-' | b'?'
                | b':'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'#'
                | b'&'
                | b'*'
                | b'!'
                | b'|'
                | b'>'
                | b'\''
                | b'"'
                | b'%'
                | b'@'
                | b'`'
        )
        || value.chars().any(|c| {
            c.is_control() || matches!(c, ':' | '#' | '"' | '\'' | '\\' | '\n' | '\r' | '\t')
        })
        || looks_like_yaml_non_string_scalar(value);

    if !needs_quotes {
        return value.to_owned();
    }

    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(escaped, "\\u{:04X}", u32::from(c));
            }
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

fn looks_like_yaml_non_string_scalar(value: &str) -> bool {
    let Ok(docs) = YamlLoader::load_from_str(value) else {
        return true;
    };
    !matches!(docs.as_slice(), [Yaml::String(_)])
}
