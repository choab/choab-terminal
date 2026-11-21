//! A Chrome-style tab strip with 4 visual styles (`chrome`, `underline`,
//! `pill`, `segmented`), status dots, pane-count badges, middle-click close,
//! and right-click / double-click tab renaming.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;

/// One tab of state shared between a running layout and its strip.
pub struct Tab {
    #[allow(dead_code)]
    pub id: usize,
    pub title: RefCell<String>,
    pub fixed_title: RefCell<Option<String>>,
    pub tooltip: RefCell<String>,
    pub content: gtk::Box,
    pub terms: RefCell<Vec<Rc<crate::terminal::TerminalWidget>>>,
    pub focused: Cell<usize>,
}

impl Tab {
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
