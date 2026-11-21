//! Pane trees: building them from a layout document and serialising the live
//! GTK tree back to JSON. A port of `python-ref/grove/panes.py`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
            .map(str::to_string)
            .unwrap_or_else(|| {
                let mut next = self.next_id.borrow_mut();
                *next += 1;
                format!("t{}", *next)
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

/// Build a GTK pane tree from a resolved layout node, returning the root widget
/// and every terminal in it (depth first).
pub fn build_tree(
    node: &Value,
    spawner: &Spawner,
    paned_style: bool,
) -> (Option<gtk::Widget>, Vec<Rc<TerminalWidget>>) {
    let obj = node.as_object();
    let kind = obj
        .and_then(|o| o.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("term");

    if kind == "split" {
        let orientation = match obj
            .and_then(|o| o.get("orientation"))
            .and_then(Value::as_str)
            .unwrap_or("h")
        {
            "v" => gtk::Orientation::Vertical,
            _ => gtk::Orientation::Horizontal,
        };
        let ratio = obj
            .and_then(|o| o.get("ratio"))
            .and_then(Value::as_f64)
            .unwrap_or(0.5);

        let (a, mut terms_a) = build_tree(
            obj.and_then(|o| o.get("a")).unwrap_or(&Value::Null),
            spawner,
            paned_style,
        );
        let (b, terms_b) = build_tree(
            obj.and_then(|o| o.get("b")).unwrap_or(&Value::Null),
            spawner,
            paned_style,
        );

        let paned = gtk::Paned::builder()
            .orientation(orientation)
            .wide_handle(false)
            .hexpand(true)
            .vexpand(true)
            .resize_start_child(true)
            .resize_end_child(true)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .build();
        if paned_style {
            paned.add_css_class("grove-paned");
        }
        if let Some(a) = a {
            paned.set_start_child(Some(&a));
        }
        if let Some(b) = b {
            paned.set_end_child(Some(&b));
        }
        schedule_paned_ratio(&paned, ratio);
        {
            let r = ratio;
            paned.connect_map(move |p| {
                schedule_paned_ratio(p, r);
            });
        }
        terms_a.extend(terms_b);
        return (Some(paned.upcast()), terms_a);
    }

    let term = spawner.spawn(node);
    let pane: gtk::Widget = term.pane_box.clone().upcast();
    (Some(pane), vec![term])
}

/// Serialise the live GTK pane tree back into a layout tree.
pub fn serialize_tree(
    widget: &gtk::Widget,
    terminals: &HashMap<String, Rc<TerminalWidget>>,
) -> Value {
    if let Some(paned) = widget.downcast_ref::<gtk::Paned>() {
        let horizontal = paned.orientation() == gtk::Orientation::Horizontal;
        let extent = if horizontal {
            paned.width()
        } else {
            paned.height()
        };
        let ratio = if extent > 0 {
            (paned.position() as f64 / extent as f64).clamp(0.1, 0.9)
        } else {
            0.5
        };
        let empty = Value::Null;
        return json!({
            "type": "split",
            "orientation": if horizontal { "h" } else { "v" },
            "ratio": ((ratio * 1000.0).round()) / 1000.0,
            "a": paned
                .start_child()
                .map(|child| serialize_tree(&child, terminals))
                .unwrap_or_else(|| empty.clone()),
            "b": paned
                .end_child()
                .map(|child| serialize_tree(&child, terminals))
                .unwrap_or(empty),
        });
    }

    if let Some(box_) = widget.downcast_ref::<gtk::Box>() {
        let box_name = box_.widget_name();
        if !box_name.is_empty() {
            if let Some(term) = terminals.get(box_name.as_str()) {
                return term.to_layout();
            }
        }
        let mut child_opt = box_.first_child();
        while let Some(child) = child_opt {
            let name = child.widget_name();
            if !name.is_empty() {
                if let Some(term) = terminals.get(name.as_str()) {
                    return term.to_layout();
                }
            }
            child_opt = child.next_sibling();
        }
    }
    json!({"type": "term", "cwd": "~", "command": ""})
}
