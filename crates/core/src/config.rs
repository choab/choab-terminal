//! Settings, workspaces and session state for Choab Terminal.
//!
//! Everything lives in one JSON file (`~/.config/choab-terminal/config.json`):
//! { "settings": {...}, "workspaces": {...}, "snippets": [], "session": [...] }.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{Map, Value};

pub const APP_ID: &str = "io.github.choab.ChoabTerminal";
pub const APP_NAME: &str = "Choab Terminal";
pub const VERSION: &str = "0.4.4";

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
        "show-inline-checkpoints": false,
        "clean-mode": true,
        "workspace-mode": "terminals",
        "subagent-height": 280,
        "agent-model-mode": "auto",
        "model-fast": "commandcode/deepseek/deepseek-v4.1-flash",
        "model-ui": "commandcode/meta/muse-ember",
        "model-reasoning": "antigravity/gemini-4-argon",
        "model-review": "auto",
        "model-default": "auto",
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
        "confirm-close": true,
        "confirm-exit": true,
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

    pub fn remove_recent_layout_by_path(&mut self, path: &Path) {
        ensure_sections(&mut self.data);
        let target = path.to_string_lossy();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(list) = self.data.get_mut("recent-layouts").and_then(Value::as_array_mut) {
            list.retain(|entry| {
                let same_path = entry
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p == target);
                let same_stem = !stem.is_empty()
                    && entry.get("path").and_then(Value::as_str).is_none()
                    && entry
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(&stem));
                !(same_path || same_stem)
            });
        }
        self.save();
    }

    pub fn clear_recent_layouts(&mut self) {
        ensure_sections(&mut self.data);
        if let Some(list) = self.data.get_mut("recent-layouts").and_then(Value::as_array_mut) {
            list.clear();
        }
        self.save();
    }

    // -- persistent memory (pane settings, task routing rules, notes) -----
    pub fn memory(&self) -> &Map<String, Value> {
        static EMPTY: LazyLock<Map<String, Value>> = LazyLock::new(Default::default);
        self.data.get("memory").and_then(Value::as_object).unwrap_or(&EMPTY)
    }

    pub fn remember_pane(
        &mut self,
        pane_id: &str,
        model: Option<&str>,
        height: Option<i32>,
        role: Option<&str>,
        cwd: Option<&str>,
    ) {
        let id = pane_id.trim();
        if id.is_empty() {
            return;
        }
        ensure_sections(&mut self.data);
        let mem = self.data["memory"].as_object_mut().unwrap();
        let panes = mem
            .entry("panes")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        let entry = panes
            .entry(id.to_string())
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
            entry.insert("model".into(), Value::String(m.trim().to_string()));
        }
        if let Some(h) = height.filter(|&h| h >= 100) {
            entry.insert("height".into(), Value::Number(h.into()));
        }
        if let Some(r) = role.filter(|s| !s.trim().is_empty()) {
            entry.insert("role".into(), Value::String(r.trim().to_string()));
        }
        if let Some(c) = cwd.filter(|s| !s.trim().is_empty()) {
            entry.insert("cwd".into(), Value::String(c.trim().to_string()));
        }
        entry.insert("updated".into(), Value::String(timestamp()));
        self.save();
    }

    pub fn pane_memory(&self, pane_id: &str) -> Option<Value> {
        self.memory()
            .get("panes")
            .and_then(Value::as_object)
            .and_then(|p| p.get(pane_id.trim()))
            .cloned()
    }

    pub fn remembered_pane_height(&self, pane_id: &str) -> Option<i32> {
        self.pane_memory(pane_id)
            .and_then(|v| v.get("height").and_then(Value::as_i64))
            .map(|h| (h as i32).clamp(110, 2200))
    }

    pub fn remembered_pane_model(&self, pane_id: &str) -> Option<String> {
        self.pane_memory(pane_id)
            .and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string))
            .filter(|s| !s.is_empty())
    }

    pub fn task_rules(&self) -> Map<String, Value> {
        self.memory()
            .get("task-rules")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_task_rule(&mut self, pattern: &str, model: &str) {
        let pat = pattern.trim().to_lowercase();
        let m = model.trim();
        if pat.is_empty() || m.is_empty() {
            return;
        }
        ensure_sections(&mut self.data);
        let mem = self.data["memory"].as_object_mut().unwrap();
        let rules = mem
            .entry("task-rules")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        rules.insert(pat, Value::String(m.to_string()));
        self.save();
    }

    pub fn remove_task_rule(&mut self, pattern: &str) -> bool {
        ensure_sections(&mut self.data);
        let removed = self.data["memory"]
            .as_object_mut()
            .and_then(|m| m.get_mut("task-rules"))
            .and_then(Value::as_object_mut)
            .and_then(|r| r.remove(&pattern.trim().to_lowercase()))
            .is_some();
        if removed {
            self.save();
        }
        removed
    }

    pub fn model_score_overrides(&self) -> Map<String, Value> {
        self.memory()
            .get("model-scores")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_model_score_override(
        &mut self,
        model_id: &str,
        efficacy: Option<u8>,
        input_cost: Option<f64>,
        output_cost: Option<f64>,
        best_for: Option<&str>,
    ) {
        let key = model_id.trim();
        if key.is_empty() {
            return;
        }
        ensure_sections(&mut self.data);
        let mem = self.data["memory"].as_object_mut().unwrap();
        let scores = mem
            .entry("model-scores")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        let entry = scores
            .entry(key.to_string())
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        if let Some(eff) = efficacy {
            entry.insert("efficacy".into(), Value::Number((eff.clamp(1, 100)).into()));
        }
        if let Some(ic) = input_cost.filter(|v| v.is_finite() && *v >= 0.0) {
            entry.insert("input_cost".into(), serde_json::json!(ic));
        }
        if let Some(oc) = output_cost.filter(|v| v.is_finite() && *v >= 0.0) {
            entry.insert("output_cost".into(), serde_json::json!(oc));
        }
        if let Some(bf) = best_for.map(str::trim).filter(|s| !s.is_empty()) {
            entry.insert("best_for".into(), Value::String(bf.to_string()));
        }
        self.save();
    }

    pub fn remove_model_score_override(&mut self, model_id: &str) -> bool {
        ensure_sections(&mut self.data);
        let removed = self.data["memory"]
            .as_object_mut()
            .and_then(|m| m.get_mut("model-scores"))
            .and_then(Value::as_object_mut)
            .and_then(|r| r.remove(model_id.trim()))
            .is_some();
        if removed {
            self.save();
        }
        removed
    }

    pub fn discover_pi_models_scored(&self) -> Vec<PiModelInfo> {
        let mut models = discover_pi_models();
        let overrides = self.model_score_overrides();
        if !overrides.is_empty() {
            for m in &mut models {
                if let Some(ov) = overrides.get(&m.id).and_then(Value::as_object) {
                    if let Some(eff) = ov.get("efficacy").and_then(Value::as_u64) {
                        m.efficacy = (eff as u8).clamp(1, 100);
                    }
                    if let Some(ic) = ov.get("input_cost").and_then(Value::as_f64) {
                        m.input_cost = ic.max(0.0);
                        m.cost_estimated = false;
                    }
                    if let Some(oc) = ov.get("output_cost").and_then(Value::as_f64) {
                        m.output_cost = oc.max(0.0);
                        m.cost_estimated = false;
                    }
                    if let Some(bf) = ov.get("best_for").and_then(Value::as_str) {
                        if !bf.trim().is_empty() {
                            m.best_for = bf.trim().to_string();
                        }
                    }
                    let (tier, val) = compute_price_efficacy_score(m.efficacy, m.input_cost, m.output_cost);
                    m.price_tier = tier.to_string();
                    m.value_score = val;
                }
            }
        }
        models
    }

    pub fn set_memory_note(&mut self, key: &str, value: &str) {
        let k = key.trim();
        if k.is_empty() {
            return;
        }
        ensure_sections(&mut self.data);
        let mem = self.data["memory"].as_object_mut().unwrap();
        let notes = mem
            .entry("notes")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .unwrap();
        notes.insert(
            k.to_string(),
            serde_json::json!({
                "value": value.trim(),
                "updated": timestamp(),
            }),
        );
        self.save();
    }

    pub fn get_memory_note(&self, key: &str) -> Option<String> {
        self.memory()
            .get("notes")
            .and_then(Value::as_object)
            .and_then(|n| n.get(key.trim()))
            .and_then(|v| {
                v.get("value")
                    .and_then(Value::as_str)
                    .or_else(|| v.as_str())
                    .map(str::to_string)
            })
    }

    pub fn remove_memory_note(&mut self, key: &str) -> bool {
        ensure_sections(&mut self.data);
        let removed = self.data["memory"]
            .as_object_mut()
            .and_then(|m| m.get_mut("notes"))
            .and_then(Value::as_object_mut)
            .and_then(|n| n.remove(key.trim()))
            .is_some();
        if removed {
            self.save();
        }
        removed
    }

    pub fn memory_notes(&self) -> Map<String, Value> {
        self.memory()
            .get("notes")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    // -- Pi model discovery & Auto-Mode task routing ---------------------
    pub fn resolve_model_for_task(
        &self,
        requested: &str,
        task_hint: &str,
        pane_id: &str,
    ) -> ResolvedModel {
        resolve_model_with_config(self, requested, task_hint, pane_id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PiModelInfo {
    pub id: String,
    pub label: String,
    pub provider: String,
    pub reasoning: bool,
    pub enabled: bool,
    pub is_default: bool,
    /// USD per 1M input tokens (real from Pi catalog when available, else estimated)
    pub input_cost: f64,
    /// USD per 1M output tokens
    pub output_cost: f64,
    pub cost_estimated: bool,
    /// Compact price band: "$" .. "$$$$$"
    pub price_tier: String,
    /// Capability / coding efficacy score (1..=100)
    pub efficacy: u8,
    /// Price-vs-efficacy optimization score (1..=100; higher = better bang-for-buck)
    pub value_score: u8,
    /// Recommended task types for this model
    pub best_for: String,
    pub context_window: Option<u64>,
}

/// Compute `(price_tier, value_score)` from efficacy (1..=100) and USD/1M input/output costs.
/// Uses a 3:1 input:output blended token cost (typical for coding agents) with a logarithmic
/// cost penalty so cheap-yet-capable models rank highest for routine work while frontier models
/// remain clearly visible by their raw efficacy.
pub fn compute_price_efficacy_score(efficacy: u8, input_cost: f64, output_cost: f64) -> (&'static str, u8) {
    let blended = ((3.0 * input_cost.max(0.0)) + output_cost.max(0.0)) / 4.0;
    let tier = if blended <= 0.75 {
        "$"
    } else if blended <= 1.80 {
        "$$"
    } else if blended <= 4.00 {
        "$$$"
    } else if blended <= 8.00 {
        "$$$$"
    } else {
        "$$$$$"
    };
    let cost_penalty = (1.0 + blended / 0.25).ln() * 10.5;
    let value = (efficacy as f64 + 22.0 - cost_penalty)
        .round()
        .clamp(1.0, 99.0) as u8;
    (tier, value)
}

fn canonical_model_slug(id: &str) -> String {
    let lower = id.trim().to_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(&lower);
    if tail == "deepseek-v4.1-flash" || tail == "deepseek-v4-flash" {
        "deepseek-flash".to_string()
    } else {
        tail.to_string()
    }
}

/// Infer `(efficacy, est_input_cost, est_output_cost, best_for)` from model family & flags.
fn estimate_model_profile(id: &str, label: &str, reasoning: bool) -> (u8, f64, f64, &'static str) {
    let hay = format!("{} {}", id.to_lowercase(), label.to_lowercase());
    if hay.contains("opus") {
        (99, 5.0, 25.0, "frontier escalations / hardest design & audits")
    } else if hay.contains("sonnet") {
        (95, 3.0, 15.0, "full-stack coding / refactoring / tricky bugs")
    } else if hay.contains("haiku") {
        (85, 0.80, 4.0, "fast structured edits / quick review")
    } else if hay.contains("fable") {
        (91, 2.0, 10.0, "writing / specs / balanced coding")
    } else if hay.contains("gemini-4-argon") || hay.contains("argon") {
        (93, 0.75, 3.75, "hard reasoning / architecture / parsers / core")
    } else if hay.contains("gemini-4-hydrogen") {
        (94, 1.50, 7.50, "deep reasoning / complex systems")
    } else if hay.contains("gemini-4-carbon") || hay.contains("gemini-4-neon") {
        (88, 0.75, 3.75, "fast reasoning / coding / analysis")
    } else if hay.contains("gemini-3.8-flash") || hay.contains("gemini-3.7-flash") {
        (86, 0.75, 3.75, "fast reasoning / multimodal / review")
    } else if hay.contains("flash-lite") || hay.contains("ultrafast") || hay.contains("fast") && hay.contains("flash") {
        (77, 0.15, 0.60, "ultra-cheap / lint / boilerplate / simple scripts")
    } else if hay.contains("deepseek-v4-pro") || hay.contains("deepseek-r") {
        (90, 1.32, 3.96, "strong coding / debugging / backend")
    } else if hay.contains("deepseek") {
        (82, 0.30, 1.20, "fast / mechanical / docs / tests / verification")
    } else if hay.contains("muse-ember") || hay.contains("muse-spark") || hay.contains("muse-wonder") {
        (84, 0.40, 1.60, "UI / UX / CSS / GTK / frontend polish")
    } else if hay.contains("glm-5.3-flash") || hay.contains("glm-5.2-fast") {
        (80, 0.25, 1.00, "fast / mechanical / hotfixes / lint")
    } else if hay.contains("glm-5") {
        (86, 0.80, 3.20, "balanced coding / general tasks")
    } else if hay.contains("gpt-6") || hay.contains("gpt-5.6") {
        (95, 2.50, 12.0, "complex coding / architecture / specs")
    } else if hay.contains("codex") || hay.contains("gpt-5.4") || hay.contains("gpt-5.5") {
        (92, 2.0, 10.0, "agentic coding / refactoring")
    } else if hay.contains("gpt-oss") {
        (81, 0.60, 2.40, "low-cost general coding / tests")
    } else if hay.contains("kimi-k3") {
        (90, 1.0, 4.0, "long-context coding / reasoning")
    } else if hay.contains("kimi") {
        (85, 0.60, 2.40, "coding / code review")
    } else if hay.contains("qwen4-max") || hay.contains("qwen3.8-max") || hay.contains("qwen3.7-max") {
        (90, 1.20, 4.80, "strong coding / backend / reasoning")
    } else if hay.contains("qwen") && hay.contains("flash") {
        (81, 0.25, 1.00, "fast / boilerplate / tests")
    } else if hay.contains("qwen") {
        (84, 0.60, 2.40, "general coding / scripts")
    } else if hay.contains("minimax") && hay.contains("flash") {
        (80, 0.30, 1.20, "fast / docs / mechanical edits")
    } else if hay.contains("minimax") {
        (86, 0.80, 3.20, "general coding / UI")
    } else if hay.contains("mistral-large") {
        (88, 1.50, 4.50, "general coding / structured reasoning")
    } else if reasoning {
        (86, 1.0, 4.0, "general reasoning / coding")
    } else {
        (78, 0.50, 2.0, "general / fast tasks")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedModel {
    pub id: String,
    pub label: String,
    pub category: String,
    pub reason: String,
}

pub fn pi_agent_dir() -> PathBuf {
    home_dir().join(".pi").join("agent")
}

/// Discover models configured in `~/.pi/agent/` (`settings.json`,
/// `commandcode-models.json`, `models-store.json`, `antigravity-accounts.json`),
/// merged with Choab Terminal's built-in presets and scored by price vs. efficacy.
pub fn discover_pi_models() -> Vec<PiModelInfo> {
    discover_pi_models_at(&pi_agent_dir())
}

pub fn discover_pi_models_at(pi_dir: &Path) -> Vec<PiModelInfo> {
    let mut out: Vec<PiModelInfo> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Pre-scan real pricing & context windows from models-store.json and models.json
    let mut real_costs: std::collections::HashMap<String, (f64, f64, Option<u64>)> =
        std::collections::HashMap::new();
    let mut record_cost = |full_id: &str, m: &Value| {
        let ctx = m.get("contextWindow").and_then(Value::as_u64);
        if let Some(cost_obj) = m.get("cost").and_then(Value::as_object) {
            let ic = cost_obj.get("input").and_then(Value::as_f64);
            let oc = cost_obj.get("output").and_then(Value::as_f64);
            if let (Some(i), Some(o)) = (ic, oc) {
                real_costs.insert(full_id.to_lowercase(), (i, o, ctx));
                real_costs
                    .entry(canonical_model_slug(full_id))
                    .or_insert((i, o, ctx));
            }
        }
    };

    if let Ok(raw) = std::fs::read_to_string(pi_dir.join("models-store.json")) {
        if let Ok(Value::Object(providers)) = serde_json::from_str::<Value>(&raw) {
            for (prov, pval) in &providers {
                if let Some(models) = pval.get("models").and_then(Value::as_array) {
                    for m in models {
                        if let Some(mid) = m.get("id").and_then(Value::as_str) {
                            let full_id = if mid.starts_with(&format!("{prov}/")) {
                                mid.to_string()
                            } else {
                                format!("{prov}/{mid}")
                            };
                            record_cost(&full_id, m);
                        }
                    }
                }
            }
        }
    }

    if let Ok(raw) = std::fs::read_to_string(pi_dir.join("models.json")) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(providers) = val.get("providers").and_then(Value::as_object) {
                for (prov, pval) in providers {
                    if let Some(models) = pval.get("models").and_then(Value::as_array) {
                        for m in models {
                            if let Some(mid) = m.get("id").and_then(Value::as_str) {
                                let full_id = format!("{prov}/{mid}");
                                record_cost(&full_id, m);
                            }
                        }
                    }
                }
            }
        }
    }

    let settings_val = std::fs::read_to_string(pi_dir.join("settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());

    let default_provider = settings_val
        .as_ref()
        .and_then(|v| v.get("defaultProvider").and_then(Value::as_str))
        .unwrap_or("commandcode")
        .to_string();
    let default_model_raw = settings_val
        .as_ref()
        .and_then(|v| v.get("defaultModel").and_then(Value::as_str))
        .unwrap_or("deepseek/deepseek-v4.1-flash")
        .to_string();
    let pi_default_full = if default_model_raw.starts_with(&format!("{default_provider}/")) {
        default_model_raw.clone()
    } else {
        format!("{default_provider}/{default_model_raw}")
    };

    let enabled_set: std::collections::HashSet<String> = settings_val
        .as_ref()
        .and_then(|v| v.get("enabledModels").and_then(Value::as_array))
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut push_model = |id: String,
                          label: String,
                          provider: String,
                          reasoning: bool,
                          explicit_cost: Option<(f64, f64)>,
                          ctx: Option<u64>| {
        if id.is_empty() || !seen.insert(id.clone()) {
            return;
        }
        let is_default = id.eq_ignore_ascii_case(&pi_default_full)
            || id.eq_ignore_ascii_case(&default_model_raw);
        let enabled = is_default || enabled_set.contains(&id);
        let (efficacy, est_in, est_out, best_for) = estimate_model_profile(&id, &label, reasoning);
        let (input_cost, output_cost, cost_estimated, resolved_ctx) =
            if let Some((ic, oc)) = explicit_cost {
                (ic, oc, false, ctx)
            } else if let Some((ic, oc, c)) = real_costs
                .get(&id.to_lowercase())
                .or_else(|| real_costs.get(&canonical_model_slug(&id)))
                .copied()
            {
                (ic, oc, false, ctx.or(c))
            } else {
                (est_in, est_out, true, ctx)
            };
        let (tier, value_score) = compute_price_efficacy_score(efficacy, input_cost, output_cost);
        out.push(PiModelInfo {
            id,
            label,
            provider,
            reasoning,
            enabled,
            is_default,
            input_cost,
            output_cost,
            cost_estimated,
            price_tier: tier.to_string(),
            efficacy,
            value_score,
            best_for: best_for.to_string(),
            context_window: resolved_ctx,
        });
    };

    // 1. Always ensure Pi's active default model is first if present
    if !pi_default_full.trim().is_empty() {
        push_model(
            pi_default_full.clone(),
            format!("{default_model_raw} (Pi Default)"),
            default_provider.clone(),
            true,
            None,
            None,
        );
    }

    // 2. Core vetted presets
    for (id, label, provider, reasoning) in [
        (
            "commandcode/deepseek/deepseek-v4.1-flash",
            "DeepSeek V4.1 Flash",
            "commandcode",
            true,
        ),
        (
            "commandcode/meta/muse-ember",
            "Muse Ember",
            "commandcode",
            true,
        ),
        (
            "antigravity/gemini-4-argon",
            "Gemini 4 Argon",
            "antigravity",
            true,
        ),
        (
            "commandcode/z-ai/glm-5.3-flash",
            "GLM-5.3 Flash",
            "commandcode",
            true,
        ),
    ] {
        push_model(
            id.to_string(),
            label.to_string(),
            provider.to_string(),
            reasoning,
            None,
            None,
        );
    }

    // 3. Enabled models from settings.json
    for m in &enabled_set {
        let prov = m.split('/').next().unwrap_or(&default_provider).to_string();
        push_model(m.clone(), m.clone(), prov, true, None, None);
    }

    // 4. models-store.json (has exact pricing — prioritize before commandcode-models.json)
    if let Ok(raw) = std::fs::read_to_string(pi_dir.join("models-store.json")) {
        if let Ok(Value::Object(providers)) = serde_json::from_str::<Value>(&raw) {
            for (prov, pval) in providers {
                if let Some(models) = pval.get("models").and_then(Value::as_array) {
                    for m in models {
                        let Some(mid) = m.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        let full_id = if mid.starts_with(&format!("{prov}/")) {
                            mid.to_string()
                        } else {
                            format!("{prov}/{mid}")
                        };
                        let name = m
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(mid)
                            .to_string();
                        let reasoning = m
                            .get("reasoning")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let cost = m.get("cost").and_then(Value::as_object).and_then(|c| {
                            Some((c.get("input")?.as_f64()?, c.get("output")?.as_f64()?))
                        });
                        let ctx = m.get("contextWindow").and_then(Value::as_u64);
                        push_model(full_id, name, prov.clone(), reasoning, cost, ctx);
                    }
                }
            }
        }
    }

    // 5. commandcode-models.json
    if let Ok(raw) = std::fs::read_to_string(pi_dir.join("commandcode-models.json")) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(models) = val.get("models").and_then(Value::as_array) {
                for m in models {
                    let Some(mid) = m.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let full_id = if mid.starts_with("commandcode/") {
                        mid.to_string()
                    } else {
                        format!("commandcode/{mid}")
                    };
                    let name = m
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(mid)
                        .to_string();
                    let reasoning = m
                        .get("reasoning")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let cost = m.get("cost").and_then(Value::as_object).and_then(|c| {
                        Some((c.get("input")?.as_f64()?, c.get("output")?.as_f64()?))
                    });
                    let ctx = m.get("contextWindow").and_then(Value::as_u64);
                    push_model(full_id, name, "commandcode".into(), reasoning, cost, ctx);
                }
            }
        }
    }

    out
}

pub fn classify_task_category(task_hint: &str, pane_id: &str) -> &'static str {
    let combined = format!("{} {}", pane_id, task_hint).to_lowercase();
    let tokens: Vec<&str> = combined
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let has_token = |words: &[&str]| {
        words.iter().any(|w| {
            tokens.iter().any(|tok| {
                *tok == *w
                    || (w.len() >= 4 && (tok.starts_with(w) || tok.ends_with(w)))
                    || (*w == "ui" && (tok.starts_with("ui") || tok.ends_with("ui")))
                    || (*w == "ux" && (tok.starts_with("ux") || tok.ends_with("ux")))
            })
        })
    };

    if has_token(&[
        "ui", "ux", "css", "gtk", "gtk4", "style", "theme", "web", "vue", "react",
        "frontend", "design", "polish", "tabstrip", "view", "widget", "html", "modal",
        "dialog", "sidebar", "header", "cursor", "scroll",
    ]) {
        "ui"
    } else if has_token(&[
        "arch", "parser", "math", "algorithm", "compiler", "rust", "core", "security",
        "concurrency", "concurrent", "deadlock", "mutex", "pty", "protocol", "hard",
        "complex", "argon", "refactor", "optimize", "engine", "memory",
    ]) {
        "reasoning"
    } else if has_token(&[
        "test", "tests", "testing", "qa", "verify", "check", "audit", "review", "spec",
        "bench", "ci", "tester", "checker",
    ]) {
        "review"
    } else if has_token(&[
        "fast", "doc", "docs", "readme", "ship", "build", "package", "lint", "format",
        "scaffold", "boilerplate", "clean", "rename", "script",
    ]) {
        "fast"
    } else {
        "default"
    }
}

fn match_alias_or_catalog(input: &str, catalog: &[PiModelInfo]) -> Option<(String, String)> {
    let clean = input.trim();
    let lower = clean.to_lowercase();
    if lower.is_empty() {
        return None;
    }

    // Built-in short aliases
    match lower.as_str() {
        "deepseek" | "deepseek-flash" | "deepseek-v4.1-flash" => {
            return Some((
                "commandcode/deepseek/deepseek-v4.1-flash".into(),
                "DeepSeek V4.1 Flash".into(),
            ));
        }
        "muse" | "ember" | "muse-ember" | "meta/muse-ember" => {
            return Some((
                "commandcode/meta/muse-ember".into(),
                "Muse Ember".into(),
            ));
        }
        "argon" | "gemini-4-argon" | "antigravity/gemini-4-argon" => {
            return Some((
                "antigravity/gemini-4-argon".into(),
                "Gemini 4 Argon".into(),
            ));
        }
        "glm" | "glm-5.3-flash" | "z-ai/glm-5.3-flash" => {
            return Some((
                "commandcode/z-ai/glm-5.3-flash".into(),
                "GLM-5.3 Flash".into(),
            ));
        }
        "pi-default" | "pi" => {
            if let Some(def) = catalog.iter().find(|m| m.is_default) {
                return Some((def.id.clone(), def.label.clone()));
            }
        }
        _ => {}
    }

    // Exact match in discovered Pi catalog
    if let Some(found) = catalog.iter().find(|m| {
        m.id.eq_ignore_ascii_case(clean)
            || m.id
                .strip_prefix("commandcode/")
                .is_some_and(|s| s.eq_ignore_ascii_case(clean))
    }) {
        return Some((found.id.clone(), found.label.clone()));
    }

    // Substring match in discovered Pi catalog
    if let Some(found) = catalog.iter().find(|m| {
        m.id.to_lowercase().contains(&lower) || m.label.to_lowercase().contains(&lower)
    }) {
        return Some((found.id.clone(), found.label.clone()));
    }

    // Accept explicit provider/model strings directly so any Pi model works
    if clean.contains('/') {
        return Some((clean.to_string(), clean.to_string()));
    }
    None
}

fn resolve_model_with_config(
    config: &Config,
    requested: &str,
    task_hint: &str,
    pane_id: &str,
) -> ResolvedModel {
    let catalog = discover_pi_models();
    let req = requested.trim();
    let req_lower = req.to_lowercase();
    let global_mode = config.get_str("agent-model-mode");

    // 1. Check user's custom task-rules in memory first
    let rules = config.task_rules();
    if !rules.is_empty() {
        let hay = format!("{} {} {}", req_lower, pane_id.to_lowercase(), task_hint.to_lowercase());
        for (pat, target_val) in &rules {
            if let Some(target_str) = target_val.as_str() {
                if !pat.is_empty() && hay.contains(&pat.to_lowercase()) {
                    if let Some((id, label)) = match_alias_or_catalog(target_str, &catalog) {
                        return ResolvedModel {
                            id,
                            label,
                            category: format!("rule:{pat}"),
                            reason: format!("matched custom task rule '{pat}'"),
                        };
                    }
                }
            }
        }
    }

    // 2. If global mode is "pi-default" and caller asked for auto/default
    if (req.is_empty() || req_lower == "auto" || req_lower == "default")
        && global_mode == "pi-default"
    {
        if let Some(def) = catalog.iter().find(|m| m.is_default) {
            return ResolvedModel {
                id: def.id.clone(),
                label: def.label.clone(),
                category: "pi-default".into(),
                reason: "agent-model-mode is set to pi-default".into(),
            };
        }
    }

    // 3. Explicit non-category model request (when not "auto")
    if !req.is_empty()
        && !matches!(
            req_lower.as_str(),
            "auto" | "fast" | "ui" | "reasoning" | "review" | "default"
        )
    {
        if let Some((id, label)) = match_alias_or_catalog(req, &catalog) {
            return ResolvedModel {
                id,
                label,
                category: "explicit".into(),
                reason: format!("requested model '{req}'"),
            };
        }
    }

    // 4. Determine task category (either explicitly passed as req, or classified by Auto-Mode)
    let category = match req_lower.as_str() {
        "fast" | "ui" | "reasoning" | "review" | "default" => req_lower.as_str(),
        _ => {
            // Check if pane has a remembered model when no task hint is provided
            if task_hint.trim().is_empty() && !pane_id.trim().is_empty() {
                if let Some(rem) = config.remembered_pane_model(pane_id) {
                    if let Some((id, label)) = match_alias_or_catalog(&rem, &catalog) {
                        return ResolvedModel {
                            id,
                            label,
                            category: "remembered".into(),
                            reason: format!("remembered model for pane '{pane_id}'"),
                        };
                    }
                }
            }
            classify_task_category(task_hint, pane_id)
        }
    };

    let setting_key = match category {
        "fast" => "model-fast",
        "ui" => "model-ui",
        "reasoning" => "model-reasoning",
        "review" => "model-review",
        _ => "model-default",
    };

    let mut configured = config.get_str(setting_key);
    if configured.trim().is_empty() || configured.eq_ignore_ascii_case("auto") {
        // Fallback cascade for "auto" inside a category
        configured = match category {
            "ui" => config.get_str("model-ui"),
            "reasoning" => config.get_str("model-reasoning"),
            "review" => config.get_str("model-fast"),
            "fast" => config.get_str("model-fast"),
            _ => {
                // For general/default in auto mode, check Pi's default model first
                if let Some(def) = catalog.iter().find(|m| m.is_default) {
                    def.id.clone()
                } else {
                    config.get_str("model-fast")
                }
            }
        };
    }

    if configured.trim().is_empty() || configured.eq_ignore_ascii_case("auto") {
        configured = "commandcode/deepseek/deepseek-v4.1-flash".into();
    }

    let (id, label) = match_alias_or_catalog(&configured, &catalog)
        .unwrap_or_else(|| (configured.clone(), configured));

    ResolvedModel {
        id,
        label,
        category: category.to_string(),
        reason: format!("auto-routed to '{category}' category ({setting_key})"),
    }
}

fn empty_data() -> Map<String, Value> {
    serde_json::from_str(
        r#"{ "settings": {}, "workspaces": {}, "snippets": [], "session": [], "recent-layouts": [], "memory": {} }"#,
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
    if !data.get("memory").is_some_and(Value::is_object) {
        data.insert("memory".into(), Value::Object(Map::new()));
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
