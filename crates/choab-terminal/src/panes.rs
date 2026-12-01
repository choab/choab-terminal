//! Pane trees: building them from a layout document and serialising the live
//! GTK tree back to JSON. A port of `python-ref/grove/panes.py`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use serde_json::Value;

use crate::terminal::{Palette, TerminalWidget};

/// Everything a terminal needs to be created, decided by the window.
pub struct Spawner {
    pub config: Rc<RefCell<choab_core::config::Config>>,
    pub on_zoom: Rc<dyn Fn(i32)>,
    pub next_id: Rc<RefCell<usize>>,
}

impl Spawner {
    /// One terminal from a resolved layout node
    /// (`{"type":"term","cwd":…,"command":…,"mode":…,"id":…,"theme":…}`).
    pub fn spawn(&self, node: &Value) -> Rc<TerminalWidget> {
        let (
            default_dir,
            font,
            _scale,
            scrollback,
            shell,
            keep_open,
            cursor_accent,
            win_theme,
            ws_mode,
            default_sub_h,
        ) = {
            let cfg = self.config.borrow();
            let s = cfg.get_str("shell");
            let shell = if s.trim().is_empty() { None } else { Some(s) };
            (
                choab_core::config::start_directory(&cfg),
                cfg.get_str("font"),
                cfg.get_f64("font-scale").clamp(0.5, 3.0),
                cfg.get_i64("scrollback").max(1000) as usize,
                shell,
                cfg.get_bool("keep-open"),
                cfg.get_bool("cursor-accent"),
                cfg.get_str("theme"),
                cfg.get_str("workspace-mode"),
                (cfg.get_i64("subagent-height").max(140) as i32).clamp(140, 1200),
            )
        };

        let default_dir_str = default_dir.to_string_lossy().to_string();
        let raw_cwd = node
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&default_dir_str);
        let expanded = choab_core::config::expand_path(raw_cwd);
        let dir = if std::path::Path::new(&expanded).is_dir() {
            std::path::PathBuf::from(expanded)
        } else {
            choab_core::config::home_dir()
        };

        let id = node
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(|id| if id == "queen" { "main".to_string() } else { id.to_string() })
            .unwrap_or_else(|| {
                let mut next = self.next_id.borrow_mut();
                *next += 1;
                if *next == 1 && ws_mode == "brain" {
                    "main".to_string()
                } else {
                    format!("t{}", *next)
                }
            });

        let command = node.get("command").and_then(Value::as_str).unwrap_or("");
        let mode = node
            .get("mode")
            .and_then(Value::as_str)
            .filter(|m| matches!(*m, "run" | "type" | "skip"))
            .unwrap_or("run");

        let theme_override = node
            .get("theme")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let active_theme_id = if !theme_override.is_empty() {
            &theme_override
        } else {
            &win_theme
        };
        let theme = choab_core::themes::get(Some(active_theme_id));
        let palette = Palette::from_theme_with(&theme, cursor_accent);

        let tab_id = node
            .get("tab_id")
            .and_then(Value::as_u64)
            .map(|v| v as usize);
        let creator_pane = node
            .get("creator_pane")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let term = TerminalWidget::new_with_command(
            &dir,
            &font,
            shell.as_deref(),
            palette,
            &id,
            tab_id,
            creator_pane,
            scrollback,
            command,
            mode,
            keep_open,
            self.on_zoom.clone(),
        );
        if let Some(alias) = node
            .get("alias")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            term.set_alias(alias);
        }
        if !theme_override.is_empty() {
            term.set_theme_override(&theme_override);
        }
        if let Some(title) = node
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            term.set_status_caption(title);
        }
        {
            let cfg = self.config.borrow();
            term.card_height.set(default_sub_h);
            if let Some(h) = node
                .get("height")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .or_else(|| cfg.remembered_pane_height(&id))
            {
                if h >= 110 {
                    term.set_card_height(h, true);
                }
            }
            if let Some(m) = node
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| cfg.remembered_pane_model(&id))
            {
                if !m.trim().is_empty() {
                    *term.model.borrow_mut() = m;
                }
            }
            term.apply_config(&cfg);
        }
        term
    }
}

/// Apply a ratio (0.1..0.9) to a `gtk::Paned` as soon as it receives an allocation.
pub fn schedule_paned_ratio(paned: &gtk::Paned, ratio: f64) {
    let ratio = ratio.clamp(0.1, 0.9);
    let weak = paned.downgrade();
    let tries = Rc::new(Cell::new(0u32));
    glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
        let Some(paned) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let t = tries.get() + 1;
        tries.set(t);
        let extent = match paned.orientation() {
            gtk::Orientation::Horizontal => paned.width(),
            _ => paned.height(),
        };
        if extent > 20 {
            let position = ((extent as f64) * ratio).round() as i32;
            paned.set_position(position.clamp(10, extent - 10));
            return glib::ControlFlow::Break;
        }
        if t >= 60 {
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

/// Spawn all terminal leaves from a layout node in depth-first order:
/// index 0 becomes the `Brain` terminal, indices 1..N become the `Sub-Agents`
/// inside the scrollable sub-agents panel.
pub fn spawn_tab_terminals(node: &Value, spawner: &Spawner) -> Vec<Rc<TerminalWidget>> {
    let obj = node.as_object();
    let kind = obj
        .and_then(|o| o.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("term");

    if kind == "split" {
        let mut terms = spawn_tab_terminals(
            obj.and_then(|o| o.get("a")).unwrap_or(&Value::Null),
            spawner,
        );
        terms.extend(spawn_tab_terminals(
            obj.and_then(|o| o.get("b")).unwrap_or(&Value::Null),
            spawner,
        ));
        return terms;
    }

    vec![spawner.spawn(node)]
}

/// Infer whether a loaded layout tab tree should open with a Brain panel on the left
/// or in Terminals-Only (No Brain) mode.
pub fn infer_tab_has_brain(
    tree: &Value,
    explicit_brain: Option<bool>,
    default_brain: bool,
) -> bool {
    if let Some(b) = explicit_brain {
        return b;
    }
    let Some(obj) = tree.as_object() else {
        return default_brain;
    };
    if obj.get("type").and_then(Value::as_str) == Some("split") {
        let orient = obj
            .get("orientation")
            .and_then(Value::as_str)
            .unwrap_or("h");
        if matches!(orient, "v" | "vertical") {
            return false;
        }
        if let Some(a_id) = obj
            .get("a")
            .and_then(Value::as_object)
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
        {
            if matches!(a_id, "main" | "brain" | "queen" | "principal") {
                return true;
            }
        }
    }
    default_brain
}

