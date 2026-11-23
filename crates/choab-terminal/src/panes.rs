//! Pane trees: building them from a layout document and serialising the live
//! GTK tree back to JSON. A port of `python-ref/grove/panes.py`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use serde_json::{json, Value};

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
        let (default_dir, font, _scale, scrollback, shell, keep_open, cursor_accent, win_theme) = {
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
                if *next == 1 {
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

        let term = TerminalWidget::new_with_command(
            &dir,
            &font,
            shell.as_deref(),
            palette,
            &id,
            scrollback,
            command,
            mode,
            keep_open,
            self.on_zoom.clone(),
        );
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

/// Serialise `[Brain, Sub-Agent 1, ..., Sub-Agent N]` into a valid `choab-layout`
/// v1 tree (`Brain` on the left of a horizontal split, `Sub-Agents` stacked
/// vertically on the right).
pub fn serialize_tab_terms(terms: &[Rc<TerminalWidget>], brain_ratio: f64) -> Value {
    if terms.is_empty() {
        return json!({"type": "term", "cwd": "~", "command": ""});
    }
    if terms.len() == 1 {
        return terms[0].to_layout();
    }
    let sub_leaves: Vec<Value> = terms[1..].iter().map(|t| t.to_layout()).collect();
    let sub_tree = fold_vertical_splits(&sub_leaves);
    let ratio = ((brain_ratio.clamp(0.15, 0.85) * 1000.0).round()) / 1000.0;
    json!({
        "type": "split",
        "orientation": "h",
        "ratio": ratio,
        "a": terms[0].to_layout(),
        "b": sub_tree,
    })
}

fn fold_vertical_splits(leaves: &[Value]) -> Value {
    match leaves {
        [] => json!({"type": "term", "cwd": "~", "command": ""}),
        [single] => single.clone(),
        [first, rest @ ..] => {
            let ratio = ((1.0 / (leaves.len() as f64) * 1000.0).round()) / 1000.0;
            json!({
                "type": "split",
                "orientation": "v",
                "ratio": ratio.clamp(0.1, 0.9),
                "a": first.clone(),
                "b": fold_vertical_splits(rest),
            })
        }
    }
}
