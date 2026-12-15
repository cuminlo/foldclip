//! UniFFI bindings crate for `foldclip-core`.
//!
//! Full UniFFI exports will be wired once the core engine API stabilizes.

/// Returns the crate version of the underlying Rust workspace.
pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns the `config.toml` schema version supported by `foldclip-core`.
pub fn core_config_schema() -> u32 {
    foldclip_core::CURRENT_CONFIG_SCHEMA
}

#[cfg(test)]
mod tests {
    use super::{core_config_schema, core_version};

    #[test]
    fn exposes_non_empty_core_version_and_schema() {
        assert!(!core_version().is_empty());
        assert_eq!(core_config_schema(), 1);
    }
}
