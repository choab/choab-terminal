//! Themes: one palette drives the window chrome, the tabs and the terminals.
//!
//! A direct port of `python-ref/grove/themes.py`: built-in catalogue, derived
//! chrome colours, and user themes loaded from `<config dir>/themes.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, RwLock};

use serde_json::Value;

/// User themes live in the same directory as config.json (`~/.config/choab-terminal`).
/// If `~/.config/choab-terminal` does not exist yet and `~/.config/grove` exists,
/// migrates files from `~/.config/grove` once so existing user settings carry over.
pub fn config_dir() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            Path::new(&home).join(".config")
        });
    let dir = base.join("choab-terminal");
    let legacy = base.join("grove");
    if !dir.exists() && legacy.is_dir() {
        let _ = std::fs::create_dir_all(&dir);
        for file in ["config.json", "themes.json"] {
            let src = legacy.join(file);
            let dst = dir.join(file);
            if src.is_file() && !dst.exists() {
                let _ = std::fs::copy(&src, &dst);
            }
        }
        let legacy_layouts = legacy.join("layouts");
        let dst_layouts = dir.join("layouts");
        if legacy_layouts.is_dir() && !dst_layouts.exists() {
            let _ = std::fs::create_dir_all(&dst_layouts);
            if let Ok(entries) = std::fs::read_dir(&legacy_layouts) {
                for entry in entries.flatten() {
                    let src = entry.path();
                    if src.is_file() {
                        if let Some(name) = src.file_name() {
                            let _ = std::fs::copy(&src, dst_layouts.join(name));
                        }
                    }
                }
            }
        }
    }
    dir
}

pub fn user_themes_path() -> PathBuf {
    config_dir().join("themes.json")
}

pub const USER_PREFIX: &str = "user:";

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    /// dark | light | auto
    pub kind: String,
    pub bg: String,
    pub fg: String,
    pub header: String,
    pub sidebar: String,
    pub border: String,
    pub muted: String,
    pub accent: String,
    pub term_bg: String,
    pub term_fg: String,
    pub cursor: String,
    /// builtin | user
    pub source: &'static str,
    pub palette: Vec<String>,
}

impl Theme {
    pub fn custom(&self) -> bool {
        !self.bg.is_empty()
    }

    /// The header / tab-strip colour for one of the header styles:
    /// tinted (default), flat (merges into the window) or accent.
    pub fn header_color(&self, style: &str) -> String {
        if !self.custom() {
            return String::new();
        }
        let dark = self.kind == "dark";
        match style {
            "flat" => self.bg.clone(),
            "accent" => mix(&self.bg, &self.accent, 0.18),
            "glass" => mix(&self.bg, &self.fg, if dark { 0.09 } else { 0.07 }),
            _ => self.header.clone(),
        }
    }
}

fn rgb(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    let hex = if hex.len() == 3 {
        let mut full = String::with_capacity(6);
        for ch in hex.chars() {
            full.push(ch);
            full.push(ch);
        }
        full
    } else if hex.len() == 6 {
        hex.to_string()
    } else {
        return None;
    };
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(&hex, 16).ok()?;
    Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

pub fn hex_ok(value: &str) -> bool {
    rgb(value).is_some()
}

fn clamp(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (Some(ca), Some(cb)) = (rgb(a), rgb(b)) else {
        return a.to_string();
    };
    let ch = |x: u8, y: u8| clamp(x as f64 + (y as f64 - x as f64) * t);
    format!(
        "#{:02x}{:02x}{:02x}",
        ch(ca.0, cb.0),
        ch(ca.1, cb.1),
        ch(ca.2, cb.2)
    )
}

#[allow(clippy::too_many_arguments)]
fn mk(
    id: &str,
    name: &str,
    kind: &str,
    bg: &str,
    fg: &str,
    header: &str,
    sidebar: &str,
    border: &str,
    muted: &str,
    accent: &str,
    palette: [&str; 16],
) -> Theme {
    Theme {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
        bg: bg.into(),
        fg: fg.into(),
        header: header.into(),
        sidebar: sidebar.into(),
        border: border.into(),
        muted: muted.into(),
        accent: if accent.is_empty() { palette[4].to_string() } else { accent.to_string() },
        term_bg: bg.into(),
        term_fg: fg.into(),
        cursor: String::new(),
        source: "builtin",
        palette: palette.iter().map(|c| c.to_string()).collect(),
    }
}

mod catalog {
    include!("themes_catalog.rs");
}

/// The system theme ("Follow desktop"): chrome follows Adwaita.
pub fn system_theme() -> Theme {
    Theme {
        id: "system".into(),
        name: "Follow desktop".into(),
        kind: "auto".into(),
        bg: String::new(),
        fg: String::new(),
        header: String::new(),
        sidebar: String::new(),
        border: String::new(),
        muted: String::new(),
        accent: String::new(),
        term_bg: String::new(),
        term_fg: String::new(),
        cursor: String::new(),
        source: "builtin",
        palette: Vec::new(),
    }
}

fn builtin_themes() -> (BTreeMap<String, Theme>, Vec<String>) {
    let mut map = BTreeMap::new();
    let mut order = Vec::with_capacity(catalog::CATALOG.len() + 1);
    map.insert("system".to_string(), system_theme());
    order.push("system".to_string());
    for (id, name, kind, bg, fg, header, sidebar, border, muted, accent, palette) in catalog::CATALOG {
        map.insert(
            (*id).to_string(),
            mk(id, name, kind, bg, fg, header, sidebar, border, muted, accent, *palette),
        );
        order.push((*id).to_string());
    }
    (map, order)
}

/// Global registry. ORDER is the stable iteration order: system, builtins,
/// then user themes as registered.
pub struct Registry {
    themes: BTreeMap<String, Theme>,
    order: Vec<String>,
    user_ids: BTreeSet<String>,
}

static REGISTRY: LazyLock<RwLock<Registry>> = LazyLock::new(|| {
    let (themes, order) = builtin_themes();
    RwLock::new(Registry { themes, order, user_ids: BTreeSet::new() })
});

/// Lock used to serialize writers so reloads from the monitor stay consistent.
static REGISTRY_WRITE: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn get(theme_id: Option<&str>) -> Theme {
    let wanted = theme_id.unwrap_or("");
    let registry = REGISTRY.read().unwrap();
    if let Some(theme) = registry.themes.get(wanted) {
        return theme.clone();
    }
    if !wanted.is_empty() {
        eprintln!("grove: unknown theme {wanted:?}, using system");
    }
    registry.themes["system"].clone()
}

pub fn order() -> Vec<String> {
    REGISTRY.read().unwrap().order.clone()
}

pub fn names() -> Vec<String> {
    let registry = REGISTRY.read().unwrap();
    registry
        .order
        .iter()
        .filter_map(|id| {
            let theme = registry.themes.get(id)?;
            let mut label = theme.name.clone();
            if registry.user_ids.contains(id) {
                label.push_str("  ·  custom");
            }
            match theme.kind.as_str() {
                "auto" => {}
                k => label.push_str(&format!("  ·  {k}")),
            }
            Some(label)
        })
        .collect()
}

pub fn user_theme_ids() -> Vec<String> {
    REGISTRY.read().unwrap().user_ids.iter().cloned().collect()
}

pub fn exists(id: &str) -> bool {
    REGISTRY.read().unwrap().themes.contains_key(id)
}

pub fn is_user(id: &str) -> bool {
    REGISTRY.read().unwrap().user_ids.contains(id)
}

/// Build a Theme from a themes.json entry. None when it is not usable
/// (missing/invalid bg or fg).
pub fn from_dict(theme_id: &str, entry: &Value) -> Option<Theme> {
    let obj = entry.as_object()?;
    let kind = if obj
        .get("kind")
        .and_then(Value::as_str)
        .map(|k| k.to_ascii_lowercase().starts_with("light"))
        .unwrap_or(false)
    {
        "light"
    } else {
        "dark"
    };
    let bg = str_hex(obj.get("bg"))?;
    let fg = str_hex(obj.get("fg"))?;
    let dark = kind == "dark";
    let header = str_hex(obj.get("header"))
        .unwrap_or_else(|| mix(&bg, &fg, if dark { 0.06 } else { 0.05 }));
    let sidebar = str_hex(obj.get("sidebar"))
        .unwrap_or_else(|| mix(&bg, &fg, if dark { 0.035 } else { 0.025 }));
    let border = str_hex(obj.get("border"))
        .unwrap_or_else(|| mix(&bg, &fg, if dark { 0.24 } else { 0.20 }));
    let muted = str_hex(obj.get("muted"))
        .unwrap_or_else(|| mix(&fg, &bg, if dark { 0.38 } else { 0.35 }));
    let term_bg = str_hex(obj.get("term-bg"))
        .or_else(|| str_hex(obj.get("term_bg")))
        .unwrap_or_else(|| bg.clone());
    let term_fg = str_hex(obj.get("term-fg"))
        .or_else(|| str_hex(obj.get("term_fg")))
        .unwrap_or_else(|| fg.clone());
    let mut accent = str_hex(obj.get("accent"));
    let mut palette: Vec<String> = obj
        .get("palette")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(16)
                .map(|v| {
                    str_hex_value(v).unwrap_or_else(|| mix(&bg, &fg, 0.5))
                })
                .collect()
        })
        .unwrap_or_default();
    while palette.len() > 16 {
        palette.pop();
    }
    if palette.is_empty() {
        let a = accent.clone().unwrap_or_else(|| mix(&fg, &bg, 0.25));
        palette = vec![
            mix(&bg, &fg, 0.12),
            "#e06c75".into(), "#98c379".into(), "#e5c07b".into(),
            a.clone(), "#c678dd".into(), "#56b6c2".into(), fg.clone(),
            mix(&bg, &fg, 0.35),
            "#e06c75".into(), "#98c379".into(), "#e5c07b".into(),
            a.clone(), "#c678dd".into(), "#56b6c2".into(), fg.clone(),
        ];
    }
    while palette.len() < 16 {
        palette.push(mix(&bg, &fg, 0.5));
    }
    let accent = accent.take().unwrap_or_else(|| palette[4].clone());
    Some(Theme {
        id: theme_id.into(),
        name: obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(theme_id)
            .into(),
        kind: kind.into(),
        bg, fg, header, sidebar, border, muted, accent, term_bg, term_fg,
        cursor: str_hex(obj.get("cursor")).unwrap_or_default(),
        source: "user",
        palette,
    })
}

fn str_hex(value: Option<&Value>) -> Option<String> {
    str_hex_value(value?)
}

fn str_hex_value(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    let s = s.trim();
    if hex_ok(s) {
        let hex = s.strip_prefix('#').unwrap_or(s);
        let full = if hex.len() == 3 {
            hex.chars().flat_map(|c| [c, c]).collect::<String>()
        } else {
            hex.to_string()
        };
        Some(format!("#{}", full.to_ascii_lowercase()))
    } else {
        None
    }
}

pub fn to_dict(theme: &Theme) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), theme.name.clone().into());
    obj.insert("kind".into(), theme.kind.clone().into());
    obj.insert("bg".into(), theme.bg.clone().into());
    obj.insert("fg".into(), theme.fg.clone().into());
    obj.insert("accent".into(), theme.accent.clone().into());
    obj.insert(
        "palette".into(),
        Value::Array(theme.palette.iter().cloned().map(Value::String).collect()),
    );
    if !theme.cursor.is_empty() {
        obj.insert("cursor".into(), theme.cursor.clone().into());
    }
    if !theme.header.is_empty() {
        obj.insert("header".into(), theme.header.clone().into());
    }
    if !theme.sidebar.is_empty() {
        obj.insert("sidebar".into(), theme.sidebar.clone().into());
    }
    if !theme.border.is_empty() {
        obj.insert("border".into(), theme.border.clone().into());
    }
    if !theme.muted.is_empty() {
        obj.insert("muted".into(), theme.muted.clone().into());
    }
    if !theme.term_bg.is_empty() && theme.term_bg != theme.bg {
        obj.insert("term-bg".into(), theme.term_bg.clone().into());
    }
    if !theme.term_fg.is_empty() && theme.term_fg != theme.fg {
        obj.insert("term-fg".into(), theme.term_fg.clone().into());
    }
    Value::Object(obj)
}

/// (Re)read themes.json; returns the ids it registered. Safe to call often.
pub fn reload_user_themes() -> Vec<String> {
    reload_user_themes_from(&user_themes_path())
}

pub fn reload_user_themes_from(path: &Path) -> Vec<String> {
    let _guard = REGISTRY_WRITE.lock().unwrap();
    let mut registry = REGISTRY.write().unwrap();
    let stale: Vec<String> = registry.user_ids.iter().cloned().collect();
    for id in &stale {
        registry.themes.remove(id);
    }
    registry.order.retain(|id| !stale.contains(id));
    registry.user_ids.clear();

    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            eprintln!("grove: cannot read {}: {e}", path.display());
            return Vec::new();
        }
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("grove: cannot parse {}: {e}", path.display());
            return Vec::new();
        }
    };
    let Some(entries) = parsed.as_object() else {
        eprintln!("grove: {} should hold a JSON object of themes", path.display());
        return Vec::new();
    };

    let mut loaded = Vec::new();
    for (key, entry) in entries {
        if key.starts_with('$') {
            continue; // "$comment"-style keys are documentation
        }
        let id = format!("{USER_PREFIX}{key}");
        match from_dict(&id, entry) {
            Some(theme) => {
                registry.themes.insert(id.clone(), theme);
                registry.order.push(id.clone());
                registry.user_ids.insert(id.clone());
                loaded.push(id);
            }
            None => {
                eprintln!(
                    "grove: theme {key:?} in {} needs a valid bg and fg hex colour",
                    path.display()
                );
            }
        }
    }
    loaded
}

fn read_themes_file(path: &Path) -> serde_json::Map<String, Value> {
    match std::fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(v) => v.as_object().cloned().unwrap_or_default(),
            Err(_) => Default::default(),
        },
        Err(_) => Default::default(),
    }
}

fn write_themes_file(path: &Path, data: &serde_json::Map<String, Value>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_string_pretty(&Value::Object(data.clone()))? + "\n";
    std::fs::write(path, payload)
}

/// Write one user theme into themes.json (key = id without the prefix).
pub fn upsert_user_theme(theme: &Theme) -> std::io::Result<()> {
    upsert_user_theme_at(theme, &user_themes_path())
}

pub fn upsert_user_theme_at(theme: &Theme, path: &Path) -> std::io::Result<()> {
    let Some(key) = theme.id.strip_prefix(USER_PREFIX) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("not a user theme id: {}", theme.id),
        ));
    };
    let mut data = read_themes_file(path);
    data.insert(key.to_string(), to_dict(theme));
    write_themes_file(path, &data)?;
    reload_user_themes_from(path);
    Ok(())
}

pub fn delete_user_theme(theme_id: &str) -> std::io::Result<bool> {
    delete_user_theme_at(theme_id, &user_themes_path())
}

pub fn delete_user_theme_at(theme_id: &str, path: &Path) -> std::io::Result<bool> {
    let Some(key) = theme_id.strip_prefix(USER_PREFIX) else {
        return Ok(false);
    };
    let mut data = read_themes_file(&path);
    if data.remove(key).is_none() {
        return Ok(false);
    }
    write_themes_file(&path, &data)?;
    reload_user_themes();
    Ok(true)
}
