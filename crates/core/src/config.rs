//! Settings, workspaces and session state for Choab Terminal.
//!
//! Everything lives in one JSON file (`~/.config/choab-terminal/config.json`):
//! { "settings": {...}, "workspaces": {...}, "snippets": [], "session": [...] }.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{Map, Value};

pub const APP_ID: &str = "io.github.aub.ChoabTerminal";
pub const APP_NAME: &str = "Choab Terminal";
pub const VERSION: &str = "0.4.0";

pub fn config_dir() -> PathBuf {
    crate::themes::config_dir()
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn default_settings() -> Map<String, Value> {
    serde_json::from_str(
        r#"{
        "theme": "dracula",
        "theme-chosen": false,
        "schema": 3,
        "font": "Adwaita Mono 11",
        "font-scale": 1.0,
        "opacity": 1.0,
        "tab-style": "chrome",
        "header-style": "tinted",
        "pane-headers": "split",
        "pane-gap": 4,
        "line-height": 1.05,
        "show-statusbar": true,
        "sync-scroll": true,
        "show-workflow-bar": true,
        "dim-unfocused": true,
        "cursor-accent": true,
        "padding": 10,
        "cursor-shape": "block",
        "cursor-blink": true,
        "bell": "visual",
        "shell": "",
        "start-dir": "~",
        "scrollback": 20000,
        "keep-open": true,
        "close-on-exit": true,
        "confirm-close": false,
        "show-sidebar": true,
        "sidebar-width": 173,
        "sidebar-page": "files",
        "show-hidden": false,
        "restore-session": true
    }"#,
    )
    .expect("built-in default settings must parse")
}

fn deep_merge(base: &mut Map<String, Value>, extra: &Map<String, Value>) {
    for (key, value) in extra {
        match (base.get_mut(key), value) {
            (Some(Value::Object(inner)), Value::Object(extra_obj)) => {
                deep_merge(inner, extra_obj);
            }
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Groves' settings store: JSON on disk, defaults merged in, crash-safe saves.
pub struct Config {
    pub path: PathBuf,
    pub data: Map<String, Value>,
}

impl Config {
    pub fn open() -> Config {
        Config::at(&config_file())
    }

    pub fn at(path: &Path) -> Config {
        let mut config = Config { path: path.to_path_buf(), data: empty_data() };
        config.load();
        config
    }

    fn load(&mut self) {
        let raw = std::fs::read_to_string(&self.path);
        let raw = match raw {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.save();
                return;
            }
            Err(e) => {
                backup_broken(&self.path.clone());
                eprintln!("choab-terminal: cannot read {}: {e}", self.path.display());
                self.save();
                return;
            }
        };
        match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(mut root)) => {
                let stored = root
                    .remove("settings")
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                let stored_version = stored.get("schema").and_then(Value::as_i64);
                let mut settings = default_settings();
                root.insert("settings".into(), {
                    deep_merge(&mut settings, &stored);
                    Value::Object(settings)
                });
                migrate(
                    root["settings"].as_object_mut().unwrap(),
                    stored_version,
                );
                self.data = root;
                ensure_sections(&mut self.data);
            }
            _ => {
                backup_broken(&self.path.clone());
                self.save();
            }
        }
    }

    pub fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let payload =
            serde_json::to_string_pretty(&Value::Object(self.data.clone())).expect("serialise")
                + "\n";
        let tmp = tempfile_path(&self.path);
        if let Ok(mut file) = std::fs::File::create(&tmp) {
            if file.write_all(payload.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    // -- settings --------------------------------------------------------
    pub fn settings(&self) -> &Map<String, Value> {
        self.data["settings"].as_object().unwrap()
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.settings().get(key).cloned().or_else(|| default_settings().remove(key))
    }

    pub fn get_str(&self, key: &str) -> String {
        self.get(key)
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn get_bool(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn get_f64(&self, key: &str) -> f64 {
        self.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0)
    }

    pub fn get_i64(&self, key: &str) -> i64 {
        self.get(key)
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(0)
    }

    pub fn set_in_memory(&mut self, key: &str, value: Value) {
        let settings = self.data["settings"].as_object_mut().unwrap();
        settings.insert(key.into(), value);
    }

    pub fn set(&mut self, key: &str, value: Value) {
        let settings = self.data["settings"].as_object_mut().unwrap();
        if settings.get(key) == Some(&value) {
            return;
        }
        settings.insert(key.into(), value);
        self.save();
    }

    // -- workspaces ------------------------------------------------------
    pub fn workspaces(&self) -> &Map<String, Value> {
        static EMPTY: LazyLock<Map<String, Value>> = LazyLock::new(Default::default);
        self.data.get("workspaces").and_then(Value::as_object).unwrap_or(&EMPTY)
    }

    pub fn save_workspace(&mut self, name: &str, tabs: Value) {
        let entry = serde_json::json!({ "tabs": tabs, "created": timestamp() });
        self.data["workspaces"]
            .as_object_mut()
            .unwrap()
            .insert(name.into(), entry);
        self.save();
    }

    pub fn delete_workspace(&mut self, name: &str) -> bool {
        let removed = self.data["workspaces"].as_object_mut().unwrap().remove(name);
        if removed.is_some() {
            self.save();
        }
        removed.is_some()
    }

    // -- snippets --------------------------------------------------------
    pub fn add_snippet(&mut self, name: &str, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        let name = if name.trim().is_empty() {
            command.split_whitespace().next().unwrap_or("snippet")
        } else {
            name.trim()
        };
        let snippets = self.data["snippets"].as_array_mut().unwrap();
        for snippet in snippets.iter_mut() {
            if snippet.get("name").and_then(Value::as_str) == Some(name) {
                snippet["command"] = command.into();
                self.save();
                return;
            }
        }
        snippets.push(serde_json::json!({ "name": name, "command": command }));
        self.save();
    }

    pub fn remove_snippet(&mut self, name: &str) {
        let snippets = self.data["snippets"].as_array_mut().unwrap();
        snippets.retain(|s| s.get("name").and_then(Value::as_str) != Some(name));
        self.save();
    }

    // -- session ---------------------------------------------------------
    pub fn store_session(&mut self, windows: Value) {
        self.data.insert("session".into(), windows);
        self.save();
    }

    pub fn session(&self) -> Option<&Vec<Value>> {
        self.data.get("session").and_then(Value::as_array)
    }

    pub fn clear_session(&mut self) {
        self.data.insert("session".into(), Value::Array(Vec::new()));
        self.save();
    }

    // -- recent / previous layouts ---------------------------------------
    pub fn recent_layouts(&self) -> Vec<Value> {
        self.data
            .get("recent-layouts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    pub fn record_recent_layout(
        &mut self,
        name: &str,
        path: Option<&str>,
        document: Value,
    ) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let has_tabs = document
            .get("tabs")
            .and_then(Value::as_array)
            .is_some_and(|t| !t.is_empty());
        if !has_tabs {
            return;
        }
        ensure_sections(&mut self.data);
        let list = self.data["recent-layouts"].as_array_mut().unwrap();
        list.retain(|entry| {
            let same_name = entry.get("name").and_then(Value::as_str) == Some(name);
            let same_path = path.is_some()
                && entry.get("path").and_then(Value::as_str) == path;
            !(same_name || same_path)
        });
        list.insert(
            0,
            serde_json::json!({
                "name": name,
                "path": path,
                "document": document,
                "updated": timestamp(),
            }),
        );
        if list.len() > 15 {
            list.truncate(15);
        }
        self.save();
    }

    pub fn remove_recent_layout(&mut self, name: &str) {
        ensure_sections(&mut self.data);
        if let Some(list) = self.data.get_mut("recent-layouts").and_then(Value::as_array_mut) {
            list.retain(|entry| entry.get("name").and_then(Value::as_str) != Some(name));
        }
        self.save();
    }
}

fn empty_data() -> Map<String, Value> {
    serde_json::from_str(
        r#"{ "settings": {}, "workspaces": {}, "snippets": [], "session": [], "recent-layouts": [] }"#,
    )
    .unwrap()
}

fn ensure_sections(data: &mut Map<String, Value>) {
    if !data.get("workspaces").is_some_and(Value::is_object) {
        data.insert("workspaces".into(), Value::Object(Map::new()));
    }
    if !data.get("snippets").is_some_and(Value::is_array) {
        data.insert("snippets".into(), Value::Array(Vec::new()));
    }
    if !data.get("session").is_some_and(Value::is_array) {
        data.insert("session".into(), Value::Array(Vec::new()));
    }
    if !data.get("recent-layouts").is_some_and(Value::is_array) {
        data.insert("recent-layouts".into(), Value::Array(Vec::new()));
    }
}

/// One-off upgrades between settings schemas (mirrors config.py::_migrate).
fn migrate(settings: &mut Map<String, Value>, stored_version: Option<i64>) {
    let version = stored_version.unwrap_or(1);
    if version < 2 {
        if settings.get("theme").and_then(Value::as_str) == Some("system") {
            settings.insert("theme".into(), "dracula".into());
        }
    }
    if version < 3 {
        let theme = settings.get("theme").and_then(Value::as_str);
        let chosen = settings.get("theme-chosen").and_then(Value::as_bool).unwrap_or(false);
        if theme == Some("system") && !chosen {
            settings.insert("theme".into(), "dracula".into());
        }
    }
    // sidebar-width must be an integer
    let width = settings
        .get("sidebar-width")
        .and_then(Value::as_f64)
        .map(|v| v as i64)
        .unwrap_or(173);
    settings.insert("sidebar-width".into(), width.into());
    // legacy bool bell
    match settings.get("bell") {
        Some(Value::Bool(false)) => settings.insert("bell".into(), "none".into()),
        Some(Value::Bool(true)) => settings.insert("bell".into(), "visual".into()),
        _ => None,
    };
    settings.insert("schema".into(), 3.into());
}

fn backup_broken(path: &Path) {
    let mut backup = path.with_extension("json.broken");
    let mut count = 1;
    while backup.exists() {
        backup = path.with_extension(format!("json.broken-{count}"));
        count += 1;
    }
    let _ = std::fs::rename(path, &backup);
}

fn tempfile_path(path: &Path) -> PathBuf {
    let name = format!(".config-{}.json", std::process::id());
    path.with_file_name(name)
}

fn timestamp() -> String {
    // No external chrono: coarse UTC stamp from the system clock is enough
    // for "created" metadata. Format: YYYY-MM-DD HH:MM (UTC).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = now / 86_400;
    let secs = now % 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

/// Howard Hinnant's civil-from-days algorithm (no chrono dependency).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Where new terminals start (expands ~ and $VARS like the Python version).
pub fn start_directory(config: &Config) -> PathBuf {
    let raw = {
        let value = config.get_str("start-dir");
        if value.trim().is_empty() { "~".to_string() } else { value }
    };
    let expanded = expand_path(&raw);
    if Path::new(&expanded).is_dir() {
        PathBuf::from(expanded)
    } else {
        home_dir()
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Expand $VARS and ~/ (the shell does the rest).
pub fn expand_path(path: &str) -> String {
    let mut out = String::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '~' && out.is_empty() {
            out.push_str(&home_dir().to_string_lossy());
        } else if c == '$' {
            let mut name = String::new();
            while let Some(&n) = chars.peek() {
                if n.is_alphanumeric() || n == '_' {
                    name.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                out.push('$');
            } else {
                out.push_str(&std::env::var(&name).unwrap_or_default());
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The shell to spawn: setting → $SHELL → /bin/bash.
pub fn shell_path(config: &Config) -> String {
    let setting = config.get_str("shell").trim().to_string();
    if !setting.is_empty() && Path::new(&setting).exists() {
        return setting;
    }
    let env_shell = std::env::var("SHELL").unwrap_or_default();
    if !env_shell.is_empty() && Path::new(&env_shell).exists() {
        return env_shell;
    }
    "/bin/bash".into()
}
