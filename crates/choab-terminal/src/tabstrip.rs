//! A Chrome-style tab strip with 4 visual styles (`chrome`, `underline`,
//! `pill`, `segmented`), status dots, pane-count badges, middle-click close,
//! and right-click / double-click tab renaming.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;

/// One tab of state: `[Brain] | [Sub-Agents Scrollable Panel [sub-agent 1..N]]`.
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
    pub subagent_card_height: Rc<Cell<i32>>,
    pub terms: Rc<RefCell<Vec<Rc<crate::terminal::TerminalWidget>>>>,
    pub focused: Cell<usize>,
}

impl Tab {
    pub fn new(
        id: usize,
        initial_title: String,
        fixed_title: Option<String>,
        terms: Vec<Rc<crate::terminal::TerminalWidget>>,
        on_add_subagent: Rc<dyn Fn()>,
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

        let subagents_title_label = gtk::Label::new(Some("SUB-AGENTS (0)"));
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

        let density_btn = gtk::Button::with_label("↕ Size");
        density_btn.add_css_class("flat");
        density_btn.add_css_class("grove-wf-step");
        density_btn.set_tooltip_text(Some(
            "Cycle sub-agent terminal card height (Compact 210px · Normal 280px · Tall 440px)",
        ));
        subagents_header.append(&density_btn);

        let add_sub_btn = gtk::Button::with_label("＋ Sub-Agent");
        add_sub_btn.add_css_class("flat");
        add_sub_btn.add_css_class("grove-wf-step");
        add_sub_btn.set_tooltip_text(Some(
            "Spawn a new Sub-Agent terminal into this scrollable panel (Ctrl+Shift+D)",
        ));
        {
            let cb = on_add_subagent.clone();
            add_sub_btn.connect_clicked(move |_| cb());
        }
        subagents_header.append(&add_sub_btn);
        subagents_panel.append(&subagents_header);

        let subagents_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        subagents_box.add_css_class("grove-subagents-list");
        subagents_box.set_hexpand(true);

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
        let card_height_cell = Rc::new(Cell::new(280i32));
        {
            let terms_c = terms_rc.clone();
            let ch_c = card_height_cell.clone();
            density_btn.connect_clicked(move |btn| {
                let cur = ch_c.get();
                let (next, lbl) = if cur < 240 {
                    (280, "↕ Normal")
                } else if cur < 360 {
                    (440, "↕ Tall")
                } else {
                    (210, "↕ Compact")
                };
                ch_c.set(next);
                btn.set_label(lbl);
                for (i, term) in terms_c.borrow().iter().enumerate() {
                    if i > 0 {
                        term.set_subagent_role(true, next);
                    }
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
            subagent_card_height: card_height_cell,
            terms: terms_rc,
            focused: Cell::new(0),
        };
        tab.rearrange_panes();
        tab
    }

    /// Ensure `terms[0]` lives in `brain_slot` on the left and `terms[1..]` live
    /// vertically inside the scrollable `subagents_box` on the right.
    pub fn rearrange_panes(&self) {
        let terms = self.terms.borrow();
        // Detach all pane_boxes from their current parents first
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

        if let Some(brain) = terms.first() {
            brain.set_subagent_role(false, 0);
            self.brain_slot.append(&brain.pane_box);
        }

        let sub_count = terms.len().saturating_sub(1);
        if sub_count == 0 {
            if self.main_paned.end_child().is_some() {
                self.main_paned.set_end_child(None::<&gtk::Widget>);
            }
        } else {
            let first_open = self.main_paned.end_child().is_none();
            if first_open {
                self.main_paned.set_end_child(Some(&self.subagents_panel));
                crate::panes::schedule_paned_ratio(&self.main_paned, 0.44);
            }
            let h = self.subagent_card_height.get();
            for sub in terms.iter().skip(1) {
                sub.set_subagent_role(true, h);
                self.subagents_box.append(&sub.pane_box);
            }
        }
        drop(terms);
        self.refresh_subagents_header();
    }

    pub fn refresh_subagents_header(&self) {
        let terms = self.terms.borrow();
        let sub_count = terms.len().saturating_sub(1);
        self.subagents_title_label
            .set_text(&format!("SUB-AGENTS ({sub_count})"));
        while let Some(c) = self.subagents_chips.first_child() {
            self.subagents_chips.remove(&c);
        }
        let focused_idx = self.focused.get();
        for (idx, term) in terms.iter().enumerate().skip(1) {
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
            let card_idx = idx - 1;
            let card_h = self.subagent_card_height.get();
            btn.connect_clicked(move |_| {
                if term_c.collapsed.get() {
                    term_c.collapsed.set(false);
                    term_c.term_body.set_visible(true);
                    term_c.pane_box.set_height_request(term_c.card_height.get());
                }
                term_c.area.grab_focus();
                let vadj = scroller.vadjustment();
                let target_y = (card_idx as f64) * ((card_h + 8) as f64);
                vadj.set_value(target_y.clamp(0.0, (vadj.upper() - vadj.page_size()).max(0.0)));
            });
            self.subagents_chips.append(&btn);
        }
    }

    pub fn scroll_subagent_into_view(&self, term_idx: usize) {
        if term_idx == 0 {
            return;
        }
        let card_idx = term_idx - 1;
        let scroller = self.subagents_scroller.clone();
        let card_h = self.subagent_card_height.get();
        glib::idle_add_local_once(move || {
            let vadj = scroller.vadjustment();
            let card_top = (card_idx as f64) * ((card_h + 8) as f64);
            let card_bottom = card_top + (card_h as f64);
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

        let plus = gtk::Button::from_icon_name("tab-new-symbolic");
        plus.add_css_class("flat");
        plus.add_css_class("grove-tab-new");
        plus.set_valign(gtk::Align::Center);
        plus.set_tooltip_text(Some("New tab (Ctrl+Shift+T)"));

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
        };

        strip.set_style(style);
        strip.rebuild();
        strip
    }

    pub fn connect_callbacks(
        &self,
        on_select: Rc<dyn Fn(usize)>,
        on_close: Rc<dyn Fn(usize)>,
        on_new: Rc<dyn Fn()>,
        on_rename: Rc<dyn Fn(usize)>,
    ) {
        *self.on_select.borrow_mut() = on_select;
        *self.on_close.borrow_mut() = on_close;
        *self.on_rename.borrow_mut() = on_rename;
        self.plus.connect_clicked(move |_| on_new());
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
                    format!("{title_text}\nDouble-click or right-click to rename")
                } else {
                    format!("{title_text} — {tip}\nDouble-click or right-click to rename")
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

            let close = gtk::Button::from_icon_name("window-close-symbolic");
            close.add_css_class("flat");
            close.add_css_class("grove-tab-close");
            close.set_valign(gtk::Align::Center);
            close.set_tooltip_text(Some("Close tab"));
            {
                let on_close = on_close.clone();
                close.connect_clicked(move |_| on_close(index));
            }
            button.append(&close);

            {
                let on_select = on_select.clone();
                let on_close = on_close.clone();
                let on_rename = on_rename.clone();
                let button_ref = button.clone();
                let click = gtk::GestureClick::new();
                click.set_button(0);
                click.connect_pressed(move |gesture, n_press, x, y| {
                    // Claim the event sequence so Adw.HeaderBar's WindowHandle
                    // never hijacks a tab click as a window drag.
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    match gesture.current_button() {
                        1 => {
                            if n_press == 2 {
                                on_rename(index);
                            } else {
                                on_select(index);
                            }
                        }
                        2 => on_close(index),
                        3 => {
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

            self.inner.append(&button);
        }
    }

    pub fn set_selected(&self, index: usize) {
        self.selected.set(index);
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
