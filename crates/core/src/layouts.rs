//! Layout documents: JSON files describing terminals, their placement and
//! commands — and whether those commands are executed or only typed.
//!
//! A port of `python-ref/grove/layouts.py`; the schema, validation messages and
//! the document <-> window conversion are intentionally identical.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

pub const FORMAT: &str = "choab-layout";
pub const LEGACY_FORMAT: &str = "grove-layout";
pub const VERSION: i64 = 1;
pub const MODES: [&str; 4] = ["ask", "run", "type", "skip"];

const DOCUMENT_KEYS: [&str; 6] = ["format", "version", "name", "commands", "window", "tabs"];
const TAB_KEYS: [&str; 3] = ["title", "layout", "brain"];
const TERMINAL_KEYS: [&str; 9] = [
    "type", "cwd", "command", "mode", "title", "id", "theme", "height", "model",
];
const SPLIT_KEYS: [&str; 5] = ["type", "orientation", "ratio", "a", "b"];

pub const HELP: &str = r#"A layout is JSON with a tab per entry and a pane tree inside each tab.

  {"format": "choab-layout", "version": 1,
   "name": "dev-web", "commands": "run",
   "window": {"width": 1150, "height": 740, "sidebar": 173},
   "tabs": [
     {"title": "web", "layout": {
        "type": "split", "orientation": "h", "ratio": 0.6,
        "a": {"type": "terminal", "cwd": "~/web", "command": "npm run dev"},
        "b": {"type": "terminal", "cwd": "~/web"}}},
     {"title": "logs", "layout": {"type": "terminal", "cwd": "/var/log",
                                  "command": "journalctl -f", "mode": "type"}}
   ]}

keys
  commands   ask | run | type | skip      default for every command
  tabs[].title                            tab label
  tabs[].layout                           terminal or split node
  node type=terminal   cwd, command, mode, title, id, theme
  node type=split      orientation h|v, ratio 0.1-0.9, a, b
  mode        ask | run | type | skip     per-terminal override
  id          short alias for this terminal, e.g. "web" or "t1"; tabs show
              "<tab> | <id>" and tools can address it as choab-terminal --terminal <id>
  theme       theme id for this terminal only, e.g. "dracula"; omit or
              "inherit" to follow the window theme
"#;

#[derive(Debug, Clone)]
pub struct LayoutError(pub String);

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LayoutError {}

pub fn default_dir() -> PathBuf {
    crate::themes::config_dir().join("layouts")
}

pub fn read_file(path: &Path) -> Result<Value, LayoutError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| LayoutError(format!("cannot read {}: {e}", path.display())))?;
    let document: Value = serde_json::from_str(&raw)
        .map_err(|e| LayoutError(format!("{}: not valid JSON ({e})", path.display())))?;
    let problems = validate(&document);
    if let Some(first) = problems.first() {
        return Err(LayoutError(first.clone()));
    }
    Ok(normalise(&document))
}

pub fn write_file(path: &Path, document: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, pretty(document))
}

pub fn delete_file(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

pub fn pretty(document: &Value) -> String {
    serde_json::to_string_pretty(document).unwrap_or_default() + "\n"
}

// -- validation ----------------------------------------------------------

pub fn validate(document: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(obj) = document.as_object() else {
        return vec!["the document must be a JSON object".into()];
    };

    if let Some(format) = obj.get("format") {
        if !matches!(format.as_str(), Some(FORMAT) | Some(LEGACY_FORMAT)) {
            problems.push(format!("format should be {FORMAT:?}, found {format:?}"));
        }
    }
    if let Some(version) = obj.get("version") {
        if version.as_i64().is_none() || version.as_i64() != Some(VERSION) {
            problems.push(format!(
                "unsupported version {version:?} (this build reads {VERSION})"
            ));
        }
    }
    for key in sorted_unknown(obj.keys(), &DOCUMENT_KEYS) {
        problems.push(format!("unknown key {key:?} in the document"));
    }
    if let Some(commands) = obj.get("commands") {
        if !is_mode(commands.as_str()) {
            problems.push(format!("commands must be one of {}", MODES.join(", ")));
        }
    }
    if let Some(window) = obj.get("window") {
        match window.as_object() {
            None => problems.push("window must be an object".into()),
            Some(window) => {
                for key in ["width", "height", "sidebar"] {
                    if let Some(value) = window.get(key) {
                        if !value.is_number() {
                            problems.push(format!("window.{key} must be a number"));
                        }
                    }
                }
            }
        }
    }

    let tabs = match obj.get("tabs") {
        Some(tabs) => tabs.clone(),
        None => match obj.get("layout") {
            Some(layout) => json!([{ "layout": layout }]),
            None => Value::Null,
        },
    };
    let Some(tabs) = tabs.as_array().filter(|tabs| !tabs.is_empty()) else {
        problems.push("tabs must be a non-empty list".into());
        return problems;
    };

    let mut seen: Vec<(String, String)> = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        let where_ = format!("tabs[{index}]");
        let Some(tab_obj) = tab.as_object() else {
            problems.push(format!("{where_} must be an object"));
            continue;
        };
        for key in sorted_unknown(tab_obj.keys(), &TAB_KEYS) {
            problems.push(format!("unknown key {key:?} in {where_}"));
        }
        let tree = match tab_obj.get("layout") {
            Some(layout) => layout,
            None if tab_obj.contains_key("type") => tab,
            None => {
                problems.push(format!("{where_}.layout is missing"));
                continue;
            }
        };
        problems.extend(validate_node(tree, &format!("{where_}.layout")));
        for (id, at) in collect_ids(tree, &format!("{where_}.layout")) {
            if let Some((_, first)) = seen.iter().find(|(seen_id, _)| *seen_id == id) {
                problems.push(format!(
                    "duplicate terminal id {id:?} at {at} (first used at {first})"
                ));
            } else {
                seen.push((id, at));
            }
        }
    }
    problems
}

fn collect_ids(node: &Value, where_: &str) -> Vec<(String, String)> {
    let Some(obj) = node.as_object() else {
        return Vec::new();
    };
    if obj.get("type").and_then(Value::as_str) == Some("split") {
        let mut found = Vec::new();
        for side in ["a", "b"] {
            if let Some(child) = obj.get(side) {
                found.extend(collect_ids(child, &format!("{where_}.{side}")));
            }
        }
        return found;
    }
    match obj.get("id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => vec![(id.to_string(), where_.to_string())],
        _ => Vec::new(),
    }
}

fn validate_node(node: &Value, where_: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(obj) = node.as_object() else {
        return vec![format!("{where_} must be an object")];
    };
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("terminal");

    if kind == "terminal" || kind == "term" {
        for key in sorted_unknown(obj.keys(), &TERMINAL_KEYS) {
            problems.push(format!(
                "unknown key {key:?} in {where_} (terminals take cwd, command, mode, title, id, theme)"
            ));
        }
        if let Some(cwd) = obj.get("cwd") {
            if !cwd.is_string() {
                problems.push(format!("{where_}.cwd must be a string"));
            }
        }
        if let Some(command) = obj.get("command") {
            if !command.is_string() {
                problems.push(format!("{where_}.command must be a string"));
            }
        }
        if let Some(mode) = obj.get("mode") {
            if !is_mode(mode.as_str()) {
                problems.push(format!("{where_}.mode must be one of {}", MODES.join(", ")));
            }
        }
        if let Some(id) = obj.get("id") {
            match id.as_str() {
                Some(id) if id.is_empty() => {}
                Some(id) => {
                    if id.chars().any(char::is_whitespace) || id.contains('/') {
                        problems.push(format!(
                            "{where_}.id {id:?} must be a single token (no spaces, no /)"
                        ));
                    }
                }
                None => problems.push(format!("{where_}.id must be a string")),
            }
        }
        if let Some(theme) = obj.get("theme").and_then(Value::as_str) {
            if !theme.is_empty() && theme != "inherit" && theme != "system" {
                if !crate::themes::exists(theme) {
                    problems.push(format!("{where_}.theme {theme:?} is not a known theme"));
                }
            }
        }
        if let Some(height) = obj.get("height") {
            if !height.is_number() {
                problems.push(format!("{where_}.height must be a number"));
            }
        }
        if let Some(model) = obj.get("model") {
            if !model.is_string() {
                problems.push(format!("{where_}.model must be a string"));
            }
        }
        return problems;
    }

    if kind == "split" {
        for key in sorted_unknown(obj.keys(), &SPLIT_KEYS) {
            problems.push(format!(
                "unknown key {key:?} in {where_} (splits take orientation, ratio, a, b)"
            ));
        }
        let orientation = obj.get("orientation").and_then(Value::as_str).unwrap_or("h");
        if !matches!(orientation, "h" | "v" | "horizontal" | "vertical") {
            problems.push(format!("{where_}.orientation must be h or v"));
        }
        let ratio = obj.get("ratio").and_then(Value::as_f64).unwrap_or(0.5);
        if !(0.05..=0.95).contains(&ratio) {
            problems.push(format!(
                "{where_}.ratio must be a number between 0.05 and 0.95"
            ));
        }
        for side in ["a", "b"] {
            match obj.get(side) {
                Some(child) => {
                    problems.extend(validate_node(child, &format!("{where_}.{side}")))
                }
                None => problems.push(format!(
                    "{where_}.{side} is missing (a split needs both sides)"
                )),
            }
        }
        return problems;
    }

    problems.push(format!("{where_}.type must be 'terminal' or 'split'"));
    problems
}

fn is_mode(value: Option<&str>) -> bool {
    matches!(value, Some(m) if MODES.contains(&m))
}

fn sorted_unknown<'a, I>(keys: I, allowed: &[&str]) -> Vec<String>
where
    I: Iterator<Item = &'a String>,
{
    let mut unknown: Vec<String> = keys
        .filter(|key| !allowed.contains(&key.as_str()))
        .cloned()
        .collect();
    unknown.sort();
    unknown
}

// -- normalising ---------------------------------------------------------

/// Fill in defaults and accept the older session shape.
pub fn normalise(document: &Value) -> Value {
    let mut out = document.as_object().cloned().unwrap_or_default();
    out.insert("format".into(), FORMAT.into());
    out.insert("version".into(), VERSION.into());
    out.entry("name").or_insert_with(|| "layout".into());
    out.entry("commands").or_insert_with(|| "ask".into());

    if !out.contains_key("tabs") {
        if let Some(layout) = out.remove("layout") {
            out.insert("tabs".into(), json!([{ "layout": layout }]));
        }
    }
    let tabs: Vec<Value> = out
        .get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let tab_obj = tab.as_object().cloned().unwrap_or_default();
            let title = tab_obj
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(|t| t.to_string())
                .unwrap_or_else(|| format!("tab {}", index + 1));
            let layout = tab_obj.get("layout").cloned().unwrap_or_else(|| tab.clone());
            let mut tab_out = json!({ "title": title, "layout": normalise_node(&layout) });
            if let Some(brain) = tab_obj.get("brain").and_then(Value::as_bool) {
                tab_out["brain"] = Value::Bool(brain);
            }
            tab_out
        })
        .collect();
    out.insert("tabs".into(), Value::Array(tabs));
    Value::Object(out)
}

fn normalise_node(node: &Value) -> Value {
    let obj = node.as_object().cloned().unwrap_or(
        [("type".to_string(), Value::String("terminal".into()))]
            .into_iter()
            .collect::<Map<String, Value>>(),
    );
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("terminal");

    if kind == "split" {
        let orientation = obj.get("orientation").and_then(Value::as_str).unwrap_or("h");
        let ratio = obj.get("ratio").and_then(Value::as_f64).unwrap_or(0.5);
        return json!({
            "type": "split",
            "orientation": if matches!(orientation, "v" | "vertical") { "v" } else { "h" },
            "ratio": ratio,
            "a": normalise_node(obj.get("a").unwrap_or(&Value::Null)),
            "b": normalise_node(obj.get("b").unwrap_or(&Value::Null)),
        });
    }

    let mut out = Map::new();
    out.insert("type".into(), "terminal".into());
    out.insert(
        "cwd".into(),
        match obj.get("cwd").and_then(Value::as_str) {
            Some(cwd) if !cwd.is_empty() => cwd.into(),
            _ => "~".into(),
        },
    );
    out.insert(
        "command".into(),
        obj.get("command").and_then(Value::as_str).unwrap_or("").into(),
    );
    for key in ["title", "mode", "id", "theme", "model"] {
        if let Some(value) = obj.get(key) {
            if !value.is_null() && value.as_str() != Some("") {
                out.insert(key.into(), value.clone());
            }
        }
    }
    if let Some(height) = obj.get("height").and_then(Value::as_i64) {
        if height >= 100 {
            out.insert("height".into(), Value::Number(height.into()));
        }
    }
    Value::Object(out)
}

// -- document <-> window -------------------------------------------------

/// Build a layout document from a window's serialised pane trees.
pub fn document_from_state(
    name: &str,
    tabs: &[Value],
    commands: &str,
    size: Option<(i64, i64)>,
    sidebar: Option<i64>,
) -> Value {
    let commands = if MODES.contains(&commands) { commands } else { "ask" };
    let tabs: Vec<Value> = tabs
        .iter()
        .filter(|tree| !tree.is_null())
        .enumerate()
        .map(|(index, tree)| {
            json!({ "title": format!("tab {}", index + 1), "layout": from_tree(tree) })
        })
        .collect();
    let mut document = json!({
        "format": FORMAT,
        "version": VERSION,
        "name": name,
        "commands": commands,
        "tabs": tabs,
    });
    if let Some((width, height)) = size {
        let mut window = json!({ "width": width, "height": height });
        if let Some(sidebar) = sidebar {
            window["sidebar"] = sidebar.into();
        }
        document["window"] = window;
    }
    document
}

fn from_tree(tree: &Value) -> Value {
    let obj = tree.as_object().cloned().unwrap_or_default();
    if obj.get("type").and_then(Value::as_str) == Some("split") {
        let orientation = obj.get("orientation").and_then(Value::as_str).unwrap_or("h");
        let ratio = (obj.get("ratio").and_then(Value::as_f64).unwrap_or(0.5) * 1000.0)
            .round()
            / 1000.0;
        return json!({
            "type": "split",
            "orientation": orientation,
            "ratio": ratio,
            "a": from_tree(obj.get("a").unwrap_or(&Value::Null)),
            "b": from_tree(obj.get("b").unwrap_or(&Value::Null)),
        });
    }
    let mut node = Map::new();
    node.insert("type".into(), "terminal".into());
    node.insert(
        "cwd".into(),
        match obj.get("cwd").and_then(Value::as_str) {
            Some(cwd) if !cwd.is_empty() => cwd.into(),
            _ => "~".into(),
        },
    );
    node.insert(
        "command".into(),
        obj.get("command").and_then(Value::as_str).unwrap_or("").into(),
    );
    for key in ["mode", "id", "theme", "title", "model"] {
        if let Some(value) = obj.get(key) {
            if !value.is_null() && value.as_str() != Some("") {
                node.insert(key.into(), value.clone());
            }
        }
    }
    if let Some(height) = obj.get("height").and_then(Value::as_i64) {
        if height >= 100 {
            node.insert("height".into(), Value::Number(height.into()));
        }
    }
    Value::Object(node)
}

/// The window's session shape: tabs of pane trees with the run/type/skip
/// decision resolved per terminal.
pub fn state_from_document(document: &Value, mode: Option<&str>) -> Value {
    let document = normalise(document);
    let default = match mode {
        Some(m) if m != "ask" && MODES.contains(&m) => m.to_string(),
        _ => document
            .get("commands")
            .and_then(Value::as_str)
            .unwrap_or("ask")
            .to_string(),
    };
    let default = if default == "ask" { "run".to_string() } else { default };

    let tabs: Vec<Value> = document
        .get("tabs")
        .and_then(Value::as_array)
        .map(|tabs| {
            tabs.iter()
                .map(|tab| resolve_node(tab.get("layout").unwrap_or(&Value::Null), &default))
                .collect()
        })
        .unwrap_or_default();

    let window = document.get("window");
    let number = |key: &str, fallback: i64| {
        window
            .and_then(|w| w.get(key))
            .and_then(Value::as_i64)
            .unwrap_or(fallback)
    };
    let mut state = json!({
        "tabs": tabs,
        "size": [number("width", 1150), number("height", 740)],
        "name": document.get("name").cloned().unwrap_or(Value::Null),
    });
    if let Some(sidebar) = window.and_then(|w| w.get("sidebar")).and_then(Value::as_i64) {
        state["sidebar"] = sidebar.into();
    }
    state
}

fn resolve_node(node: &Value, default: &str) -> Value {
    let obj = node.as_object().cloned().unwrap_or_default();
    if obj.get("type").and_then(Value::as_str) == Some("split") {
        let orientation = obj.get("orientation").and_then(Value::as_str).unwrap_or("h");
        let ratio = obj.get("ratio").and_then(Value::as_f64).unwrap_or(0.5);
        return json!({
            "type": "split",
            "orientation": orientation,
            "ratio": ratio,
            "a": resolve_node(obj.get("a").unwrap_or(&Value::Null), default),
            "b": resolve_node(obj.get("b").unwrap_or(&Value::Null), default),
        });
    }
    let node_mode = match obj.get("mode").and_then(Value::as_str) {
        Some(mode) if mode != "ask" && MODES.contains(&mode) => mode.to_string(),
        _ => default.to_string(),
    };
    let mut resolved = Map::new();
    resolved.insert("type".into(), "term".into());
    resolved.insert(
        "cwd".into(),
        match obj.get("cwd").and_then(Value::as_str) {
            Some(cwd) if !cwd.is_empty() => cwd.into(),
            _ => "~".into(),
        },
    );
    resolved.insert(
        "command".into(),
        obj.get("command").and_then(Value::as_str).unwrap_or("").into(),
    );
    resolved.insert("mode".into(), node_mode.into());
    for key in ["id", "theme", "title", "model"] {
        if let Some(value) = obj.get(key) {
            if !value.is_null() && value.as_str() != Some("") {
                resolved.insert(key.into(), value.clone());
            }
        }
    }
    if let Some(height) = obj.get("height").and_then(Value::as_i64) {
        if height >= 100 {
            resolved.insert("height".into(), Value::Number(height.into()));
        }
    }
    Value::Object(resolved)
}

/// Does this document contain any command at all?
pub fn has_commands(document: &Value) -> bool {
    fn walk(node: &Value) -> bool {
        let Some(obj) = node.as_object() else { return false };
        if obj.get("type").and_then(Value::as_str) == Some("split") {
            let a = walk(obj.get("a").unwrap_or(&Value::Null));
            let b = walk(obj.get("b").unwrap_or(&Value::Null));
            return a || b;
        }
        obj.get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| !command.is_empty())
    }

    let document = normalise(document);
    document
        .get("tabs")
        .and_then(Value::as_array)
        .map(|tabs| {
            tabs.iter()
                .any(|tab| walk(tab.get("layout").unwrap_or(&Value::Null)))
        })
        .unwrap_or(false)
}

/// Mark every command as not-to-run (used when the user has not decided yet).
pub fn mark_pending(tabs: &mut [Value]) {
    fn walk(node: &mut Value) {
        let Some(obj) = node.as_object_mut() else { return };
        match obj.get("type").and_then(Value::as_str) {
            Some("split") => {
                for side in ["a", "b"] {
                    if let Some(child) = obj.get_mut(side) {
                        walk(child);
                    }
                }
            }
            _ => {
                if obj.get("command").and_then(Value::as_str).is_some_and(|c| !c.is_empty()) {
                    obj.insert("mode".into(), "skip".into());
                }
            }
        }
    }
    for tab in tabs {
        walk(tab);
    }
}

/// Every `.json` layout file in `~/.config/choab-terminal/layouts/`, sorted by filename.
pub fn list_layouts() -> Vec<PathBuf> {
    let dir = default_dir();
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
        let examples = Path::new("examples/layouts");
        if examples.is_dir() {
            if let Ok(entries) = std::fs::read_dir(examples) {
                for entry in entries.flatten() {
                    let src = entry.path();
                    if src.is_file() {
                        if let Some(name) = src.file_name() {
                            let dst = dir.join(name);
                            if !dst.exists() {
                                let _ = std::fs::copy(&src, &dst);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();
    files.dedup();
    files
}

