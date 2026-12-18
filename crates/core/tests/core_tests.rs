use choab_core::config::Config;
use choab_core::themes;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

static THEME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "grove-{tag}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn close_on_exit_default_is_true() {
    let cfg = Config::at(Path::new("/nonexistent-grove-test/config.json"));
    assert_eq!(cfg.get("close-on-exit"), Some(Value::Bool(true)));
}

#[test]
fn bell_default_is_visual() {
    let cfg = Config::at(Path::new("/nonexistent-grove-test/config.json"));
    assert_eq!(cfg.get_str("bell"), "visual");
}

#[test]
fn save_load_roundtrip() {
    let dir = TempDir::new("rt");
    let path = dir.path().join("config.json");
    {
        let mut cfg = Config::at(&path);
        cfg.set("font-scale", json!(1.5));
    }
    let cfg = Config::at(&path);
    assert_eq!(cfg.get_f64("font-scale"), 1.5);
}

#[test]
fn bell_bool_migration() {
    let dir = TempDir::new("bell");
    let path = dir.path().join("config.json");
    std::fs::write(&path, json!({"settings": {"bell": false}}).to_string()).unwrap();
    let cfg = Config::at(&path);
    assert_eq!(cfg.get_str("bell"), "none");
    std::fs::write(&path, json!({"settings": {"bell": true}}).to_string()).unwrap();
    let cfg = Config::at(&path);
    assert_eq!(cfg.get_str("bell"), "visual");
}

#[test]
fn corrupt_backup_does_not_overwrite() {
    let dir = TempDir::new("corrupt");
    let path = dir.path().join("config.json");
    std::fs::write(&path, "not json").unwrap();
    let broken = dir.path().join("config.json.broken");
    std::fs::write(&broken, "old").unwrap();
    let _cfg = Config::at(&path);
    assert!(path.exists());
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), "old");
    assert!(dir.path().join("config.json.broken-1").exists());
}

#[test]
fn workspace_and_snippets() {
    let dir = TempDir::new("ws");
    let mut cfg = Config::at(&dir.path().join("config.json"));
    cfg.save_workspace("dev", json!([{"type": "term", "cwd": "~"}]));
    assert!(cfg.workspaces().contains_key("dev"));
    assert!(cfg.delete_workspace("dev"));
    assert!(!cfg.workspaces().contains_key("dev"));
    cfg.add_snippet("logs", "tail -f /var/log/x");
    assert_eq!(cfg.data["snippets"][0]["command"], "tail -f /var/log/x");
    cfg.remove_snippet("logs");
    assert_eq!(cfg.data["snippets"].as_array().unwrap().len(), 0);
}

// ---------------- themes ----------------

#[test]
fn catalogue_is_curated_and_distinct() {
    let _guard = THEME_LOCK.lock().unwrap();
    themes::reload_user_themes_from(Path::new("/nonexistent-grove-test/themes.json"));
    // 8 hand-crafted themes (4 deep dark + 4 opposite light) plus `system`.
    assert_eq!(
        themes::order(),
        vec![
            "system",
            "sweet-ambar-blue",
            "tokyo-night",
            "dracula",
            "gruvbox-dark",
            "github-light",
            "tokyo-day",
            "catppuccin-latte",
            "gruvbox-light",
        ]
    );

    for id in ["sweet-ambar-blue", "tokyo-night", "dracula", "gruvbox-dark"] {
        let t = themes::get(Some(id));
        assert_eq!(t.kind, "dark", "{id} must be dark");
        assert_ne!(t.sidebar, t.header, "{id} should separate sidebar and header tones");
    }
    for id in ["github-light", "tokyo-day", "catppuccin-latte", "gruvbox-light"] {
        let t = themes::get(Some(id));
        assert_eq!(t.kind, "light", "{id} must be light");
    }
}

#[test]
fn known_theme_and_custom_flag() {
    let theme = themes::get(Some("dracula"));
    assert_eq!(theme.id, "dracula");
    assert!(theme.custom());
}

#[test]
fn unknown_theme_falls_back_to_system() {
    assert_eq!(themes::get(Some("no-such-theme")).id, "system");
    assert_eq!(themes::get(None).id, "system");
}

fn write_themes_file(dir: &TempDir, data: &Value) -> PathBuf {
    let path = dir.path().join("themes.json");
    std::fs::write(&path, serde_json::to_string(data).unwrap()).unwrap();
    path
}

#[test]
fn user_theme_load_derive_and_lookup() {
    let _guard = THEME_LOCK.lock().unwrap();
        let dir = TempDir::new("ut");
        let path = write_themes_file(
            &dir,
            &json!({
                "$comment": "docs",
                "midnight": {"name": "Midnight", "kind": "dark",
                             "bg": "#0b0f14", "fg": "#c9d1d9", "accent": "#39c5cf"}
            }),
        );
        let loaded = themes::reload_user_themes_from(&path);
        assert!(loaded.contains(&"user:midnight".to_string()));
        let theme = themes::get(Some("user:midnight"));
        assert_eq!(theme.kind, "dark");
        assert_eq!(theme.accent, "#39c5cf");
        assert_eq!(theme.source, "user");
        assert_eq!(theme.header, themes::mix("#0b0f14", "#c9d1d9", 0.06));
        assert_eq!(theme.palette.len(), 16);
        assert!(themes::order().iter().any(|id| id == "user:midnight"));
        assert!(themes::is_user("user:midnight"));
}

#[test]
fn invalid_user_entries_are_skipped() {
    let _guard = THEME_LOCK.lock().unwrap();
        let dir = TempDir::new("ut-invalid");
        let path = write_themes_file(
            &dir,
            &json!({
                "good": {"kind": "light", "bg": "#fff", "fg": "#333"},
                "nope": {"bg": "zzz", "fg": "#333"},
                "empty": "not a dict"
            }),
        );
        let loaded = themes::reload_user_themes_from(&path);
        assert_eq!(loaded, vec!["user:good".to_string()]);
        assert_eq!(themes::get(Some("user:good")).kind, "light");
}

#[test]
fn user_theme_upsert_delete_roundtrip() {
    let _guard = THEME_LOCK.lock().unwrap();
        let dir = TempDir::new("ut-roundtrip");
        let path = dir.path().join("themes.json");
        let theme = themes::from_dict(
            "user:dusk",
            &json!({"name": "Dusk", "kind": "dark", "bg": "#1a1b26", "fg": "#c0caf5"}),
        )
        .unwrap();
        themes::upsert_user_theme_at(&theme, &path).unwrap();
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(stored.contains("\"dusk\""));
        themes::reload_user_themes_from(&path);
        assert_eq!(themes::get(Some("user:dusk")).name, "Dusk");
        assert!(themes::delete_user_theme_at("user:dusk", &path).unwrap());
        assert!(!themes::delete_user_theme_at("user:dusk", &path).unwrap());
}

#[test]
fn reload_prunes_old_user_themes() {
    let _guard = THEME_LOCK.lock().unwrap();
        let dir = TempDir::new("ut-prune");
        let path = write_themes_file(
            &dir,
            &json!({"a": {"bg": "#000000", "fg": "#ffffff"}}),
        );
        themes::reload_user_themes_from(&path);
        assert!(themes::is_user("user:a"));
        write_themes_file(&dir, &json!({"b": {"bg": "#000000", "fg": "#ffffff"}}));
        themes::reload_user_themes_from(&path);
        assert!(!themes::is_user("user:a"));
        assert!(!themes::order().iter().any(|id| id == "user:a"));
        assert!(themes::is_user("user:b"));
}

#[test]
fn header_styles_derive() {
    let theme = themes::get(Some("dracula"));
    assert_eq!(theme.header_color("tinted"), theme.header);
    assert_eq!(theme.header_color("flat"), theme.bg);
    assert_eq!(theme.header_color("accent"), themes::mix(&theme.bg, &theme.accent, 0.18));
}

// ---------------- layouts ----------------

use choab_core::layouts;

fn sample_document() -> serde_json::Value {
    json!({
        "format": "choab-layout", "version": 1,
        "name": "dev-web", "commands": "run",
        "window": {"width": 1200, "height": 800, "sidebar": 200},
        "tabs": [
            {"title": "web", "layout": {
                "type": "split", "orientation": "h", "ratio": 0.6,
                "a": {"type": "terminal", "cwd": "~/web", "command": "npm run dev"},
                "b": {"type": "terminal", "cwd": "~/web", "id": "docs"}
            }},
            {"title": "logs", "layout": {"type": "terminal", "cwd": "/var/log",
                                         "command": "journalctl -f", "mode": "type"}}
        ]
    })
}

#[test]
fn layout_validates_a_good_document() {
    assert!(layouts::validate(&sample_document()).is_empty());
}

#[test]
fn layout_rejects_unknown_keys_and_duplicate_ids() {
    let mut doc = sample_document();
    doc["nope"] = json!(1);
    doc["tabs"][0]["layout"]["a"]["id"] = json!("docs");
    let problems = layouts::validate(&doc);
    assert!(problems.iter().any(|p| p.contains("unknown key")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("duplicate terminal id")), "{problems:?}");
}

#[test]
fn layout_rejects_bad_ratio_and_orientation() {
    let doc = json!({
        "tabs": [{"layout": {"type": "split", "orientation": "x", "ratio": 0.99,
                   "a": {"type": "term"}, "b": {"type": "term"}}}]
    });
    let problems = layouts::validate(&doc);
    assert!(problems.iter().any(|p| p.contains("orientation")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("ratio")), "{problems:?}");
}

#[test]
fn layout_normalises_defaults() {
    let normalised = layouts::normalise(&json!({
        "tabs": [{"layout": {"type": "term"}}]
    }));
    assert_eq!(normalised["format"], layouts::FORMAT);
    assert_eq!(normalised["version"], layouts::VERSION);
    assert_eq!(normalised["commands"], "ask");
    assert_eq!(normalised["name"], "layout");
    let tab = &normalised["tabs"][0];
    assert_eq!(tab["title"], "tab 1");
    assert_eq!(tab["layout"]["cwd"], "~");
    assert_eq!(tab["layout"]["command"], "");
    assert_eq!(tab["layout"]["type"], "terminal");
}

#[test]
fn layout_state_resolves_modes() {
    let state = layouts::state_from_document(&sample_document(), None);
    // document default is "run"; the logs tab overrides with "type"
    assert_eq!(state["tabs"][0]["a"]["mode"], "run");
    assert_eq!(state["tabs"][0]["type"], "split");
    assert_eq!(state["tabs"][1]["mode"], "type");
    assert_eq!(state["size"][0], 1200);
    assert_eq!(state["sidebar"], 200);
    // an explicit override wins over the document default
    let state = layouts::state_from_document(&sample_document(), Some("skip"));
    assert_eq!(state["tabs"][0]["a"]["mode"], "skip");
    assert_eq!(state["tabs"][1]["mode"], "type");
}

#[test]
fn layout_pending_marks_commands_skipped() {
    assert!(layouts::has_commands(&sample_document()));
    let mut tabs = layouts::state_from_document(&sample_document(), Some("run"))["tabs"]
        .as_array()
        .cloned()
        .unwrap();
    layouts::mark_pending(&mut tabs);
    assert_eq!(tabs[0]["a"]["mode"], "skip");
    assert_eq!(tabs[1]["mode"], "skip");
}

#[test]
fn layout_roundtrips_through_a_file() {
    let dir = TempDir::new("layout-file");
    let path = dir.path().join("dev-web.json");
    let document = sample_document();
    layouts::write_file(&path, &document).unwrap();
    let read = layouts::read_file(&path).unwrap();
    assert_eq!(read["name"], "dev-web");
    assert_eq!(read["tabs"][1]["title"], "logs");
    // unknown keys make the file invalid
    std::fs::write(&path, json!({"tabs": [], "oops": 1}).to_string()).unwrap();
    assert!(layouts::read_file(&path).is_err());
}

#[test]
fn layout_document_from_state_roundtrip() {
    let trees = vec![
        json!({"type": "split", "orientation": "v", "ratio": 0.5,
               "a": {"type": "term", "cwd": "~", "command": ""},
               "b": {"type": "term", "cwd": "~", "command": "top", "id": "mon"}}),
    ];
    let document = layouts::document_from_state("saved", &trees, "ask", Some((1000, 700)), Some(180));
    assert_eq!(document["name"], "saved");
    assert_eq!(document["commands"], "ask");
    assert_eq!(document["window"]["width"], 1000);
    assert!(layouts::validate(&document).is_empty(), "{:?}", layouts::validate(&document));
    let state = layouts::state_from_document(&document, None);
    assert_eq!(state["tabs"][0]["b"]["id"], "mon");
}

#[test]
fn layout_accepts_brain_height_and_model_fields() {
    let doc = json!({
        "format": "choab-layout",
        "version": 1,
        "name": "no-brain-stack",
        "commands": "skip",
        "tabs": [{
            "title": "services",
            "brain": false,
            "layout": {
                "type": "split",
                "orientation": "v",
                "ratio": 0.5,
                "a": {"type": "terminal", "id": "api", "cwd": "~", "height": 360, "model": "deepseek"},
                "b": {"type": "terminal", "id": "web", "cwd": "~", "height": 420, "model": "muse"}
            }
        }]
    });
    let problems = layouts::validate(&doc);
    assert!(problems.is_empty(), "{problems:?}");
    let norm = layouts::normalise(&doc);
    assert_eq!(norm["tabs"][0]["brain"], Value::Bool(false));
    assert_eq!(norm["tabs"][0]["layout"]["a"]["height"], json!(360));
    assert_eq!(norm["tabs"][0]["layout"]["a"]["model"], json!("deepseek"));
    let state = layouts::state_from_document(&doc, None);
    assert_eq!(state["tabs"][0]["b"]["height"], json!(420));
    assert_eq!(state["tabs"][0]["b"]["model"], json!("muse"));
}

#[test]
fn persistent_memory_and_task_model_routing_roundtrip() {
    let dir = TempDir::new("mem-models");
    let path = dir.path().join("config.json");
    {
        let mut cfg = Config::at(&path);
        assert_eq!(cfg.get_bool("clean-mode"), true);
        assert_eq!(cfg.get_bool("show-inline-checkpoints"), false);
        assert_eq!(cfg.get_str("workspace-mode"), "terminals");
        assert_eq!(cfg.get_str("agent-model-mode"), "auto");

        // Auto-classification by task description
        let ui_res = cfg.resolve_model_for_task("auto", "Polish GTK4 CSS and tabstrip UI", "webDev");
        assert_eq!(ui_res.category, "ui");
        assert_eq!(ui_res.id, "commandcode/meta/muse-ember");

        let hard_res = cfg.resolve_model_for_task("auto", "Fix Rust PTY mutex concurrency parser", "coreDev");
        assert_eq!(hard_res.category, "reasoning");
        assert_eq!(hard_res.id, "antigravity/gemini-4-argon");

        let fast_res = cfg.resolve_model_for_task("auto", "Update README docs and build script", "docDev");
        assert_eq!(fast_res.category, "fast");
        assert_eq!(fast_res.id, "commandcode/deepseek/deepseek-v4.1-flash");

        // Custom task rule overrides auto-routing
        cfg.set_task_rule(" Hotfix ", "glm");
        let rule_res = cfg.resolve_model_for_task("auto", "Apply urgent hotfix to billing", "api");
        assert_eq!(rule_res.id, "commandcode/z-ai/glm-5.3-flash");
        assert!(rule_res.category.starts_with("rule:"));

        // Remember pane height, model, and notes
        cfg.remember_pane("viewDev", Some("muse"), Some(480), Some("ui"), Some("/tmp"));
        cfg.set_memory_note("preferred-layout", "no-brain");
        cfg.set("workspace-mode", json!("brain"));
    }

    // Reload from disk and verify persistence
    let cfg = Config::at(&path);
    assert_eq!(cfg.get_str("workspace-mode"), "brain");
    assert_eq!(cfg.remembered_pane_height("viewDev"), Some(480));
    assert_eq!(cfg.remembered_pane_model("viewDev").as_deref(), Some("muse"));
    assert_eq!(cfg.get_memory_note("preferred-layout").as_deref(), Some("no-brain"));
    // When task hint is empty, remembered pane model is used in auto mode
    let rem_res = cfg.resolve_model_for_task("auto", "", "viewDev");
    assert_eq!(rem_res.category, "remembered");
    assert_eq!(rem_res.id, "commandcode/meta/muse-ember");
}

#[test]
fn discover_pi_models_from_directory() {
    let dir = TempDir::new("pi-dir");
    std::fs::write(
        dir.path().join("settings.json"),
        json!({
            "defaultProvider": "commandcode",
            "defaultModel": "claude-sonnet-5-5",
            "enabledModels": ["commandcode/claude-sonnet-5-5", "commandcode/deepseek/deepseek-v4.1-flash"]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("models-store.json"),
        json!({
            "deepseek": {
                "models": [{
                    "id": "deepseek-flash",
                    "name": "DeepSeek V4.1 Flash",
                    "reasoning": true,
                    "contextWindow": 1000000,
                    "cost": {"input": 0.3, "output": 1.2}
                }]
            },
            "antigravity": {
                "models": [{
                    "id": "claude-opus-5-5",
                    "name": "Claude Opus 5.5",
                    "reasoning": true,
                    "contextWindow": 1000000,
                    "cost": {"input": 5.0, "output": 25.0}
                }]
            }
        })
        .to_string(),
    )
    .unwrap();
    let models = choab_core::config::discover_pi_models_at(dir.path());
    assert!(!models.is_empty());
    assert_eq!(models[0].id, "commandcode/claude-sonnet-5-5");
    assert!(models[0].is_default);

    let ds = models
        .iter()
        .find(|m| m.id == "commandcode/deepseek/deepseek-v4.1-flash")
        .unwrap();
    let opus = models
        .iter()
        .find(|m| m.id == "antigravity/claude-opus-5-5")
        .unwrap();
    // DeepSeek inherits real $0.30/$1.20 cost from models-store.json via canonical slug
    assert!(!ds.cost_estimated);
    assert!((ds.input_cost - 0.3).abs() < 1e-6);
    assert_eq!(ds.price_tier, "$");
    // Opus has higher raw efficacy, while DeepSeek has higher price-vs-efficacy value score
    assert!(opus.efficacy > ds.efficacy);
    assert!(ds.value_score > opus.value_score);
}

#[test]
fn model_score_override_roundtrip() {
    let dir = TempDir::new("score-override");
    let path = dir.path().join("config.json");
    let mut cfg = Config::at(&path);
    cfg.set_model_score_override(
        "antigravity/gemini-4-argon",
        Some(97),
        Some(0.5),
        Some(2.0),
        Some("custom rust reasoning"),
    );
    let reloaded = Config::at(&path);
    let ov = reloaded.model_score_overrides();
    let entry = ov.get("antigravity/gemini-4-argon").unwrap();
    assert_eq!(entry["efficacy"], 97);
    assert_eq!(entry["best_for"], "custom rust reasoning");
}

