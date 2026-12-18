//! Cross-device shared configuration (`config.toml`) loader, validator, and writer.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::error::FoldclipError;
use crate::sync_folder::{atomic_write, CONFIG_FILE_NAME};

/// Current `config.toml` schema version.
pub const CURRENT_CONFIG_SCHEMA: u32 = 1;

/// Cross-device shared configuration stored at `<Sync Folder>/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConfig {
    /// Configuration schema version (currently `1`).
    pub schema: u32,
    /// History retention and payload size limits.
    pub history: HistoryConfig,
    /// Panel display and `Fold Group` pagination preferences.
    pub display: DisplayConfig,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            schema: CURRENT_CONFIG_SCHEMA,
            history: HistoryConfig::default(),
            display: DisplayConfig::default(),
        }
    }
}

/// Retention and payload constraints for `History Clip` items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryConfig {
    /// Maximum number of `History Clip` files retained (`0` means unlimited).
    pub max_items: u32,
    /// Maximum age in days for `History Clip` retention (`0` means unlimited).
    pub max_age_days: u32,
    /// Maximum allowed image file size in MiB.
    pub max_image_size_mb: u32,
    /// Maximum allowed plain-text file size in MiB.
    pub max_text_size_mb: u32,
    /// Whether pasting an older `History Clip` refreshes its timestamp to the top.
    pub move_to_top_on_paste: bool,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            max_items: 10_000,
            max_age_days: 365,
            max_image_size_mb: 10,
            max_text_size_mb: 10,
            move_to_top_on_paste: true,
        }
    }
}

/// Display defaults shared across clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayConfig {
    /// Number of recent `History Clip` entries expanded directly when no query is entered.
    pub default_visible_history: u32,
    /// Number of entries per collapsed `Fold Group`.
    pub fold_group_size: u32,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            default_visible_history: 10,
            fold_group_size: 10,
        }
    }
}

/// Non-fatal warning emitted when loading a malformed or partial `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    /// Dotted field path (e.g. `history.max_items` or `config.toml`).
    pub field: String,
    /// Human-readable description of the fallback behavior.
    pub message: String,
}

/// Outcome of loading `config.toml` from a `Sync Folder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoadResult {
    /// Effective configuration with per-field fallbacks already applied.
    pub config: SyncConfig,
    /// Warnings generated for missing, invalid, or unparseable entries.
    pub warnings: Vec<ConfigWarning>,
    /// Whether `<Sync Folder>/config.toml` existed on disk.
    pub existed: bool,
}

impl SyncConfig {
    /// Loads `<root>/config.toml` with per-field fault tolerance.
    ///
    /// When `config.toml` does not exist, returns defaults with zero warnings and `existed = false`
    /// without writing anything to disk. Malformed fields fall back individually to defaults and
    /// produce entries in `warnings`.
    ///
    /// An existing but unreadable `config.toml` (non-UTF8 content, a directory at that path,
    /// permission errors, ...) likewise falls back to the full default config with a single
    /// warning and `existed = true`, so a damaged config never blocks startup.
    ///
    /// # Errors
    ///
    /// Currently infallible: missing, unreadable, and malformed configs all fall back to
    /// defaults (with `existed`/`warnings` describing what happened) instead of failing. The
    /// `Result` is retained for a stable signature.
    pub fn load_from_folder(root: &Path) -> Result<ConfigLoadResult, FoldclipError> {
        let path = root.join(CONFIG_FILE_NAME);
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(ConfigLoadResult {
                    config: Self::default(),
                    warnings: Vec::new(),
                    existed: false,
                });
            }
            Err(err) => {
                return Ok(ConfigLoadResult {
                    config: Self::default(),
                    warnings: vec![ConfigWarning {
                        field: CONFIG_FILE_NAME.to_owned(),
                        message: format!(
                            "failed to read config ({err}); falling back to default config"
                        ),
                    }],
                    existed: true,
                });
            }
        };
        let value: Value = match toml::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                return Ok(ConfigLoadResult {
                    config: Self::default(),
                    warnings: vec![ConfigWarning {
                        field: CONFIG_FILE_NAME.to_owned(),
                        message: format!(
                            "failed to parse TOML ({err}); falling back to default config"
                        ),
                    }],
                    existed: true,
                });
            }
        };

        let Some(root_table) = value.as_table() else {
            return Ok(ConfigLoadResult {
                config: Self::default(),
                warnings: vec![ConfigWarning {
                    field: CONFIG_FILE_NAME.to_owned(),
                    message: "expected top-level TOML table; falling back to default config"
                        .to_owned(),
                }],
                existed: true,
            });
        };

        let mut config = Self::default();
        let mut warnings = Vec::new();

        config.schema = extract_u32(
            root_table,
            "schema",
            "schema",
            CURRENT_CONFIG_SCHEMA,
            1,
            &mut warnings,
        );

        if let Some(history_table) = extract_table(root_table, "history", &mut warnings) {
            let defaults = HistoryConfig::default();
            config.history.max_items = extract_u32(
                history_table,
                "max_items",
                "history.max_items",
                defaults.max_items,
                0,
                &mut warnings,
            );
            config.history.max_age_days = extract_u32(
                history_table,
                "max_age_days",
                "history.max_age_days",
                defaults.max_age_days,
                0,
                &mut warnings,
            );
            config.history.max_image_size_mb = extract_u32(
                history_table,
                "max_image_size_mb",
                "history.max_image_size_mb",
                defaults.max_image_size_mb,
                1,
                &mut warnings,
            );
            config.history.max_text_size_mb = extract_u32(
                history_table,
                "max_text_size_mb",
                "history.max_text_size_mb",
                defaults.max_text_size_mb,
                1,
                &mut warnings,
            );
            config.history.move_to_top_on_paste = extract_bool(
                history_table,
                "move_to_top_on_paste",
                "history.move_to_top_on_paste",
                defaults.move_to_top_on_paste,
                &mut warnings,
            );
        }

        if let Some(display_table) = extract_table(root_table, "display", &mut warnings) {
            let defaults = DisplayConfig::default();
            config.display.default_visible_history = extract_u32(
                display_table,
                "default_visible_history",
                "display.default_visible_history",
                defaults.default_visible_history,
                1,
                &mut warnings,
            );
            config.display.fold_group_size = extract_u32(
                display_table,
                "fold_group_size",
                "display.fold_group_size",
                defaults.fold_group_size,
                1,
                &mut warnings,
            );
        }

        Ok(ConfigLoadResult {
            config,
            warnings,
            existed: true,
        })
    }

    /// Validates invariants and atomically writes `config.toml` under `root`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`], [`FoldclipError::ConfigSerialize`], or
    /// [`FoldclipError::Io`] on validation or write failure.
    pub fn save_to_folder(&self, root: &Path) -> Result<(), FoldclipError> {
        self.validate()?;
        let rendered = toml::to_string_pretty(self)?;
        let path = root.join(CONFIG_FILE_NAME);
        atomic_write(&path, rendered.as_bytes())
    }

    /// Validates configuration invariants before persisting.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if any configuration limit is zero.
    pub fn validate(&self) -> Result<(), FoldclipError> {
        if self.schema == 0 {
            return Err(FoldclipError::InvalidConfig(
                "schema must be >= 1".to_owned(),
            ));
        }
        if self.history.max_image_size_mb == 0 {
            return Err(FoldclipError::InvalidConfig(
                "history.max_image_size_mb must be >= 1".to_owned(),
            ));
        }
        if self.history.max_text_size_mb == 0 {
            return Err(FoldclipError::InvalidConfig(
                "history.max_text_size_mb must be >= 1".to_owned(),
            ));
        }
        if self.display.default_visible_history == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.default_visible_history must be >= 1".to_owned(),
            ));
        }
        if self.display.fold_group_size == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.fold_group_size must be >= 1".to_owned(),
            ));
        }
        Ok(())
    }
}

fn extract_table<'a>(
    parent: &'a Table,
    key: &str,
    warnings: &mut Vec<ConfigWarning>,
) -> Option<&'a Table> {
    match parent.get(key) {
        None => {
            warnings.push(ConfigWarning {
                field: key.to_owned(),
                message: format!("missing section [{key}]; using defaults"),
            });
            None
        }
        Some(Value::Table(table)) => Some(table),
        Some(other) => {
            warnings.push(ConfigWarning {
                field: key.to_owned(),
                message: format!(
                    "expected TOML table for [{key}], got {}; using defaults",
                    other.type_str()
                ),
            });
            None
        }
    }
}

fn extract_u32(
    table: &Table,
    key: &str,
    field_path: &str,
    default: u32,
    min: u32,
    warnings: &mut Vec<ConfigWarning>,
) -> u32 {
    match table.get(key) {
        None => {
            warnings.push(ConfigWarning {
                field: field_path.to_owned(),
                message: format!("missing field; using default {default}"),
            });
            default
        }
        Some(Value::Integer(raw)) => match u32::try_from(*raw) {
            Ok(val) if val >= min => val,
            _ => {
                warnings.push(ConfigWarning {
                    field: field_path.to_owned(),
                    message: format!(
                        "invalid integer {raw} (must be >= {min}); using default {default}"
                    ),
                });
                default
            }
        },
        Some(other) => {
            warnings.push(ConfigWarning {
                field: field_path.to_owned(),
                message: format!(
                    "expected integer, got {}; using default {default}",
                    other.type_str()
                ),
            });
            default
        }
    }
}

fn extract_bool(
    table: &Table,
    key: &str,
    field_path: &str,
    default: bool,
    warnings: &mut Vec<ConfigWarning>,
) -> bool {
    match table.get(key) {
        None => {
            warnings.push(ConfigWarning {
                field: field_path.to_owned(),
                message: format!("missing field; using default {default}"),
            });
            default
        }
        Some(Value::Boolean(val)) => *val,
        Some(other) => {
            warnings.push(ConfigWarning {
                field: field_path.to_owned(),
                message: format!(
                    "expected boolean, got {}; using default {default}",
                    other.type_str()
                ),
            });
            default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn missing_config_returns_defaults_without_writing_file() {
        let temp = TempDir::new().expect("create temp dir");
        let loaded = SyncConfig::load_from_folder(temp.path()).expect("load missing config");

        assert!(!loaded.existed);
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.config, SyncConfig::default());
        assert!(!temp.path().join(CONFIG_FILE_NAME).exists());
    }

    #[test]
    fn save_and_reload_roundtrip_without_warnings() {
        let temp = TempDir::new().expect("create temp dir");
        let custom = SyncConfig {
            schema: 1,
            history: HistoryConfig {
                max_items: 500,
                max_age_days: 0,
                max_image_size_mb: 16,
                max_text_size_mb: 8,
                move_to_top_on_paste: false,
            },
            display: DisplayConfig {
                default_visible_history: 5,
                fold_group_size: 15,
            },
        };

        custom.save_to_folder(temp.path()).expect("save config");
        let loaded = SyncConfig::load_from_folder(temp.path()).expect("reload config");

        assert!(loaded.existed);
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.config, custom);
    }

    #[test]
    fn partial_and_malformed_fields_fallback_per_field_with_warnings() {
        let temp = TempDir::new().expect("create temp dir");
        let toml_text = r#"
schema = 1

[history]
max_items = 250
max_age_days = -3
max_image_size_mb = 0
move_to_top_on_paste = "yes"

[display]
default_visible_history = 12
fold_group_size = 0
"#;
        fs::write(temp.path().join(CONFIG_FILE_NAME), toml_text).expect("write test config");

        let loaded = SyncConfig::load_from_folder(temp.path()).expect("load partial config");
        assert!(loaded.existed);
        assert_eq!(loaded.config.history.max_items, 250);
        assert_eq!(loaded.config.display.default_visible_history, 12);

        let defaults = SyncConfig::default();
        assert_eq!(
            loaded.config.history.max_age_days,
            defaults.history.max_age_days
        );
        assert_eq!(
            loaded.config.history.max_image_size_mb,
            defaults.history.max_image_size_mb
        );
        assert_eq!(
            loaded.config.history.max_text_size_mb,
            defaults.history.max_text_size_mb
        );
        assert_eq!(
            loaded.config.history.move_to_top_on_paste,
            defaults.history.move_to_top_on_paste
        );
        assert_eq!(
            loaded.config.display.fold_group_size,
            defaults.display.fold_group_size
        );

        let warned_fields: Vec<&str> = loaded.warnings.iter().map(|w| w.field.as_str()).collect();
        assert!(warned_fields.contains(&"history.max_age_days"));
        assert!(warned_fields.contains(&"history.max_image_size_mb"));
        assert!(warned_fields.contains(&"history.max_text_size_mb"));
        assert!(warned_fields.contains(&"history.move_to_top_on_paste"));
        assert!(warned_fields.contains(&"display.fold_group_size"));
    }

    #[test]
    fn broken_toml_syntax_falls_back_to_defaults_with_warning() {
        let temp = TempDir::new().expect("create temp dir");
        fs::write(temp.path().join(CONFIG_FILE_NAME), "not valid = [ toml")
            .expect("write broken config");

        let loaded = SyncConfig::load_from_folder(temp.path()).expect("load broken config");
        assert!(loaded.existed);
        assert_eq!(loaded.config, SyncConfig::default());
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].field, CONFIG_FILE_NAME);
    }

    #[test]
    fn non_utf8_config_falls_back_to_defaults_with_warning() {
        let temp = TempDir::new().expect("create temp dir");
        fs::write(
            temp.path().join(CONFIG_FILE_NAME),
            [0xff, 0xfe, 0x76, 0x61, 0x6c],
        )
        .expect("write non-utf8 config");

        let loaded = SyncConfig::load_from_folder(temp.path()).expect("load non-utf8 config");
        assert!(loaded.existed);
        assert_eq!(loaded.config, SyncConfig::default());
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].field, CONFIG_FILE_NAME);
    }

    #[test]
    fn config_path_as_directory_falls_back_to_defaults_with_warning() {
        let temp = TempDir::new().expect("create temp dir");
        fs::create_dir(temp.path().join(CONFIG_FILE_NAME)).expect("create config directory");

        let loaded = SyncConfig::load_from_folder(temp.path()).expect("load directory config");
        assert!(loaded.existed);
        assert_eq!(loaded.config, SyncConfig::default());
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].field, CONFIG_FILE_NAME);
    }

    #[cfg(unix)]
    #[test]
    fn unsearchable_config_parent_falls_back_to_defaults_with_warning() {
        use std::os::unix::fs::PermissionsExt;

        let temp = TempDir::new().expect("create temp dir");
        let sub = temp.path().join("sub");
        fs::create_dir(&sub).expect("create subdir");
        fs::write(sub.join(CONFIG_FILE_NAME), "schema = 1\n").expect("write config");
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o000))
            .expect("make subdir unsearchable");

        let loaded = SyncConfig::load_from_folder(&sub);
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755))
            .expect("restore subdir permissions");
        let loaded = loaded.expect("load config under unsearchable parent");

        assert!(loaded.existed);
        assert_eq!(loaded.config, SyncConfig::default());
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].field, CONFIG_FILE_NAME);
    }

    #[test]
    fn save_rejects_zero_fold_group_size() {
        let temp = TempDir::new().expect("create temp dir");
        let mut invalid = SyncConfig::default();
        invalid.display.fold_group_size = 0;

        let err = invalid
            .save_to_folder(temp.path())
            .expect_err("expected validation failure");
        assert!(matches!(err, FoldclipError::InvalidConfig(_)));
    }
}
