//! Paths Choab Terminal uses at runtime.

use std::path::PathBuf;

/// `$XDG_RUNTIME_DIR/choab-terminal`, falling back to the temp directory.
pub fn runtime_dir() -> PathBuf {
    let base = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    let dir = base.join("choab-terminal");
    std::fs::create_dir_all(&dir).ok();
    dir
}

/// A plain-text mirror of one terminal's visible output. `choab-terminal read <id>`
/// prints this file, so reading a pane needs no IPC at all.
pub fn mirror_path(terminal_id: &str) -> PathBuf {
    let safe: String = terminal_id
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    runtime_dir().join(format!("{safe}.txt"))
}

pub fn title_path(terminal_id: &str) -> PathBuf {
    let safe: String = terminal_id
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    runtime_dir().join(format!("title-{safe}"))
}

pub fn panes_json_path() -> PathBuf {
    runtime_dir().join("panes.json")
}

pub fn remove_pane_files(terminal_id: &str) {
    if terminal_id.is_empty() {
        return;
    }
    let _ = std::fs::remove_file(mirror_path(terminal_id));
    let _ = std::fs::remove_file(title_path(terminal_id));
}

pub fn clean_runtime_dir() {
    let dir = runtime_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if name.ends_with(".txt") || name.starts_with("title-") || name == "panes.json" {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}
