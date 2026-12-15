//! Command-line verification harness for `foldclip-core`.

use std::env;
use std::path::PathBuf;
use std::process;

use foldclip_core::{SyncConfig, SyncFolder};

fn print_usage() {
    eprintln!("Usage:");
    eprintln!("  foldclip-cli init <sync-folder-path>");
    eprintln!("  foldclip-cli config <sync-folder-path>");
}

fn run(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("missing command".to_owned());
    }

    match args[1].as_str() {
        "init" => {
            let path = args
                .get(2)
                .map(PathBuf::from)
                .ok_or_else(|| "missing <sync-folder-path>".to_owned())?;
            let folder = SyncFolder::init(&path).map_err(|e| e.to_string())?;
            println!("Initialized Sync Folder at {}", folder.root().display());
            Ok(())
        }
        "config" => {
            let path = args
                .get(2)
                .map(PathBuf::from)
                .ok_or_else(|| "missing <sync-folder-path>".to_owned())?;
            let folder = SyncFolder::open(&path).map_err(|e| e.to_string())?;
            let loaded = SyncConfig::load_from_folder(folder.root()).map_err(|e| e.to_string())?;
            println!(
                "config.toml existed={} schema={} max_items={} max_age_days={} visible={} fold_group_size={}",
                loaded.existed,
                loaded.config.schema,
                loaded.config.history.max_items,
                loaded.config.history.max_age_days,
                loaded.config.display.default_visible_history,
                loaded.config.display.fold_group_size,
            );
            for warning in &loaded.warnings {
                eprintln!("warning [{}]: {}", warning.field, warning.message);
            }
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if let Err(err) = run(&args) {
        eprintln!("Error: {err}");
        print_usage();
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::run;
    use tempfile::TempDir;

    #[test]
    fn cli_init_and_config_smoke_test() {
        let temp = TempDir::new().expect("create temp dir");
        let sync_path = temp.path().join("sync");
        let path_str = sync_path.to_string_lossy().into_owned();

        run(&[
            "foldclip-cli".to_owned(),
            "init".to_owned(),
            path_str.clone(),
        ])
        .expect("init command succeeds");
        run(&["foldclip-cli".to_owned(), "config".to_owned(), path_str])
            .expect("config command succeeds");
    }
}
