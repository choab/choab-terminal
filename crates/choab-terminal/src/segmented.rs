//! A small icon segmented switcher built from stock GTK widgets.
//!
//! libadwaita 1.8 added `AdwToggleGroup`/`AdwToggle`, which do not exist in the
//! libadwaita 1.5 shipped by Ubuntu 24.04. Choab Terminal only needs a linked
//! pair of icon toggles (sidebar page switcher, Visual/JSON editor switcher),
//! so this module assembles the same control from `GtkToggleButton`s.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;

/// One segment: stable name, icon name and tooltip.
#[derive(Clone)]
pub struct Segmented {
    root: gtk::Box,
    buttons: Rc<Vec<(String, gtk::ToggleButton)>>,
    muted: Rc<Cell<bool>>,
}

impl Segmented {
    pub fn new(items: &[(&str, &str, &str)]) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("linked");
        root.add_css_class("grove-segmented");
        root.set_valign(gtk::Align::Center);

        let mut buttons: Vec<(String, gtk::ToggleButton)> = Vec::new();
        for (name, icon, tooltip) in items {
            let button = gtk::ToggleButton::builder()
                .icon_name(*icon)
                .tooltip_text(*tooltip)
                .build();
            button.add_css_class("flat");
            if let Some((_, first)) = buttons.first() {
                button.set_group(Some(first));
            }
            root.append(&button);
            buttons.push(((*name).to_string(), button));
        }

        Self {
            root,
            buttons: Rc::new(buttons),
            muted: Rc::new(Cell::new(false)),
        }
    }

    /// The widget to pack into a header bar.
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Name of the currently active segment.
    pub fn active_name(&self) -> Option<String> {
        self.buttons
            .iter()
            .find(|(_, button)| button.is_active())
            .map(|(name, _)| name.clone())
    }

    /// Activate a segment by name. Does not emit `connect_changed` callbacks.
    pub fn set_active_name(&self, name: &str) {
        self.muted.set(true);
        for (segment, button) in self.buttons.iter() {
            button.set_active(segment == name);
        }
        self.muted.set(false);
    }

    /// Called with the segment name whenever the user picks a different one.
    pub fn connect_changed<F: Fn(&str) + 'static>(&self, f: F) {
        let f = Rc::new(f);
        for (name, button) in self.buttons.iter() {
            let name = name.clone();
            let muted = self.muted.clone();
            let f = f.clone();
            button.connect_toggled(move |button| {
                if button.is_active() && !muted.get() {
                    f(&name);
                }
            });
        }
    }
}
