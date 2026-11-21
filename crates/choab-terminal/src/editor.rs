//! The Layout Editor: both the Visual Layout Builder (`visual_editor.py`) and
//! the Raw JSON Editor (`editor.py`), kept in sync in one window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::pango;
use serde_json::{json, Value};

use choab_core::config::Config;
use choab_core::layouts;
use choab_core::themes;

const APPLY_MODES: &[(&str, &str)] = &[
    ("Ask when the layout is opened", "ask"),
    ("Run commands now", "run"),
    ("Type commands, don't run", "type"),
    ("Ignore commands", "skip"),
];

const CARD_MODES: &[(&str, &str)] = &[
    ("Ask when opened", "ask"),
    ("Run", "run"),
    ("Type only", "type"),
    ("Skip", "skip"),
];

pub fn show_layout_editor(
    parent: &impl IsA<gtk::Window>,
    config: Rc<RefCell<Config>>,
    initial_doc: Option<Value>,
    on_apply: Rc<dyn Fn(Value, String)>,
) {
    let doc = initial_doc
        .map(|d| layouts::normalise(&d))
        .unwrap_or_else(|| {
            layouts::normalise(&json!({
                "name": "new-layout",
                "commands": "ask",
                "tabs": [{
                    "title": "tab 1",
                    "layout": {"type": "terminal", "cwd": "~", "command": ""}
                }]
            }))
        });

    let doc_name = doc
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("layout")
        .to_string();

    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(format!("Layout — {doc_name}"))
        .default_width(1020)
        .default_height(700)
        .width_request(620)
        .height_request(420)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();

    let open_button = gtk::Button::from_icon_name("document-open-symbolic");
    open_button.set_tooltip_text(Some("Open a layout file"));
    header.pack_start(&open_button);

    let save_button = gtk::Button::with_label("Save As…");
    header.pack_end(&save_button);

    let help_button = gtk::MenuButton::builder()
        .icon_name("help-about-symbolic")
        .tooltip_text("Layout format")
        .build();
    let help_popover = gtk::Popover::new();
    let help_label = gtk::Label::new(Some(layouts::HELP));
    help_label.add_css_class("monospace");
    help_label.set_xalign(0.0);
    help_label.set_wrap(true);
    help_label.set_margin_top(12);
    help_label.set_margin_bottom(12);
    help_label.set_margin_start(12);
    help_label.set_margin_end(12);
    help_label.set_max_width_chars(64);
    help_popover.set_child(Some(&help_label));
    help_button.set_popover(Some(&help_popover));
    header.pack_end(&help_button);

    let format_button = gtk::Button::with_label("Format");
    header.pack_end(&format_button);

    let view_toggle = adw::ToggleGroup::new();
    view_toggle.add(
        adw::Toggle::builder()
            .name("visual")
            .icon_name("view-grid-symbolic")
            .tooltip("Build the layout visually")
            .build(),
    );
    view_toggle.add(
        adw::Toggle::builder()
            .name("json")
            .icon_name("text-x-generic-symbolic")
            .tooltip("Edit the JSON directly")
            .build(),
    );
    view_toggle.set_active_name(Some("visual"));
    header.set_title_widget(Some(&view_toggle));
    toolbar.add_top_bar(&header);

    let banner = adw::Banner::builder().title("").revealed(false).build();

    // JSON text view
    let buffer = gtk::TextBuffer::new(None);
    buffer.set_text(&layouts::pretty(&doc));
    {
        let b = banner.clone();
        buffer.connect_changed(move |_| b.set_revealed(false));
    }
    let text_view = gtk::TextView::with_buffer(&buffer);
    text_view.set_monospace(true);
    text_view.set_wrap_mode(gtk::WrapMode::None);
    text_view.set_indent(2);
    text_view.set_left_margin(10);
    text_view.set_right_margin(10);
    text_view.set_top_margin(8);
    text_view.set_bottom_margin(8);
    text_view.add_css_class("grove-layout-editor");
    text_view.add_css_class("monospace");

    let json_page = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&text_view)
        .build();

    // Visual builder page
    let visual_root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    visual_root.set_hexpand(true);
    visual_root.set_vexpand(true);

    let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
    side.set_width_request(190);
    side.set_hexpand(false);
    side.add_css_class("grove-layout-tabs");

    let tab_list = gtk::ListBox::new();
    tab_list.set_selection_mode(gtk::SelectionMode::Single);
    tab_list.add_css_class("navigation-sidebar");
    let tab_scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_width(false)
        .hexpand(false)
        .vexpand(true)
        .child(&tab_list)
        .build();
    side.append(&tab_scroller);

    let side_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    side_buttons.set_margin_top(6);
    side_buttons.set_margin_bottom(8);
    side_buttons.set_margin_start(8);
    side_buttons.set_margin_end(8);

    let add_tab_btn = gtk::Button::from_icon_name("list-add-symbolic");
    add_tab_btn.set_tooltip_text(Some("Add a tab"));
    add_tab_btn.add_css_class("flat");
    side_buttons.append(&add_tab_btn);

    let remove_tab_btn = gtk::Button::from_icon_name("user-trash-symbolic");
    remove_tab_btn.set_tooltip_text(Some("Remove this tab"));
    remove_tab_btn.add_css_class("flat");
    side_buttons.append(&remove_tab_btn);

    let side_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    side_spacer.set_hexpand(true);
    side_buttons.append(&side_spacer);

    let add_pane_btn = gtk::Button::with_label("Add Pane");
    add_pane_btn.add_css_class("pill");
    add_pane_btn.set_tooltip_text(Some("Add a pane next to the last one"));
    side_buttons.append(&add_pane_btn);

    side.append(&side_buttons);
    visual_root.append(&side);

    let canvas = gtk::Box::new(gtk::Orientation::Vertical, 8);
    canvas.set_margin_top(10);
    canvas.set_margin_bottom(10);
    canvas.set_margin_start(10);
    canvas.set_margin_end(10);
    let canvas_scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .child(&canvas)
        .build();
    visual_root.append(&canvas_scroller);

    let view_stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(120)
        .vexpand(true)
        .build();
    view_stack.add_named(&visual_root, Some("visual"));
    view_stack.add_named(&json_page, Some("json"));
    view_stack.set_visible_child_name("visual");

    let content_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content_col.append(&banner);
    content_col.append(&view_stack);
    toolbar.set_content(Some(&content_col));

    // Bottom bar
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bottom.set_margin_top(8);
    bottom.set_margin_bottom(8);
    bottom.set_margin_start(12);
    bottom.set_margin_end(12);

    let mode_labels: Vec<&str> = APPLY_MODES.iter().map(|(l, _)| *l).collect();
    let mode_combo = gtk::DropDown::from_strings(&mode_labels);
    mode_combo.set_tooltip_text(Some("What to do with the written commands"));
    bottom.append(&gtk::Label::new(Some("On apply:")));
    bottom.append(&mode_combo);

    let bottom_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bottom_spacer.set_hexpand(true);
    bottom.append(&bottom_spacer);

    let cancel_button = gtk::Button::with_label("Cancel");
    {
        let w = win.clone();
        cancel_button.connect_clicked(move |_| w.close());
    }
    bottom.append(&cancel_button);

    let apply_button = gtk::Button::with_label("Apply Layout");
    apply_button.add_css_class("suggested-action");
    bottom.append(&apply_button);

    toolbar.add_bottom_bar(&bottom);
    win.set_content(Some(&toolbar));

    let editor = Rc::new(EditorState {
        win: win.clone(),
        config,
        document: RefCell::new(doc),
        document_name: RefCell::new(doc_name),
        tab_index: Cell::new(0),
        refreshing: Cell::new(false),
        switching_view: Cell::new(false),
        banner,
        buffer,
        view_stack,
        view_toggle: view_toggle.clone(),
        tab_list: tab_list.clone(),
        canvas,
        mode_combo,
        on_apply,
    });

    // Wire tab list selection
    {
        let ed = editor.clone();
        tab_list.connect_row_selected(move |_lb, row| {
            if ed.refreshing.get() {
                return;
            }
            if let Some(row) = row {
                if let Ok(idx) = row.widget_name().parse::<usize>() {
                    ed.tab_index.set(idx);
                    ed.refresh_visual();
                }
            }
        });
    }

    // Wire add/remove tab and add pane
    {
        let ed = editor.clone();
        add_tab_btn.connect_clicked(move |_| ed.add_tab());
    }
    {
        let ed = editor.clone();
        remove_tab_btn.connect_clicked(move |_| ed.remove_tab());
    }
    {
        let ed = editor.clone();
        add_pane_btn.connect_clicked(move |_| ed.add_pane_to_tab());
    }

    // Wire view toggle (Visual <-> JSON)
    {
        let ed = editor.clone();
        view_toggle.connect_active_name_notify(move |group| {
            if ed.switching_view.get() {
                return;
            }
            let target = group
                .active_name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "visual".into());
            ed.switch_view(&target);
        });
    }

    // Wire Format, Open, Save As, Apply
    {
        let ed = editor.clone();
        format_button.connect_clicked(move |_| ed.format_text());
    }
    {
        let ed = editor.clone();
        open_button.connect_clicked(move |_| ed.open_file());
    }
    {
        let ed = editor.clone();
        save_button.connect_clicked(move |_| ed.save_file());
    }
    {
        let ed = editor.clone();
        apply_button.connect_clicked(move |_| ed.apply());
    }

    editor.refresh_visual();
    win.present();
}

struct EditorState {
    win: adw::Window,
    config: Rc<RefCell<Config>>,
    document: RefCell<Value>,
    document_name: RefCell<String>,
    tab_index: Cell<usize>,
    refreshing: Cell<bool>,
    switching_view: Cell<bool>,
    banner: adw::Banner,
    buffer: gtk::TextBuffer,
    view_stack: gtk::Stack,
    view_toggle: adw::ToggleGroup,
    tab_list: gtk::ListBox,
    canvas: gtk::Box,
    mode_combo: gtk::DropDown,
    on_apply: Rc<dyn Fn(Value, String)>,
}

impl EditorState {
    fn get_text(&self) -> String {
        let (start, end) = self.buffer.bounds();
        self.buffer.text(&start, &end, true).to_string()
    }

    fn set_text(&self, text: &str) {
        self.buffer.set_text(text);
    }

    fn show_error(&self, msg: &str) {
        self.banner.set_title(msg);
        self.banner.set_revealed(true);
    }

    fn sync_from_visual(&self) {
        let pretty = layouts::pretty(&self.document.borrow());
        self.set_text(&pretty);
    }

    fn current_document(&self) -> Option<Value> {
        if self.view_stack.visible_child_name().as_deref() == Some("visual") {
            let mut doc = self.document.borrow().clone();
            if doc
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
            {
                doc["name"] = Value::String(self.document_name.borrow().clone());
            }
            self.set_text(&layouts::pretty(&doc));
        }
        let parsed: Value = match serde_json::from_str(&self.get_text()) {
            Ok(v) => v,
            Err(exc) => {
                self.show_error(&format!("not valid JSON: {exc}"));
                return None;
            }
        };
        let problems = layouts::validate(&parsed);
        if !problems.is_empty() {
            self.show_error(&problems.join(" · "));
            return None;
        }
        let norm = layouts::normalise(&parsed);
        *self.document.borrow_mut() = norm.clone();
        self.banner.set_revealed(false);
        Some(norm)
    }

    fn switch_view(self: &Rc<Self>, name: &str) {
        if name == "json" {
            self.sync_from_visual();
            self.view_stack.set_visible_child_name("json");
            return;
        }
        match serde_json::from_str::<Value>(&self.get_text()) {
            Ok(raw) => {
                let problems = layouts::validate(&raw);
                if !problems.is_empty() {
                    self.show_error(&problems.join(" · "));
                    self.switching_view.set(true);
                    self.view_toggle.set_active_name(Some("json"));
                    self.switching_view.set(false);
                    return;
                }
                let norm = layouts::normalise(&raw);
                *self.document.borrow_mut() = norm;
                self.tab_index.set(0);
                self.refresh_visual();
                self.banner.set_revealed(false);
                self.view_stack.set_visible_child_name("visual");
            }
            Err(exc) => {
                self.show_error(&format!("fix the JSON before switching views: {exc}"));
                self.switching_view.set(true);
                self.view_toggle.set_active_name(Some("json"));
                self.switching_view.set(false);
            }
        }
    }

    fn format_text(&self) {
        if self.view_stack.visible_child_name().as_deref() == Some("visual") {
            self.sync_from_visual();
            return;
        }
        match serde_json::from_str::<Value>(&self.get_text()) {
            Ok(v) => {
                let doc = layouts::normalise(&v);
                self.set_text(&layouts::pretty(&doc));
                *self.document.borrow_mut() = doc;
                self.banner.set_revealed(false);
            }
            Err(exc) => self.show_error(&format!("not valid JSON: {exc}")),
        }
    }

    fn open_file(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open layout").build();
        let dir = layouts::default_dir();
        let _ = std::fs::create_dir_all(&dir);
        dialog.set_initial_folder(Some(&gio::File::for_path(&dir)));
        let ed = self.clone();
        dialog.open(Some(&self.win), None::<&gio::Cancellable>, move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            match layouts::read_file(&path) {
                Ok(doc) => {
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "layout".into());
                    *ed.document_name.borrow_mut() = name.clone();
                    ed.win.set_title(Some(&format!("Layout — {name}")));
                    *ed.document.borrow_mut() = doc.clone();
                    ed.set_text(&layouts::pretty(&doc));
                    ed.tab_index.set(0);
                    ed.refresh_visual();
                    ed.banner.set_revealed(false);
                }
                Err(err) => ed.show_error(&err.to_string()),
            }
        });
    }

    fn save_file(self: &Rc<Self>) {
        let Some(mut doc) = self.current_document() else {
            return;
        };
        let dialog = gtk::FileDialog::builder().title("Save layout as").build();
        let dir = layouts::default_dir();
        let _ = std::fs::create_dir_all(&dir);
        dialog.set_initial_folder(Some(&gio::File::for_path(&dir)));
        let initial_name = doc
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("layout")
            .replace(' ', "-");
        dialog.set_initial_name(Some(&format!("{initial_name}.json")));
        let ed = self.clone();
        dialog.save(Some(&self.win), None::<&gio::Cancellable>, move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "layout".into());
            doc["name"] = Value::String(stem.clone());
            match layouts::write_file(&path, &doc) {
                Ok(()) => {
                    *ed.document_name.borrow_mut() = stem;
                    *ed.document.borrow_mut() = doc.clone();
                    ed.set_text(&layouts::pretty(&doc));
                    ed.banner.set_revealed(false);
                }
                Err(err) => ed.show_error(&err.to_string()),
            }
        });
    }

    fn apply(&self) {
        let Some(doc) = self.current_document() else {
            return;
        };
        let idx = self.mode_combo.selected() as usize;
        let mode = APPLY_MODES
            .get(idx)
            .map(|(_, m)| *m)
            .unwrap_or("ask")
            .to_string();
        (self.on_apply)(doc, mode);
        self.win.close();
    }

    // -- visual builder --------------------------------------------------
    fn refresh_visual(self: &Rc<Self>) {
        self.refreshing.set(true);
        while let Some(child) = self.tab_list.first_child() {
            self.tab_list.remove(&child);
        }
        let tabs_len = self
            .document
            .borrow()
            .get("tabs")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);

        if tabs_len > 0 {
            let clamped = self.tab_index.get().min(tabs_len - 1);
            self.tab_index.set(clamped);
        } else {
            self.tab_index.set(0);
        }

        let mut selected_row = None;
        if let Some(tabs) = self.document.borrow().get("tabs").and_then(Value::as_array) {
            for (index, tab) in tabs.iter().enumerate() {
                let row = gtk::ListBoxRow::new();
                row.set_widget_name(&index.to_string());
                let title = tab
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("tab {}", index + 1));
                let label = gtk::Label::new(Some(&title));
                label.set_xalign(0.0);
                label.set_ellipsize(pango::EllipsizeMode::End);
                label.set_max_width_chars(16);
                label.set_margin_top(8);
                label.set_margin_bottom(8);
                label.set_margin_start(10);
                label.set_margin_end(10);
                row.set_child(Some(&label));
                self.tab_list.append(&row);
                if index == self.tab_index.get() {
                    selected_row = Some(row);
                }
            }
        }
        if let Some(row) = selected_row {
            self.tab_list.select_row(Some(&row));
        }
        self.refreshing.set(false);
        self.rebuild_canvas();
    }

    fn rebuild_canvas(self: &Rc<Self>) {
        while let Some(child) = self.canvas.first_child() {
            self.canvas.remove(&child);
        }
        let tab_idx = self.tab_index.get();
        let tab_opt = self
            .document
            .borrow()
            .get("tabs")
            .and_then(Value::as_array)
            .and_then(|a| a.get(tab_idx))
            .cloned();
        let Some(tab) = tab_opt else {
            let empty = gtk::Label::new(Some("No tabs yet — press ＋"));
            empty.add_css_class("dim-label");
            self.canvas.append(&empty);
            return;
        };

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header.append(&gtk::Label::new(Some("Tab title")));
        let title_entry = gtk::Entry::builder()
            .text(tab.get("title").and_then(Value::as_str).unwrap_or(""))
            .hexpand(true)
            .build();
        {
            let ed = self.clone();
            title_entry.connect_changed(move |entry| {
                let text = entry.text().to_string();
                if let Some(tabs) = ed
                    .document
                    .borrow_mut()
                    .get_mut("tabs")
                    .and_then(Value::as_array_mut)
                {
                    if let Some(t) = tabs.get_mut(tab_idx) {
                        t["title"] = Value::String(text);
                    }
                }
                ed.banner.set_revealed(false);
            });
        }
        header.append(&title_entry);
        self.canvas.append(&header);

        let root_node = tab.get("layout").cloned().unwrap_or_else(new_terminal_node);
        let widget = self.build_node_widget(tab_idx, Vec::new(), &root_node);
        self.canvas.append(&widget);
    }

    fn build_node_widget(
        self: &Rc<Self>,
        tab_index: usize,
        path: Vec<&'static str>,
        node: &Value,
    ) -> gtk::Widget {
        if node.get("type").and_then(Value::as_str) == Some("split") {
            return self.build_split_editor(tab_index, path, node);
        }
        let number = path.len() + 1;
        self.build_pane_card(tab_index, path, node, number)
    }

    fn build_split_editor(
        self: &Rc<Self>,
        tab_index: usize,
        path: Vec<&'static str>,
        node: &Value,
    ) -> gtk::Widget {
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 4);
        outer.add_css_class("grove-split-editor");

        let ratio = node
            .get("ratio")
            .and_then(Value::as_f64)
            .unwrap_or(0.5)
            .clamp(0.1, 0.9);
        let horizontal = node.get("orientation").and_then(Value::as_str).unwrap_or("h") == "h";

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let flip = gtk::Button::from_icon_name("object-rotate-right-symbolic");
        flip.set_tooltip_text(Some("Flip the split direction"));
        flip.add_css_class("flat");
        {
            let ed = self.clone();
            let p = path.clone();
            flip.connect_clicked(move |_| ed.flip_split(&p));
        }
        bar.append(&flip);

        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("Merge this split back into one pane"));
        close.add_css_class("flat");
        {
            let ed = self.clone();
            let p = path.clone();
            close.connect_clicked(move |_| ed.merge_split(&p));
        }
        bar.append(&close);

        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        bar.append(&spacer);

        let ratio_label = gtk::Label::new(Some(&format!("ratio {ratio:.2}")));
        ratio_label.add_css_class("dim-label");
        ratio_label.add_css_class("caption");
        bar.append(&ratio_label);
        outer.append(&bar);

        let paned = gtk::Paned::builder()
            .orientation(if horizontal {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            })
            .vexpand(true)
            .wide_handle(true)
            .build();

        let mut path_a = path.clone();
        path_a.push("a");
        let mut path_b = path.clone();
        path_b.push("b");

        let child_a = self.build_node_widget(
            tab_index,
            path_a,
            node.get("a").unwrap_or(&new_terminal_node()),
        );
        let child_b = self.build_node_widget(
            tab_index,
            path_b,
            node.get("b").unwrap_or(&new_terminal_node()),
        );
        paned.set_start_child(Some(&child_a));
        paned.set_end_child(Some(&child_b));
        outer.append(&paned);

        let placing = Rc::new(Cell::new(true));
        {
            let paned_c = paned.clone();
            let placing_c = placing.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
                let size = if horizontal {
                    paned_c.width()
                } else {
                    paned_c.height()
                };
                if size > 0 {
                    placing_c.set(true);
                    paned_c.set_position(((size as f64) * ratio).round() as i32);
                }
                placing_c.set(false);
            });
        }

        {
            let ed = self.clone();
            let p = path;
            let placing_c = placing;
            let ratio_lbl = ratio_label;
            paned.connect_position_notify(move |paned_w| {
                if placing_c.get() {
                    return;
                }
                let size = if horizontal {
                    paned_w.width()
                } else {
                    paned_w.height()
                };
                if size <= 0 {
                    return;
                }
                let val = ((paned_w.position() as f64) / (size as f64)).clamp(0.1, 0.9);
                let rounded = (val * 1000.0).round() / 1000.0;
                ratio_lbl.set_text(&format!("ratio {rounded:.2}"));
                ed.set_node_field(&p, "ratio", json!(rounded));
            });
        }

        outer.upcast()
    }

    fn build_pane_card(
        self: &Rc<Self>,
        _tab_index: usize,
        path: Vec<&'static str>,
        node: &Value,
        number: usize,
    ) -> gtk::Widget {
        let frame = gtk::Frame::new(None);
        frame.add_css_class("grove-pane-card");

        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 6);
        box_.set_margin_top(8);
        box_.set_margin_bottom(8);
        box_.set_margin_start(8);
        box_.set_margin_end(8);

        // Top row: title, mode dropdown, split right, split down, delete
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let title_entry = gtk::Entry::builder()
            .text(
                node.get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&format!("Terminal {number}")),
            )
            .width_chars(6)
            .max_width_chars(12)
            .hexpand(true)
            .build();
        title_entry.add_css_class("heading");
        {
            let ed = self.clone();
            let p = path.clone();
            title_entry.connect_changed(move |entry| {
                ed.set_node_field(&p, "title", Value::String(entry.text().to_string()));
            });
        }
        top.append(&title_entry);

        let mode_labels: Vec<&str> = CARD_MODES.iter().map(|(l, _)| *l).collect();
        let mode_drop = gtk::DropDown::from_strings(&mode_labels);
        let doc_commands = self
            .document
            .borrow()
            .get("commands")
            .and_then(Value::as_str)
            .unwrap_or("run")
            .to_string();
        let current_mode = node
            .get("mode")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or(doc_commands);
        let mode_idx = CARD_MODES
            .iter()
            .position(|(_, v)| *v == current_mode)
            .unwrap_or(0);
        mode_drop.set_selected(mode_idx as u32);
        mode_drop.set_tooltip_text(Some("What to do with this command on apply"));
        {
            let ed = self.clone();
            let p = path.clone();
            mode_drop.connect_selected_notify(move |drop| {
                let idx = drop.selected() as usize;
                if let Some((_, val)) = CARD_MODES.get(idx) {
                    ed.set_node_field(&p, "mode", Value::String((*val).to_string()));
                }
            });
        }
        top.append(&mode_drop);

        let split_right = gtk::Button::from_icon_name("object-flip-horizontal-symbolic");
        split_right.set_tooltip_text(Some("Split this pane side by side"));
        split_right.add_css_class("flat");
        {
            let ed = self.clone();
            let p = path.clone();
            split_right.connect_clicked(move |_| ed.split_node(&p, "h"));
        }
        top.append(&split_right);

        let split_down = gtk::Button::from_icon_name("object-flip-vertical-symbolic");
        split_down.set_tooltip_text(Some("Split this pane top / bottom"));
        split_down.add_css_class("flat");
        {
            let ed = self.clone();
            let p = path.clone();
            split_down.connect_clicked(move |_| ed.split_node(&p, "v"));
        }
        top.append(&split_down);

        let remove_btn = gtk::Button::from_icon_name("user-trash-symbolic");
        remove_btn.set_tooltip_text(Some("Remove this pane"));
        remove_btn.add_css_class("flat");
        {
            let ed = self.clone();
            let p = path.clone();
            remove_btn.connect_clicked(move |_| ed.remove_node(&p));
        }
        top.append(&remove_btn);
        box_.append(&top);

        // Meta row: ID + per-terminal Theme
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        meta.append(&gtk::Label::new(Some("ID")));
        let id_entry = gtk::Entry::builder()
            .text(node.get("id").and_then(Value::as_str).unwrap_or(""))
            .placeholder_text(format!("e.g. t{number}"))
            .width_chars(8)
            .max_width_chars(14)
            .tooltip_text("Alias tools/agents can address: grove --terminal <id>")
            .build();
        {
            let ed = self.clone();
            let p = path.clone();
            id_entry.connect_changed(move |entry| {
                ed.set_node_field(&p, "id", Value::String(entry.text().trim().to_string()));
            });
        }
        meta.append(&id_entry);

        let mut theme_labels = vec!["Inherit".to_string()];
        theme_labels.extend(themes::names());
        let mut theme_values = vec![String::new()];
        theme_values.extend(themes::order());
        let theme_label_refs: Vec<&str> = theme_labels.iter().map(String::as_str).collect();
        let theme_drop = gtk::DropDown::from_strings(&theme_label_refs);
        let cur_theme = node.get("theme").and_then(Value::as_str).unwrap_or("");
        let theme_pos = theme_values
            .iter()
            .position(|v| v == cur_theme)
            .unwrap_or(0);
        theme_drop.set_selected(theme_pos as u32);
        theme_drop.set_tooltip_text(Some("Theme for this terminal only"));
        {
            let ed = self.clone();
            let p = path.clone();
            theme_drop.connect_selected_notify(move |drop| {
                let idx = drop.selected() as usize;
                if let Some(val) = theme_values.get(idx) {
                    ed.set_node_field(&p, "theme", Value::String(val.clone()));
                }
            });
        }
        meta.append(&theme_drop);
        box_.append(&meta);

        // Folder row
        let folder = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        folder.append(&gtk::Label::new(Some("Folder")));
        let cwd_label = gtk::Label::new(Some(
            node.get("cwd").and_then(Value::as_str).unwrap_or("~"),
        ));
        cwd_label.set_xalign(0.0);
        cwd_label.set_hexpand(true);
        cwd_label.set_ellipsize(pango::EllipsizeMode::End);
        cwd_label.set_max_width_chars(16);
        cwd_label.add_css_class("dim-label");
        folder.append(&cwd_label);

        let choose_btn = gtk::Button::with_label("Choose…");
        {
            let ed = self.clone();
            let p = path.clone();
            choose_btn.connect_clicked(move |_| ed.choose_folder(&p));
        }
        folder.append(&choose_btn);
        box_.append(&folder);

        // Command row + snippets
        let cmd_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let cmd_entry = gtk::Entry::builder()
            .placeholder_text("command to put in this terminal")
            .text(node.get("command").and_then(Value::as_str).unwrap_or(""))
            .width_chars(8)
            .max_width_chars(28)
            .hexpand(true)
            .build();
        {
            let ed = self.clone();
            let p = path.clone();
            cmd_entry.connect_changed(move |entry| {
                ed.set_node_field(&p, "command", Value::String(entry.text().to_string()));
            });
        }
        cmd_row.append(&cmd_entry);

        let snippets_popover = self.build_snippets_popover(&cmd_entry);
        let snippets_btn = gtk::MenuButton::builder()
            .icon_name("view-list-symbolic")
            .tooltip_text("Insert a snippet")
            .popover(&snippets_popover)
            .build();
        cmd_row.append(&snippets_btn);

        let keep_btn = gtk::Button::from_icon_name("list-add-symbolic");
        keep_btn.set_tooltip_text(Some("Save this command as a snippet"));
        keep_btn.add_css_class("flat");
        {
            let ed = self.clone();
            let entry_c = cmd_entry.clone();
            keep_btn.connect_clicked(move |_| {
                let text = entry_c.text().trim().to_string();
                if !text.is_empty() {
                    ed.config.borrow_mut().add_snippet("", &text);
                    ed.refresh_visual();
                }
            });
        }
        cmd_row.append(&keep_btn);
        box_.append(&cmd_row);

        frame.set_child(Some(&box_));
        frame.upcast()
    }

    fn build_snippets_popover(&self, cmd_entry: &gtk::Entry) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
        inner.add_css_class("menu");
        inner.set_margin_top(6);
        inner.set_margin_bottom(6);
        inner.set_margin_start(6);
        inner.set_margin_end(6);

        let snippets = self
            .config
            .borrow()
            .data
            .get("snippets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if snippets.is_empty() {
            let label =
                gtk::Label::new(Some("No snippets yet — press ＋ on a command to add one"));
            label.add_css_class("dim-label");
            label.set_margin_top(10);
            label.set_margin_bottom(10);
            label.set_margin_start(12);
            label.set_margin_end(12);
            inner.append(&label);
        } else {
            for snippet in snippets {
                let name = snippet
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let cmd = snippet
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let button = gtk::Button::new();
                button.add_css_class("flat");
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                content.append(&gtk::Image::from_icon_name("utilities-terminal-symbolic"));
                let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let name_lbl =
                    gtk::Label::new(Some(if name.is_empty() { &cmd } else { &name }));
                name_lbl.set_xalign(0.0);
                let cmd_lbl = gtk::Label::new(Some(&cmd));
                cmd_lbl.set_xalign(0.0);
                cmd_lbl.add_css_class("dim-label");
                cmd_lbl.add_css_class("caption");
                col.append(&name_lbl);
                col.append(&cmd_lbl);
                content.append(&col);
                button.set_child(Some(&content));
                let entry_c = cmd_entry.clone();
                let pop = popover.clone();
                button.connect_clicked(move |_| {
                    entry_c.set_text(&cmd);
                    pop.popdown();
                });
                inner.append(&button);
            }
        }
        popover.set_child(Some(&inner));
        popover
    }

    // -- tree mutations --------------------------------------------------
    fn add_tab(self: &Rc<Self>) {
        {
            let mut doc = self.document.borrow_mut();
            if let Some(tabs) = doc.get_mut("tabs").and_then(Value::as_array_mut) {
                let next_num = tabs.len() + 1;
                tabs.push(json!({
                    "title": format!("tab {next_num}"),
                    "layout": new_terminal_node(),
                }));
                self.tab_index.set(tabs.len() - 1);
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn remove_tab(self: &Rc<Self>) {
        {
            let mut doc = self.document.borrow_mut();
            if let Some(tabs) = doc.get_mut("tabs").and_then(Value::as_array_mut) {
                if tabs.len() <= 1 {
                    return;
                }
                let idx = self.tab_index.get().min(tabs.len() - 1);
                tabs.remove(idx);
                self.tab_index.set(idx.saturating_sub(1));
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn add_pane_to_tab(self: &Rc<Self>) {
        let mut path = Vec::new();
        let orientation = {
            let doc = self.document.borrow();
            let tab_idx = self.tab_index.get();
            let mut node = doc
                .get("tabs")
                .and_then(Value::as_array)
                .and_then(|a| a.get(tab_idx))
                .and_then(|t| t.get("layout"));
            let root_orient = node
                .and_then(|n| n.get("orientation"))
                .and_then(Value::as_str)
                .unwrap_or("h")
                .to_string();
            while let Some(n) = node {
                if n.get("type").and_then(Value::as_str) == Some("split") {
                    path.push("b");
                    node = n.get("b");
                } else {
                    break;
                }
            }
            root_orient
        };
        self.split_node(&path, &orientation);
    }

    fn set_node_field(&self, path: &[&'static str], field: &str, value: Value) {
        let mut doc = self.document.borrow_mut();
        let tab_idx = self.tab_index.get();
        if let Some(node) = resolve_mut(&mut doc, tab_idx, path) {
            if let Some(obj) = node.as_object_mut() {
                if value.as_str().is_some_and(|s| s.is_empty())
                    && matches!(field, "title" | "mode" | "id" | "theme")
                {
                    obj.remove(field);
                } else {
                    obj.insert(field.to_string(), value);
                }
            }
        }
        self.banner.set_revealed(false);
    }

    fn split_node(self: &Rc<Self>, path: &[&'static str], orientation: &str) {
        {
            let mut doc = self.document.borrow_mut();
            let tab_idx = self.tab_index.get();
            if let Some(node) = resolve_mut(&mut doc, tab_idx, path) {
                let cwd = node
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or("~")
                    .to_string();
                let current = node.clone();
                *node = json!({
                    "type": "split",
                    "orientation": orientation,
                    "ratio": 0.5,
                    "a": current,
                    "b": {
                        "type": "terminal",
                        "cwd": cwd,
                        "command": ""
                    }
                });
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn remove_node(self: &Rc<Self>, path: &[&'static str]) {
        {
            let mut doc = self.document.borrow_mut();
            let tab_idx = self.tab_index.get();
            if path.is_empty() {
                if let Some(node) = resolve_mut(&mut doc, tab_idx, path) {
                    *node = new_terminal_node();
                }
            } else {
                let parent_path = &path[..path.len() - 1];
                let removed_side = path[path.len() - 1];
                let sibling_side = if removed_side == "a" { "b" } else { "a" };
                if let Some(parent) = resolve_mut(&mut doc, tab_idx, parent_path) {
                    if let Some(sibling) = parent.get(sibling_side).cloned() {
                        *parent = sibling;
                    }
                }
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn merge_split(self: &Rc<Self>, path: &[&'static str]) {
        {
            let mut doc = self.document.borrow_mut();
            let tab_idx = self.tab_index.get();
            if let Some(node) = resolve_mut(&mut doc, tab_idx, path) {
                if let Some(a) = node.get("a").cloned() {
                    *node = a;
                }
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn flip_split(self: &Rc<Self>, path: &[&'static str]) {
        {
            let mut doc = self.document.borrow_mut();
            let tab_idx = self.tab_index.get();
            if let Some(node) = resolve_mut(&mut doc, tab_idx, path) {
                let cur = node
                    .get("orientation")
                    .and_then(Value::as_str)
                    .unwrap_or("h");
                node["orientation"] = Value::String(if cur == "h" { "v" } else { "h" }.into());
            }
        }
        self.banner.set_revealed(false);
        self.refresh_visual();
    }

    fn choose_folder(self: &Rc<Self>, path: &[&'static str]) {
        let dialog = gtk::FileDialog::builder()
            .title("Choose terminal folder")
            .build();
        let ed = self.clone();
        let p = path.to_vec();
        dialog.select_folder(
            Some(&self.win),
            None::<&gio::Cancellable>,
            move |result| {
                let Ok(file) = result else { return };
                let Some(folder_path) = file.path() else {
                    return;
                };
                ed.set_node_field(
                    &p,
                    "cwd",
                    Value::String(folder_path.to_string_lossy().to_string()),
                );
                ed.refresh_visual();
            },
        );
    }
}

fn new_terminal_node() -> Value {
    json!({"type": "terminal", "cwd": "~", "command": ""})
}

fn resolve_mut<'a>(
    doc: &'a mut Value,
    tab_index: usize,
    path: &[&'static str],
) -> Option<&'a mut Value> {
    let mut node = doc
        .get_mut("tabs")?
        .as_array_mut()?
        .get_mut(tab_index)?
        .get_mut("layout")?;
    for step in path {
        if node.get("type").and_then(Value::as_str) != Some("split") {
            return None;
        }
        node = node.get_mut(*step)?;
    }
    Some(node)
}
