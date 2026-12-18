//! A Chrome-style tab strip with 4 visual styles (`chrome`, `underline`,
//! `pill`, `segmented`), status dots, pane-count badges, middle-click close,
//! and right-click / double-click tab renaming.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use serde_json::{json, Value};

use crate::terminal::{DropEdge, TerminalWidget};

/// A 2D Tmux-style binary split tree of terminal panes (supports arbitrary nested
/// Horizontal `Left | Right` and Vertical `Top / Bottom` splits).
#[derive(Clone, Debug)]
pub enum PaneNode {
    Leaf(String),
    Split {
        orientation: gtk::Orientation,
        ratio: Rc<Cell<f64>>,
        a: Box<PaneNode>,
        b: Box<PaneNode>,
    },
}

impl PaneNode {
    pub fn collect_ids(&self, out: &mut Vec<String>) {
        match self {
            PaneNode::Leaf(id) => out.push(id.clone()),
            PaneNode::Split { a, b, .. } => {
                a.collect_ids(out);
                b.collect_ids(out);
            }
        }
    }

    pub fn remove_leaf(node: PaneNode, target_id: &str) -> Option<PaneNode> {
        match node {
            PaneNode::Leaf(id) => {
                if id == target_id {
                    None
                } else {
                    Some(PaneNode::Leaf(id))
                }
            }
            PaneNode::Split {
                orientation,
                ratio,
                a,
                b,
            } => {
                let next_a = Self::remove_leaf(*a, target_id);
                let next_b = Self::remove_leaf(*b, target_id);
                match (next_a, next_b) {
                    (Some(na), Some(nb)) => Some(PaneNode::Split {
                        orientation,
                        ratio,
                        a: Box::new(na),
                        b: Box::new(nb),
                    }),
                    (Some(na), None) => Some(na),
                    (None, Some(nb)) => Some(nb),
                    (None, None) => None,
                }
            }
        }
    }

    pub fn swap_leaves(&mut self, id1: &str, id2: &str) {
        match self {
            PaneNode::Leaf(id) => {
                if id == id1 {
                    *id = id2.to_string();
                } else if id == id2 {
                    *id = id1.to_string();
                }
            }
            PaneNode::Split { a, b, .. } => {
                a.swap_leaves(id1, id2);
                b.swap_leaves(id1, id2);
            }
        }
    }

    pub fn split_at_leaf(
        node: PaneNode,
        target_id: &str,
        new_id: &str,
        edge: DropEdge,
    ) -> (PaneNode, bool) {
        match node {
            PaneNode::Leaf(id) => {
                if id == target_id {
                    let (orient, new_first) = match edge {
                        DropEdge::Left | DropEdge::OuterLeft => (gtk::Orientation::Horizontal, true),
                        DropEdge::Right | DropEdge::OuterRight => {
                            (gtk::Orientation::Horizontal, false)
                        }
                        DropEdge::Top | DropEdge::OuterTop => (gtk::Orientation::Vertical, true),
                        DropEdge::Bottom | DropEdge::OuterBottom | DropEdge::Center => {
                            (gtk::Orientation::Vertical, false)
                        }
                    };
                    let (a_id, b_id) = if new_first {
                        (new_id.to_string(), id)
                    } else {
                        (id, new_id.to_string())
                    };
                    (
                        PaneNode::Split {
                            orientation: orient,
                            ratio: Rc::new(Cell::new(0.5)),
                            a: Box::new(PaneNode::Leaf(a_id)),
                            b: Box::new(PaneNode::Leaf(b_id)),
                        },
                        true,
                    )
                } else {
                    (PaneNode::Leaf(id), false)
                }
            }
            PaneNode::Split {
                orientation,
                ratio,
                a,
                b,
            } => {
                let (next_a, found_a) = Self::split_at_leaf(*a, target_id, new_id, edge);
                if found_a {
                    return (
                        PaneNode::Split {
                            orientation,
                            ratio,
                            a: Box::new(next_a),
                            b,
                        },
                        true,
                    );
                }
                let (next_b, found_b) = Self::split_at_leaf(*b, target_id, new_id, edge);
                (
                    PaneNode::Split {
                        orientation,
                        ratio,
                        a: Box::new(next_a),
                        b: Box::new(next_b),
                    },
                    found_b,
                )
            }
        }
    }

    pub fn from_json_with_terms(
        node: &Value,
        terms: &[Rc<TerminalWidget>],
        idx: &mut usize,
    ) -> Option<PaneNode> {
        let obj = node.as_object()?;
        if obj.get("type").and_then(Value::as_str) == Some("split") {
            let orient_str = obj
                .get("orientation")
                .and_then(Value::as_str)
                .unwrap_or("h");
            let orientation = if matches!(orient_str, "v" | "vertical") {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            };
            let ratio = obj
                .get("ratio")
                .and_then(Value::as_f64)
                .unwrap_or(0.5)
                .clamp(0.1, 0.9);
            let a = Self::from_json_with_terms(obj.get("a")?, terms, idx)?;
            let b = Self::from_json_with_terms(obj.get("b")?, terms, idx)?;
            return Some(PaneNode::Split {
                orientation,
                ratio: Rc::new(Cell::new(ratio)),
                a: Box::new(a),
                b: Box::new(b),
            });
        }
        let term = terms.get(*idx)?;
        *idx += 1;
        Some(PaneNode::Leaf(term.id()))
    }

    pub fn to_json(&self, terms: &[Rc<TerminalWidget>]) -> Value {
        match self {
            PaneNode::Leaf(id) => terms
                .iter()
                .find(|t| t.id() == *id)
                .map(|t| t.to_layout())
                .unwrap_or_else(|| json!({"type": "term", "cwd": "~", "command": ""})),
            PaneNode::Split {
                orientation,
                ratio,
                a,
                b,
            } => {
                let orient_str = match orientation {
                    gtk::Orientation::Horizontal => "h",
                    _ => "v",
                };
                let r = ((ratio.get().clamp(0.1, 0.9) * 1000.0).round()) / 1000.0;
                json!({
                    "type": "split",
                    "orientation": orient_str,
                    "ratio": r,
                    "a": a.to_json(terms),
                    "b": b.to_json(terms),
                })
            }
        }
    }
}

/// One tab of state: supports both `[Brain] | [Scrollable 2D Sub-Agents Panel]`
/// (`has_brain = true`) and `Terminals Only (Full 2D Tmux Split Tree + Scrollable)` (`has_brain = false`).
pub struct Tab {
    #[allow(dead_code)]
    pub id: usize,
    pub title: RefCell<String>,
    pub fixed_title: RefCell<Option<String>>,
    pub tooltip: RefCell<String>,
    pub content: gtk::Box,
    pub main_paned: gtk::Paned,
    pub brain_slot: gtk::Box,
    pub subagents_panel: gtk::Box,
    pub subagents_title_label: gtk::Label,
    pub subagents_chips: gtk::Box,
    pub subagents_scroller: gtk::ScrolledWindow,
    pub subagents_box: gtk::Box,
    pub brain_toggle_btn: gtk::ToggleButton,
    pub add_sub_btn: gtk::Button,
    pub subagent_card_height: Rc<Cell<i32>>,
    pub has_brain: Rc<Cell<bool>>,
    pub pane_tree: RefCell<Option<PaneNode>>,
    pub terms: Rc<RefCell<Vec<Rc<crate::terminal::TerminalWidget>>>>,
    pub focused: Cell<usize>,
}

impl Tab {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: usize,
        initial_title: String,
        fixed_title: Option<String>,
        terms: Vec<Rc<crate::terminal::TerminalWidget>>,
        initial_has_brain: bool,
        default_card_height: i32,
        on_add_subagent: Rc<dyn Fn()>,
        on_toggle_brain: Rc<dyn Fn(bool)>,
    ) -> Tab {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("grove-tab-page");
        content.set_hexpand(true);
        content.set_vexpand(true);

        let brain_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        brain_slot.add_css_class("grove-brain-slot");
        brain_slot.set_hexpand(true);
        brain_slot.set_vexpand(true);

        let subagents_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        subagents_panel.add_css_class("grove-subagents-panel");
        subagents_panel.set_hexpand(true);
        subagents_panel.set_vexpand(true);

        let subagents_header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        subagents_header.add_css_class("grove-subagents-header");

        let subagents_title_label = gtk::Label::new(Some("TERMINALS"));
        subagents_title_label.add_css_class("grove-subagents-title");
        subagents_header.append(&subagents_title_label);

        let subagents_chips = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let chips_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .propagate_natural_height(true)
            .child(&subagents_chips)
            .build();
        subagents_header.append(&chips_scroller);

        let brain_toggle_btn = gtk::ToggleButton::with_label(if initial_has_brain {
            "Brain: On"
        } else {
            "No Brain"
        });
        brain_toggle_btn.add_css_class("flat");
        brain_toggle_btn.add_css_class("grove-wf-step");
        brain_toggle_btn.set_active(initial_has_brain);
        brain_toggle_btn.set_tooltip_text(Some(
            "Toggle between Terminals Only (No Brain) and Brain + Sub-Agents layout",
        ));
        subagents_header.append(&brain_toggle_btn);

        let density_btn = gtk::Button::with_label("↕ Height");
        density_btn.add_css_class("flat");
        density_btn.add_css_class("grove-wf-step");
        density_btn.set_tooltip_text(Some(
            "Cycle default card height (or drag any card's bottom border to resize freely)",
        ));
        subagents_header.append(&density_btn);

        let add_sub_btn = gtk::Button::with_label(if initial_has_brain {
            "＋ Sub-Agent"
        } else {
            "＋ Terminal"
        });
        add_sub_btn.add_css_class("flat");
        add_sub_btn.add_css_class("grove-wf-step");
        add_sub_btn.set_tooltip_text(Some(
            "Add a new terminal pane into this scrollable panel (Ctrl+Shift+D)",
        ));
        {
            let cb = on_add_subagent.clone();
            add_sub_btn.connect_clicked(move |_| cb());
        }
        subagents_header.append(&add_sub_btn);
        subagents_panel.append(&subagents_header);

        let subagents_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        subagents_box.add_css_class("grove-subagents-list");
        subagents_box.set_hexpand(true);
        subagents_box.set_vexpand(true);

        let subagents_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(&subagents_box)
            .build();
        subagents_scroller.add_css_class("grove-subagents-scroll");
        subagents_panel.append(&subagents_scroller);

        let main_paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .wide_handle(false)
            .hexpand(true)
            .vexpand(true)
            .resize_start_child(true)
            .resize_end_child(true)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .start_child(&brain_slot)
            .build();
        main_paned.add_css_class("grove-paned");
        content.append(&main_paned);

        let terms_rc = Rc::new(RefCell::new(terms));
        let card_height_cell = Rc::new(Cell::new(default_card_height.clamp(140, 1200)));
        let has_brain_cell = Rc::new(Cell::new(initial_has_brain));

        {
            let terms_c = terms_rc.clone();
            let ch_c = card_height_cell.clone();
            let hb_c = has_brain_cell.clone();
            density_btn.connect_clicked(move |btn| {
                let cur = ch_c.get();
                let (next, lbl) = if cur < 230 {
                    (280, "↕ Normal")
                } else if cur < 350 {
                    (440, "↕ Tall")
                } else if cur < 520 {
                    (620, "↕ XL")
                } else {
                    (200, "↕ Compact")
                };
                ch_c.set(next);
                btn.set_label(lbl);
                let skip = if hb_c.get() { 1 } else { 0 };
                let list = terms_c.borrow();
                if !hb_c.get() && list.len() == 1 {
                    return;
                }
                for term in list.iter().skip(skip) {
                    term.custom_height.set(false);
                    term.set_card_height(next, false);
                }
            });
        }

        let tab = Tab {
            id,
            title: RefCell::new(initial_title),
            fixed_title: RefCell::new(fixed_title),
            tooltip: RefCell::new(String::new()),
            content,
            main_paned,
            brain_slot,
            subagents_panel,
            subagents_title_label,
            subagents_chips,
            subagents_scroller,
            subagents_box,
            brain_toggle_btn: brain_toggle_btn.clone(),
            add_sub_btn,
            subagent_card_height: card_height_cell,
            has_brain: has_brain_cell.clone(),
            pane_tree: RefCell::new(None),
            terms: terms_rc,
            focused: Cell::new(0),
        };
        tab.rearrange_panes();

        {
            let hb_c = tab.has_brain.clone();
            let on_tb = on_toggle_brain.clone();
            brain_toggle_btn.connect_toggled(move |btn| {
                let active = btn.is_active();
                btn.set_label(if active { "Brain: On" } else { "No Brain" });
                if hb_c.get() != active {
                    hb_c.set(active);
                    on_tb(active);
                }
            });
        }

        tab
    }

    pub fn set_has_brain(&self, enabled: bool) {
        self.has_brain.set(enabled);
        if self.brain_toggle_btn.is_active() != enabled {
            self.brain_toggle_btn.set_active(enabled);
        }
        self.brain_toggle_btn
            .set_label(if enabled { "Brain: On" } else { "No Brain" });
        self.add_sub_btn
            .set_label(if enabled { "＋ Sub-Agent" } else { "＋ Terminal" });
        self.rearrange_panes();
    }

    /// Initialize `pane_tree` from a loaded layout JSON tree so 2D horizontal/vertical
    /// splits and ratios are preserved 1:1.
    pub fn init_pane_tree_from_json(&self, tree: &Value) {
        let terms = self.terms.borrow();
        if terms.len() <= 1 {
            *self.pane_tree.borrow_mut() = terms.first().map(|t| PaneNode::Leaf(t.id()));
            return;
        }
        if self.has_brain.get() {
            // In Brain mode, `terms[0]` is on the left (`a`), and `b` is the sub-agents 2D tree
            if let Some(b_node) = tree.as_object().and_then(|o| o.get("b")) {
                let mut idx = 1usize;
                if let Some(parsed) = PaneNode::from_json_with_terms(b_node, &terms, &mut idx) {
                    *self.pane_tree.borrow_mut() = Some(parsed);
                    drop(terms);
                    self.rearrange_panes();
                    return;
                }
            }
        } else {
            let mut idx = 0usize;
            if let Some(parsed) = PaneNode::from_json_with_terms(tree, &terms, &mut idx) {
                *self.pane_tree.borrow_mut() = Some(parsed);
                drop(terms);
                self.rearrange_panes();
                return;
            }
        }
        drop(terms);
        self.rearrange_panes();
    }

    /// Serialize this tab's live 2D layout tree (including user-dragged split ratios) to JSON.
    pub fn to_layout_json(&self, brain_ratio: f64) -> Value {
        let terms = self.terms.borrow();
        if terms.is_empty() {
            return json!({"type": "term", "cwd": "~", "command": ""});
        }
        if terms.len() == 1 {
            return terms[0].to_layout();
        }
        self.sync_pane_tree(gtk::Orientation::Vertical);
        let tree_json = self
            .pane_tree
            .borrow()
            .as_ref()
            .map(|n| n.to_json(&terms))
            .unwrap_or_else(|| terms.last().unwrap().to_layout());
        if self.has_brain.get() {
            let r = ((brain_ratio.clamp(0.15, 0.85) * 1000.0).round()) / 1000.0;
            json!({
                "type": "split",
                "orientation": "h",
                "ratio": r,
                "a": terms[0].to_layout(),
                "b": tree_json,
            })
        } else {
            tree_json
        }
    }

    /// Reconcile `pane_tree` with the active terminal IDs in the right/main panel.
    pub fn sync_pane_tree(&self, default_orient: gtk::Orientation) {
        let terms = self.terms.borrow();
        let skip = if self.has_brain.get() { 1 } else { 0 };
        let active_ids: Vec<String> = terms.iter().skip(skip).map(|t| t.id()).collect();
        drop(terms);

        let mut cur = self.pane_tree.borrow_mut().take();
        if active_ids.is_empty() {
            *self.pane_tree.borrow_mut() = None;
            return;
        }

        // 1. Prune leaves no longer in active_ids
        if let Some(node) = cur.take() {
            let mut existing = Vec::new();
            node.collect_ids(&mut existing);
            let mut pruned = Some(node);
            for old_id in existing {
                if !active_ids.contains(&old_id) {
                    pruned = pruned.and_then(|n| PaneNode::remove_leaf(n, &old_id));
                }
            }
            cur = pruned;
        }

        // 2. Append any new IDs in active_ids
        let mut present = Vec::new();
        if let Some(ref node) = cur {
            node.collect_ids(&mut present);
        }
        for id in active_ids {
            if !present.contains(&id) {
                cur = Some(match cur.take() {
                    None => PaneNode::Leaf(id.clone()),
                    Some(root) => PaneNode::Split {
                        orientation: default_orient,
                        ratio: Rc::new(Cell::new(0.5)),
                        a: Box::new(root),
                        b: Box::new(PaneNode::Leaf(id.clone())),
                    },
                });
                present.push(id);
            }
        }
        *self.pane_tree.borrow_mut() = cur;
    }

    /// Insert or move `new_id` relative to `target_id` along `edge` (`Left`, `Right`, `Top`, `Bottom`, `Center`, `Outer*`).
    pub fn apply_drop_edge(&self, source_id: &str, target_id: &str, edge: DropEdge) {
        if source_id == target_id {
            return;
        }
        let brain_id = if self.has_brain.get() {
            self.terms.borrow().first().map(|t| t.id())
        } else {
            None
        };

        // 1. Center drop = Swap panes in place
        if edge == DropEdge::Center {
            {
                let mut terms = self.terms.borrow_mut();
                let p1 = terms.iter().position(|t| t.id() == source_id);
                let p2 = terms.iter().position(|t| t.id() == target_id);
                if let (Some(i1), Some(i2)) = (p1, p2) {
                    terms.swap(i1, i2);
                    self.focused.set(i2);
                }
            }
            if let Some(ref mut root) = *self.pane_tree.borrow_mut() {
                root.swap_leaves(source_id, target_id);
            }
            self.rearrange_panes();
            return;
        }

        // 2. If Brain mode is on and the user drops onto an edge of the Brain pane (or drags the Brain pane to an edge):
        if let Some(ref b_id) = brain_id {
            if target_id == b_id || source_id == b_id {
                if target_id == b_id && matches!(edge, DropEdge::Left | DropEdge::OuterLeft) {
                    // Dropping on the left edge of the Brain promotes `source_id` to Brain
                    {
                        let mut terms = self.terms.borrow_mut();
                        if let Some(pos) = terms.iter().position(|t| t.id() == source_id) {
                            terms.swap(0, pos);
                            self.focused.set(0);
                        }
                    }
                    if let Some(ref mut root) = *self.pane_tree.borrow_mut() {
                        root.swap_leaves(source_id, b_id);
                    }
                    self.rearrange_panes();
                    return;
                }
                // For Top / Bottom / Right edge drops involving the Brain pane, convert the tab to full 2D Tmux tree mode
                // so the Brain pane and the other panes can be aligned vertically or horizontally!
                let prev_sub_tree = self.pane_tree.borrow_mut().take();
                self.has_brain.set(false);
                if self.brain_toggle_btn.is_active() {
                    self.brain_toggle_btn.set_active(false);
                }
                self.brain_toggle_btn.set_label("No Brain");
                self.add_sub_btn.set_label("＋ Terminal");
                *self.pane_tree.borrow_mut() = match prev_sub_tree {
                    Some(sub) => Some(PaneNode::Split {
                        orientation: gtk::Orientation::Horizontal,
                        ratio: Rc::new(Cell::new(0.44)),
                        a: Box::new(PaneNode::Leaf(b_id.clone())),
                        b: Box::new(sub),
                    }),
                    None => Some(PaneNode::Leaf(b_id.clone())),
                };
            }
        }

        self.sync_pane_tree(gtk::Orientation::Vertical);
        let mut root_opt = self.pane_tree.borrow_mut().take();
        // Remove `source_id` from its old spot in the tree first
        if let Some(root) = root_opt.take() {
            root_opt = PaneNode::remove_leaf(root, source_id);
        }

        let new_root = match root_opt {
            None => PaneNode::Leaf(source_id.to_string()),
            Some(root) => match edge {
                DropEdge::OuterLeft => PaneNode::Split {
                    orientation: gtk::Orientation::Horizontal,
                    ratio: Rc::new(Cell::new(0.35)),
                    a: Box::new(PaneNode::Leaf(source_id.to_string())),
                    b: Box::new(root),
                },
                DropEdge::OuterRight => PaneNode::Split {
                    orientation: gtk::Orientation::Horizontal,
                    ratio: Rc::new(Cell::new(0.65)),
                    a: Box::new(root),
                    b: Box::new(PaneNode::Leaf(source_id.to_string())),
                },
                DropEdge::OuterTop => PaneNode::Split {
                    orientation: gtk::Orientation::Vertical,
                    ratio: Rc::new(Cell::new(0.35)),
                    a: Box::new(PaneNode::Leaf(source_id.to_string())),
                    b: Box::new(root),
                },
                DropEdge::OuterBottom => PaneNode::Split {
                    orientation: gtk::Orientation::Vertical,
                    ratio: Rc::new(Cell::new(0.65)),
                    a: Box::new(root),
                    b: Box::new(PaneNode::Leaf(source_id.to_string())),
                },
                _ => {
                    let (split_root, found) =
                        PaneNode::split_at_leaf(root, target_id, source_id, edge);
                    if found {
                        split_root
                    } else {
                        let orient = match edge {
                            DropEdge::Left | DropEdge::Right => gtk::Orientation::Horizontal,
                            _ => gtk::Orientation::Vertical,
                        };
                        PaneNode::Split {
                            orientation: orient,
                            ratio: Rc::new(Cell::new(0.5)),
                            a: Box::new(split_root),
                            b: Box::new(PaneNode::Leaf(source_id.to_string())),
                        }
                    }
                }
            },
        };

        *self.pane_tree.borrow_mut() = Some(new_root);
        self.rearrange_panes();
    }

    /// Arrange panes according to `self.has_brain` and the 2D `self.pane_tree`:
    /// - `terms.len() <= 1`: single terminal fills 100% of the tab cleanly.
    /// - `has_brain == true`: `terms[0]` lives in `brain_slot` on the left,
    ///   and `terms[1..]` are rendered as a 2D Tmux split tree inside the scrollable `subagents_box` on the right.
    /// - `has_brain == false` (Terminals Only): `brain_slot` is hidden and ALL `terms[0..]`
    ///   are rendered as a 2D Tmux split tree inside the full-width scrollable & height-extendable `subagents_box`!
    pub fn rearrange_panes(&self) {
        self.sync_pane_tree(gtk::Orientation::Vertical);
        let terms = self.terms.borrow();
        // Detach all pane_boxes from their current parents (whether gtk::Box or nested gtk::Paned)
        for term in terms.iter() {
            if let Some(parent) = term.pane_box.parent() {
                if let Some(b) = parent.downcast_ref::<gtk::Box>() {
                    b.remove(&term.pane_box);
                } else if let Some(p) = parent.downcast_ref::<gtk::Paned>() {
                    if p.start_child().as_ref() == Some(term.pane_box.upcast_ref()) {
                        p.set_start_child(None::<&gtk::Widget>);
                    } else if p.end_child().as_ref() == Some(term.pane_box.upcast_ref()) {
                        p.set_end_child(None::<&gtk::Widget>);
                    }
                }
            }
        }
        while let Some(c) = self.brain_slot.first_child() {
            self.brain_slot.remove(&c);
        }
        while let Some(c) = self.subagents_box.first_child() {
            self.subagents_box.remove(&c);
        }

        let has_brain = self.has_brain.get();
        let default_h = self.subagent_card_height.get();

        if terms.len() <= 1 {
            if self.main_paned.start_child().is_none() {
                self.main_paned.set_start_child(Some(&self.brain_slot));
            }
            if self.main_paned.end_child().is_some() {
                self.main_paned.set_end_child(None::<&gtk::Widget>);
            }
            if let Some(only) = terms.first() {
                only.is_brain_pane.set(has_brain);
                only.set_subagent_role(false, 0);
                self.brain_slot.append(&only.pane_box);
            }
        } else if has_brain {
            let need_ratio =
                self.main_paned.start_child().is_none() || self.main_paned.end_child().is_none();
            if self.main_paned.start_child().is_none() {
                self.main_paned.set_start_child(Some(&self.brain_slot));
            }
            if self.main_paned.end_child().is_none() {
                self.main_paned.set_end_child(Some(&self.subagents_panel));
            }
            if need_ratio {
                crate::panes::schedule_paned_ratio(&self.main_paned, 0.44);
            }
            if let Some(brain) = terms.first() {
                brain.is_brain_pane.set(true);
                brain.set_subagent_role(false, 0);
                self.brain_slot.append(&brain.pane_box);
            }
            for sub in terms.iter().skip(1) {
                sub.is_brain_pane.set(false);
                sub.set_subagent_role(true, default_h);
            }
            if let Some(ref root_node) = *self.pane_tree.borrow() {
                if let Some(tree_widget) = build_node_widget(root_node, &terms) {
                    self.subagents_box.append(&tree_widget);
                }
            }
        } else {
            if self.main_paned.start_child().is_some() {
                self.main_paned.set_start_child(None::<&gtk::Widget>);
            }
            if self.main_paned.end_child().is_none() {
                self.main_paned.set_end_child(Some(&self.subagents_panel));
            }
            for term in terms.iter() {
                term.is_brain_pane.set(false);
                term.set_subagent_role(true, default_h);
            }
            if let Some(ref root_node) = *self.pane_tree.borrow() {
                if let Some(tree_widget) = build_node_widget(root_node, &terms) {
                    self.subagents_box.append(&tree_widget);
                }
            }
        }
        drop(terms);
        self.refresh_subagents_header();
    }

    pub fn refresh_subagents_header(&self) {
        let terms = self.terms.borrow();
        let has_brain = self.has_brain.get();
        let skip = if has_brain { 1 } else { 0 };
        let count = terms.len().saturating_sub(skip);
        if has_brain {
            self.subagents_title_label
                .set_text(&format!("SUB-AGENTS ({count})"));
            self.add_sub_btn.set_label("＋ Sub-Agent");
        } else {
            self.subagents_title_label
                .set_text(&format!("TERMINALS ({count})"));
            self.add_sub_btn.set_label("＋ Terminal");
        }
        while let Some(c) = self.subagents_chips.first_child() {
            self.subagents_chips.remove(&c);
        }
        let focused_idx = self.focused.get();
        for (idx, term) in terms.iter().enumerate().skip(skip) {
            let id = term.id();
            let status = term.status_caption.borrow().clone();
            let label = if status.is_empty() {
                format!("#{id}")
            } else {
                format!("#{id} · {status}")
            };
            let btn = gtk::Button::with_label(&label);
            btn.add_css_class("flat");
            btn.add_css_class("grove-wf-agent");
            if idx == focused_idx {
                btn.add_css_class("focused");
            }
            let scroller = self.subagents_scroller.clone();
            let term_c = term.clone();
            let terms_c = self.terms.clone();
            let hb_c = self.has_brain.clone();
            btn.connect_clicked(move |_| {
                if term_c.collapsed.get() {
                    term_c.collapsed.set(false);
                    term_c.term_body.set_visible(true);
                    term_c.resize_bar.set_visible(term_c.is_subagent.get());
                    term_c
                        .pane_box
                        .set_height_request(term_c.card_height.get());
                }
                term_c.area.grab_focus();
                let s = if hb_c.get() { 1 } else { 0 };
                let mut target_y = 0.0_f64;
                for prev in terms_c.borrow().iter().skip(s).take(idx.saturating_sub(s)) {
                    target_y += (prev.effective_card_height() + 8) as f64;
                }
                let vadj = scroller.vadjustment();
                vadj.set_value(target_y.clamp(0.0, (vadj.upper() - vadj.page_size()).max(0.0)));
            });

            // Make each pane chip a Capture-phase DragSource so dragging a chip onto a tab or pane edge works reliably
            let chip_drag = gtk::DragSource::new();
            chip_drag.set_actions(gdk::DragAction::MOVE);
            chip_drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            let drag_id = id.clone();
            chip_drag.connect_prepare(move |_src, _x, _y| {
                if drag_id.is_empty() {
                    return None;
                }
                let payload = format!("pane:{drag_id}");
                Some(gdk::ContentProvider::for_value(&payload.to_value()))
            });
            btn.add_controller(chip_drag);

            self.subagents_chips.append(&btn);
        }
    }

    pub fn scroll_subagent_into_view(&self, term_idx: usize) {
        let has_brain = self.has_brain.get();
        if has_brain && term_idx == 0 {
            return;
        }
        let skip = if has_brain { 1 } else { 0 };
        if term_idx < skip {
            return;
        }
        let (card_top, card_h) = {
            let terms = self.terms.borrow();
            if terms.len() <= 1 {
                return;
            }
            let mut y = 0.0_f64;
            for prev in terms.iter().skip(skip).take(term_idx - skip) {
                y += (prev.effective_card_height() + 8) as f64;
            }
            let h = terms
                .get(term_idx)
                .map(|t| t.effective_card_height() as f64)
                .unwrap_or(280.0);
            (y, h)
        };
        let scroller = self.subagents_scroller.clone();
        glib::idle_add_local_once(move || {
            let vadj = scroller.vadjustment();
            let card_bottom = card_top + card_h;
            let cur = vadj.value();
            let page = vadj.page_size();
            if card_top < cur {
                vadj.set_value(card_top.max(0.0));
            } else if card_bottom > cur + page && page > 0.0 {
                vadj.set_value((card_bottom - page + 16.0).max(0.0));
            }
        });
    }

    pub fn focused_term(&self) -> Option<Rc<crate::terminal::TerminalWidget>> {
        let terms = self.terms.borrow();
        terms
            .get(self.focused.get())
            .cloned()
            .or_else(|| terms.first().cloned())
    }

    pub fn term_count(&self) -> usize {
        self.terms.borrow().len()
    }
}

pub struct TabStrip {
    pub root: gtk::Box,
    inner: gtk::Box,
    pub plus: gtk::Button,
    tabs: Rc<RefCell<Vec<Tab>>>,
    selected: Cell<usize>,
    on_select: RefCell<Rc<dyn Fn(usize)>>,
    on_close: RefCell<Rc<dyn Fn(usize)>>,
    on_rename: RefCell<Rc<dyn Fn(usize)>>,
    on_reorder_tab: RefCell<Rc<dyn Fn(usize, usize)>>,
    on_drop_pane_on_tab: RefCell<Rc<dyn Fn(String, Option<usize>)>>,
}

impl TabStrip {
    pub fn new(tabs: Rc<RefCell<Vec<Tab>>>, style: &str) -> TabStrip {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("grove-tabstrip");
        root.set_valign(gtk::Align::Fill);
        root.set_halign(gtk::Align::Fill);
        root.set_hexpand(true);

        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        inner.add_css_class("grove-tabs");
        inner.set_valign(gtk::Align::End);
        inner.set_halign(gtk::Align::Start);

        let plus = gtk::Button::from_icon_name("choab-plus-symbolic");
        plus.add_css_class("flat");
        plus.add_css_class("grove-tab-new");
        plus.set_valign(gtk::Align::Center);
        plus.set_tooltip_text(Some("New tab (Ctrl+Shift+T) — or drop a pane here to detach into a new tab"));

        let track = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        track.set_valign(gtk::Align::Fill);
        track.set_halign(gtk::Align::Start);
        track.append(&inner);
        track.append(&plus);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .hexpand(true)
            .valign(gtk::Align::Fill)
            .halign(gtk::Align::Fill)
            .child(&track)
            .build();
        scroller.add_css_class("grove-tabscroll");

        root.append(&scroller);

        let strip = TabStrip {
            root,
            inner,
            plus,
            tabs,
            selected: Cell::new(0),
            on_select: RefCell::new(Rc::new(|_| {})),
            on_close: RefCell::new(Rc::new(|_| {})),
            on_rename: RefCell::new(Rc::new(|_| {})),
            on_reorder_tab: RefCell::new(Rc::new(|_, _| {})),
            on_drop_pane_on_tab: RefCell::new(Rc::new(|_, _| {})),
        };

        strip.set_style(style);
        strip.rebuild();
        strip
    }

    #[allow(clippy::too_many_arguments)]
    pub fn connect_callbacks(
        &self,
        on_select: Rc<dyn Fn(usize)>,
        on_close: Rc<dyn Fn(usize)>,
        on_new: Rc<dyn Fn()>,
        on_rename: Rc<dyn Fn(usize)>,
        on_reorder_tab: Rc<dyn Fn(usize, usize)>,
        on_drop_pane_on_tab: Rc<dyn Fn(String, Option<usize>)>,
    ) {
        *self.on_select.borrow_mut() = on_select;
        *self.on_close.borrow_mut() = on_close;
        *self.on_rename.borrow_mut() = on_rename;
        *self.on_reorder_tab.borrow_mut() = on_reorder_tab;
        *self.on_drop_pane_on_tab.borrow_mut() = on_drop_pane_on_tab.clone();
        self.plus.connect_clicked(move |_| on_new());

        // Allow dropping a pane onto the '+' button to detach it into a brand-new tab
        let plus_drop = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let plus_ref = self.plus.clone();
        plus_drop.connect_enter(move |_, _, _| {
            plus_ref.add_css_class("drop-target");
            gdk::DragAction::MOVE
        });
        let plus_ref2 = self.plus.clone();
        plus_drop.connect_leave(move |_| {
            plus_ref2.remove_css_class("drop-target");
        });
        let plus_ref3 = self.plus.clone();
        plus_drop.connect_drop(move |_, val, _, _| {
            plus_ref3.remove_css_class("drop-target");
            let Ok(payload) = val.get::<String>() else {
                return false;
            };
            if let Some(term_id) = payload.strip_prefix("pane:") {
                if !term_id.is_empty() {
                    on_drop_pane_on_tab(term_id.to_string(), None);
                    return true;
                }
            }
            false
        });
        self.plus.add_controller(plus_drop);

        self.rebuild();
    }

    pub fn set_style(&self, style: &str) {
        for name in ["tabs-chrome", "tabs-underline", "tabs-pill", "tabs-segmented"] {
            self.root.remove_css_class(name);
        }
        let style = match style {
            "underline" | "pill" | "segmented" => style,
            _ => "chrome",
        };
        self.root.add_css_class(&format!("tabs-{style}"));
    }

    /// Rebuild the buttons from the tab list.
    pub fn rebuild(&self) {
        while let Some(child) = self.inner.first_child() {
            self.inner.remove(&child);
        }
        let on_select = self.on_select.borrow().clone();
        let on_close = self.on_close.borrow().clone();
        let on_rename = self.on_rename.borrow().clone();
        let on_reorder_tab = self.on_reorder_tab.borrow().clone();
        let on_drop_pane_on_tab = self.on_drop_pane_on_tab.borrow().clone();
        let tabs = self.tabs.borrow();
        for (index, tab) in tabs.iter().enumerate() {
            let button = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            button.add_css_class("grove-tab");
            button.set_valign(gtk::Align::Fill);
            if index == self.selected.get() {
                button.add_css_class("active");
            }

            let title_text = tab.title.borrow().clone();
            let tooltip_text = {
                let tip = tab.tooltip.borrow().clone();
                if tip.is_empty() {
                    format!("{title_text}\nDrag to reorder · Drop a pane here to move it into this tab · Double-click to rename")
                } else {
                    format!("{title_text} — {tip}\nDrag to reorder · Drop a pane here to move it into this tab · Double-click to rename")
                }
            };
            button.set_tooltip_text(Some(&tooltip_text));

            // Status dot (reflects active state or working/done/blocked caption)
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("grove-tab-dot");
            dot.set_valign(gtk::Align::Center);
            let lower = title_text.to_lowercase();
            if lower.contains("done") || lower.contains("green") {
                dot.add_css_class("done");
            } else if lower.contains("blocked") || lower.contains("question") {
                dot.add_css_class("blocked");
            } else if lower.contains("working") {
                dot.add_css_class("working");
            }
            button.append(&dot);

            let label = gtk::Label::new(Some(&title_text));
            label.add_css_class("grove-tab-title");
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_single_line_mode(true);
            label.set_max_width_chars(24);
            label.set_hexpand(true);
            button.append(&label);

            let pane_count = tab.term_count();
            if pane_count > 1 {
                let badge = gtk::Label::new(Some(&format!("{pane_count}")));
                badge.add_css_class("grove-tab-badge");
                badge.set_valign(gtk::Align::Center);
                badge.set_tooltip_text(Some(&format!("{pane_count} panes in this tab")));
                button.append(&badge);
            }

            let close = gtk::Button::from_icon_name("choab-close-symbolic");
            close.add_css_class("flat");
            close.add_css_class("grove-tab-close");
            close.set_valign(gtk::Align::Center);
            close.set_tooltip_text(Some("Close tab"));
            {
                let on_close = on_close.clone();
                close.connect_clicked(move |_| on_close(index));
            }
            {
                // Capture-phase click handler on the 'X' close button so the tab's
                // click/drag controllers never swallow the close click!
                let close_click = gtk::GestureClick::new();
                close_click.set_button(1);
                close_click.set_propagation_phase(gtk::PropagationPhase::Capture);
                let on_close = on_close.clone();
                close_click.connect_pressed(move |gesture, _n, _x, _y| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    on_close(index);
                });
                close.add_controller(close_click);
            }
            button.append(&close);

            {
                let on_select = on_select.clone();
                let on_close = on_close.clone();
                let on_rename = on_rename.clone();
                let button_ref = button.clone();
                let close_ref = close.clone();
                let click = gtk::GestureClick::new();
                click.set_button(0);
                click.connect_pressed(move |gesture, n_press, x, y| {
                    // If the pointer is inside the 'X' close button, let the close action run
                    if let Some(bounds) = close_ref.compute_bounds(&button_ref) {
                        if bounds.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)) {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            on_close(index);
                            return;
                        }
                    }
                    match gesture.current_button() {
                        1 => {
                            if n_press == 2 {
                                gesture.set_state(gtk::EventSequenceState::Claimed);
                                on_rename(index);
                            } else {
                                on_select(index);
                            }
                        }
                        2 => {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            on_close(index);
                        }
                        3 => {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            show_tab_context_menu(
                                &button_ref,
                                x,
                                y,
                                index,
                                on_select.clone(),
                                on_rename.clone(),
                                on_close.clone(),
                            );
                        }
                        _ => {}
                    }
                });
                button.add_controller(click);
            }

            // DragSource on tab button: drag tabs to reorder them (skipping the close button on the right)
            {
                let drag_src = gtk::DragSource::new();
                drag_src.set_actions(gdk::DragAction::MOVE);
                drag_src.set_propagation_phase(gtk::PropagationPhase::Capture);
                let btn_for_prep = button.clone();
                let close_for_prep = close.clone();
                drag_src.connect_prepare(move |_src, x, y| {
                    if let Some(bounds) = close_for_prep.compute_bounds(&btn_for_prep) {
                        if bounds.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)) {
                            return None;
                        }
                    }
                    let payload = format!("tab:{index}");
                    Some(gdk::ContentProvider::for_value(&payload.to_value()))
                });
                let btn_c = button.clone();
                drag_src.connect_drag_begin(move |_, _| {
                    btn_c.add_css_class("dragging");
                });
                let btn_c2 = button.clone();
                drag_src.connect_drag_end(move |_, _, _| {
                    btn_c2.remove_css_class("dragging");
                });
                button.add_controller(drag_src);
            }

            // DropTarget on tab button: accept either another tab (reorder) or a pane (move pane to this tab)
            {
                let drop_target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
                let btn_c = button.clone();
                drop_target.connect_enter(move |_, _, _| {
                    btn_c.add_css_class("drop-target");
                    gdk::DragAction::MOVE
                });
                let btn_c2 = button.clone();
                drop_target.connect_leave(move |_| {
                    btn_c2.remove_css_class("drop-target");
                });
                let btn_c3 = button.clone();
                let on_reorder = on_reorder_tab.clone();
                let on_drop_pane = on_drop_pane_on_tab.clone();
                drop_target.connect_drop(move |_, val, _, _| {
                    btn_c3.remove_css_class("drop-target");
                    let Ok(payload) = val.get::<String>() else {
                        return false;
                    };
                    if let Some(tab_str) = payload.strip_prefix("tab:") {
                        if let Ok(from_idx) = tab_str.parse::<usize>() {
                            if from_idx != index {
                                on_reorder(from_idx, index);
                                return true;
                            }
                        }
                    } else if let Some(term_id) = payload.strip_prefix("pane:") {
                        if !term_id.is_empty() {
                            on_drop_pane(term_id.to_string(), Some(index));
                            return true;
                        }
                    }
                    false
                });
                button.add_controller(drop_target);
            }

            self.inner.append(&button);
        }
    }

    pub fn set_selected(&self, index: usize) {
        self.selected.set(index);
        // Update active CSS class in-place without destroying widgets mid-click/drag
        let mut child_opt = self.inner.first_child();
        let mut i = 0usize;
        while let Some(child) = child_opt {
            if i == index {
                child.add_css_class("active");
            } else {
                child.remove_css_class("active");
            }
            child_opt = child.next_sibling();
            i += 1;
        }
    }

    pub fn selected(&self) -> usize {
        self.selected.get()
    }
}

fn show_tab_context_menu(
    parent: &gtk::Box,
    x: f64,
    y: f64,
    index: usize,
    on_select: Rc<dyn Fn(usize)>,
    on_rename: Rc<dyn Fn(usize)>,
    on_close: Rc<dyn Fn(usize)>,
) {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
    menu.add_css_class("menu");
    menu.set_margin_top(6);
    menu.set_margin_bottom(6);
    menu.set_margin_start(6);
    menu.set_margin_end(6);

    let add_item = |label: &str, icon: &str, cb: Box<dyn Fn()>| {
        let btn = gtk::Button::new();
        btn.add_css_class("flat");
        btn.set_halign(gtk::Align::Fill);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&gtk::Image::from_icon_name(icon));
        let lbl = gtk::Label::new(Some(label));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        row.append(&lbl);
        btn.set_child(Some(&row));
        let pop = popover.clone();
        btn.connect_clicked(move |_| {
            pop.popdown();
            cb();
        });
        menu.append(&btn);
    };

    {
        let on_select = on_select.clone();
        add_item(
            "Switch to Tab",
            "go-jump-symbolic",
            Box::new(move || on_select(index)),
        );
    }
    {
        let on_rename = on_rename.clone();
        add_item(
            "Rename Tab…",
            "document-edit-symbolic",
            Box::new(move || on_rename(index)),
        );
    }
    {
        let on_close = on_close.clone();
        add_item(
            "Close Tab",
            "window-close-symbolic",
            Box::new(move || on_close(index)),
        );
    }

    popover.set_child(Some(&menu));
    popover.set_parent(parent);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| p.unparent());
    popover.popup();
}

/// Recursively construct nested `gtk::Paned` splits and terminal leaf widgets from a `PaneNode`.
fn build_node_widget(
    node: &PaneNode,
    terms: &[Rc<TerminalWidget>],
) -> Option<gtk::Widget> {
    match node {
        PaneNode::Leaf(id) => terms
            .iter()
            .find(|t| t.id() == *id)
            .map(|t| t.pane_box.clone().upcast::<gtk::Widget>()),
        PaneNode::Split {
            orientation,
            ratio,
            a,
            b,
        } => {
            let wa = build_node_widget(a, terms);
            let wb = build_node_widget(b, terms);
            match (wa, wb) {
                (Some(wa), Some(wb)) => {
                    let paned = gtk::Paned::builder()
                        .orientation(*orientation)
                        .wide_handle(false)
                        .hexpand(true)
                        .vexpand(true)
                        .resize_start_child(true)
                        .resize_end_child(true)
                        .shrink_start_child(false)
                        .shrink_end_child(false)
                        .start_child(&wa)
                        .end_child(&wb)
                        .build();
                    paned.add_css_class("grove-paned");
                    crate::panes::schedule_paned_ratio(&paned, ratio.get());
                    let ratio_cell = ratio.clone();
                    let orient = *orientation;
                    paned.connect_position_notify(move |p| {
                        let extent = match orient {
                            gtk::Orientation::Horizontal => p.width(),
                            _ => p.height(),
                        };
                        let pos = p.position();
                        if extent > 40 && pos > 10 && pos < extent - 10 {
                            let r = (pos as f64 / extent as f64).clamp(0.1, 0.9);
                            ratio_cell.set(r);
                        }
                    });
                    Some(paned.upcast::<gtk::Widget>())
                }
                (Some(wa), None) => Some(wa),
                (None, Some(wb)) => Some(wb),
                (None, None) => None,
            }
        }
    }
}

