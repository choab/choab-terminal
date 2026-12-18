//! Sidebar pages: the folder browser (`FileBrowser`) and the running layouts /
//! saved layout files / workspaces list (`RunningLayoutList`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::pango;

use choab_core::config::Config;

const MAX_ENTRIES: usize = 4000;

pub struct FileBrowser {
    pub root: gtk::Box,
    config: Rc<RefCell<Config>>,
    path: RefCell<PathBuf>,
    history: RefCell<Vec<PathBuf>>,
    all_dirs: RefCell<Vec<(String, PathBuf)>>,
    filter_entry: gtk::Entry,
    open_here_btn: gtk::Button,
    open_here_label: gtk::Label,
    crumbs: gtk::Box,
    up_button: gtk::Button,
    list_box: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    empty_label: gtk::Label,
    pub show_hidden_check: gtk::CheckButton,
    on_terminal: Rc<dyn Fn(PathBuf)>,
    on_new_window: Rc<dyn Fn(PathBuf)>,
}

impl FileBrowser {
    pub fn new(
        config: Rc<RefCell<Config>>,
        start_dir: PathBuf,
        on_terminal: Rc<dyn Fn(PathBuf)>,
        on_new_window: Rc<dyn Fn(PathBuf)>,
    ) -> Rc<FileBrowser> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.add_css_class("grove-pathbar");

        let up_button = gtk::Button::from_icon_name("go-up-symbolic");
        up_button.add_css_class("flat");
        up_button.set_tooltip_text(Some("Parent folder (Alt+Up)"));
        bar.append(&up_button);

        let crumbs = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        crumbs.set_hexpand(true);
        let crumb_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .child(&crumbs)
            .build();
        bar.append(&crumb_scroller);

        let show_hidden_initial = config.borrow().get_bool("show-hidden");
        let show_hidden_check = gtk::CheckButton::with_label("Show hidden folders");
        show_hidden_check.set_margin_top(6);
        show_hidden_check.set_margin_bottom(6);
        show_hidden_check.set_margin_start(10);
        show_hidden_check.set_margin_end(10);
        show_hidden_check.set_active(show_hidden_initial);

        let menu_button = gtk::MenuButton::builder()
            .icon_name("choab-menu-symbolic")
            .tooltip_text("Folder options")
            .build();
        menu_button.add_css_class("flat");
        bar.append(&menu_button);
        root.append(&bar);

        // Quick "New terminal in current folder" button
        let open_here_btn = gtk::Button::new();
        open_here_btn.add_css_class("flat");
        open_here_btn.add_css_class("grove-open-here-btn");
        let open_here_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        open_here_box.append(&gtk::Image::from_icon_name("choab-terminal-symbolic"));
        let open_here_label = gtk::Label::new(Some("Terminal in current folder"));
        open_here_label.set_xalign(0.0);
        open_here_label.set_ellipsize(pango::EllipsizeMode::Middle);
        open_here_label.set_hexpand(true);
        open_here_box.append(&open_here_label);
        open_here_btn.set_child(Some(&open_here_box));
        root.append(&open_here_btn);

        // Quick filter entry
        let filter_entry = gtk::Entry::builder()
            .placeholder_text("Filter folders…")
            .secondary_icon_name("choab-search-symbolic")
            .build();
        filter_entry.add_css_class("grove-filter-entry");
        root.append(&filter_entry);

        let list_box = gtk::ListBox::new();
        list_box.add_css_class("grove-files");
        list_box.set_selection_mode(gtk::SelectionMode::Single);
        list_box.set_activate_on_single_click(true);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&list_box)
            .build();
        root.append(&scroller);

        let empty_label = gtk::Label::new(Some("Empty folder"));
        empty_label.add_css_class("dim-label");
        empty_label.add_css_class("grove-empty");
        empty_label.set_visible(false);
        root.append(&empty_label);

        let initial_path = if start_dir.is_dir() {
            start_dir
        } else {
            choab_core::config::home_dir()
        };

        let browser = Rc::new(FileBrowser {
            root,
            config,
            path: RefCell::new(initial_path.clone()),
            history: RefCell::new(Vec::new()),
            all_dirs: RefCell::new(Vec::new()),
            filter_entry: filter_entry.clone(),
            open_here_btn: open_here_btn.clone(),
            open_here_label,
            crumbs,
            up_button: up_button.clone(),
            list_box: list_box.clone(),
            scroller,
            empty_label,
            show_hidden_check: show_hidden_check.clone(),
            on_terminal,
            on_new_window,
        });

        // wire open_here_btn
        {
            let weak = Rc::downgrade(&browser);
            open_here_btn.connect_clicked(move |_| {
                if let Some(b) = weak.upgrade() {
                    (b.on_terminal)(b.current_folder());
                }
            });
        }

        // wire filter_entry
        {
            let weak = Rc::downgrade(&browser);
            filter_entry.connect_changed(move |_| {
                if let Some(b) = weak.upgrade() {
                    b.populate_rows();
                }
            });
        }

        // wire parent button
        {
            let weak = Rc::downgrade(&browser);
            up_button.connect_clicked(move |_| {
                if let Some(b) = weak.upgrade() {
                    b.go_up();
                }
            });
        }

        // wire folder options popover
        {
            let popover = gtk::Popover::new();
            let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
            menu.add_css_class("menu");
            menu.set_margin_top(6);
            menu.set_margin_bottom(6);
            menu.set_margin_start(6);
            menu.set_margin_end(6);

            let add_item = |label: &str, icon: &str, cb: Box<dyn Fn()>| {
                let button = gtk::Button::new();
                button.add_css_class("flat");
                button.set_halign(gtk::Align::Fill);
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                content.append(&gtk::Image::from_icon_name(icon));
                let lbl = gtk::Label::new(Some(label));
                lbl.set_xalign(0.0);
                lbl.set_hexpand(true);
                content.append(&lbl);
                button.set_child(Some(&content));
                let pop = popover.clone();
                button.connect_clicked(move |_| {
                    pop.popdown();
                    cb();
                });
                menu.append(&button);
            };

            {
                let weak = Rc::downgrade(&browser);
                add_item(
                    "New Terminal Here",
                    "utilities-terminal-symbolic",
                    Box::new(move || {
                        if let Some(b) = weak.upgrade() {
                            (b.on_terminal)(b.current_folder());
                        }
                    }),
                );
            }
            {
                let weak = Rc::downgrade(&browser);
                add_item(
                    "New Window Here",
                    "window-new-symbolic",
                    Box::new(move || {
                        if let Some(b) = weak.upgrade() {
                            (b.on_new_window)(b.current_folder());
                        }
                    }),
                );
            }
            {
                let weak = Rc::downgrade(&browser);
                add_item(
                    "Home",
                    "go-home-symbolic",
                    Box::new(move || {
                        if let Some(b) = weak.upgrade() {
                            b.go_home();
                        }
                    }),
                );
            }

            menu.append(&show_hidden_check);

            {
                let weak = Rc::downgrade(&browser);
                add_item(
                    "Open in File Manager",
                    "folder-open-symbolic",
                    Box::new(move || {
                        if let Some(b) = weak.upgrade() {
                            let uri = gio::File::for_path(b.current_folder()).uri();
                            let _ = gio::AppInfo::launch_default_for_uri(
                                &uri,
                                None::<&gio::AppLaunchContext>,
                            );
                        }
                    }),
                );
            }

            popover.set_child(Some(&menu));
            menu_button.set_popover(Some(&popover));
        }

        // wire show-hidden checkbutton
        {
            let weak = Rc::downgrade(&browser);
            show_hidden_check.connect_toggled(move |btn| {
                if let Some(b) = weak.upgrade() {
                    let active = btn.is_active();
                    if b.config.borrow().get_bool("show-hidden") != active {
                        b.config.borrow_mut().set("show-hidden", active.into());
                    }
                    let current = b.current_folder();
                    b.load(&current);
                }
            });
        }

        // wire row activation
        {
            let weak = Rc::downgrade(&browser);
            list_box.connect_row_activated(move |_lb, row| {
                let Some(b) = weak.upgrade() else { return };
                let path_str = row.widget_name();
                if !path_str.is_empty() {
                    let p = PathBuf::from(path_str.as_str());
                    if p.is_dir() {
                        b.load(&p);
                    }
                }
            });
        }

        browser.load(&initial_path);
        browser
    }

    pub fn current_folder(&self) -> PathBuf {
        self.path.borrow().clone()
    }

    pub fn go_up(self: &Rc<Self>) {
        let current = self.path.borrow().clone();
        if let Some(parent) = current.parent() {
            if parent != current {
                self.load(parent);
            }
        }
    }

    pub fn go_home(self: &Rc<Self>) {
        self.load(&choab_core::config::home_dir());
    }

    pub fn load(self: &Rc<Self>, target: &Path) {
        let resolved = if target.is_dir() {
            target.to_path_buf()
        } else {
            choab_core::config::home_dir()
        };

        {
            let prev = self.path.borrow().clone();
            if prev != resolved {
                let mut hist = self.history.borrow_mut();
                hist.push(prev);
                if hist.len() > 50 {
                    let drain = hist.len() - 50;
                    hist.drain(0..drain);
                }
            }
            *self.path.borrow_mut() = resolved.clone();
        }

        let folder_name = resolved
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/".to_string());
        self.open_here_label
            .set_text(&format!("New terminal in {folder_name}"));
        self.open_here_btn
            .set_tooltip_text(Some(&resolved.to_string_lossy()));

        if !self.filter_entry.text().is_empty() {
            self.filter_entry.set_text("");
        }

        self.rebuild_crumbs(&resolved);

        let show_hidden = self.config.borrow().get_bool("show-hidden");
        if self.show_hidden_check.is_active() != show_hidden {
            self.show_hidden_check.set_active(show_hidden);
        }

        let mut dirs: Vec<(String, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&resolved) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !show_hidden && name.starts_with('.') {
                    continue;
                }
                let entry_path = entry.path();
                if entry_path.is_dir() {
                    dirs.push((name, entry_path));
                    if dirs.len() >= MAX_ENTRIES {
                        break;
                    }
                }
            }
        }
        dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        *self.all_dirs.borrow_mut() = dirs;

        self.populate_rows();

        self.up_button
            .set_sensitive(resolved.parent().is_some_and(|p| p != resolved));
        self.root
            .set_tooltip_text(Some(&resolved.to_string_lossy()));
    }

    fn populate_rows(self: &Rc<Self>) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }
        let query = self.filter_entry.text().trim().to_lowercase();
        let all = self.all_dirs.borrow();
        let mut shown = 0usize;

        for (name, dir_path) in all.iter() {
            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                continue;
            }
            shown += 1;
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(&dir_path.to_string_lossy());
            row.set_tooltip_text(Some(&dir_path.to_string_lossy()));

            let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            box_.add_css_class("grove-file");

            let icon = gtk::Image::from_icon_name("choab-folder-symbolic");
            box_.append(&icon);

            let label = gtk::Label::new(Some(name));
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.set_hexpand(true);
            box_.append(&label);

            let term_btn = gtk::Button::from_icon_name("choab-terminal-symbolic");
            term_btn.add_css_class("flat");
            term_btn.add_css_class("grove-row-action");
            term_btn.set_valign(gtk::Align::Center);
            term_btn.set_tooltip_text(Some("New terminal in this folder"));
            {
                let on_term = self.on_terminal.clone();
                let target_dir = dir_path.clone();
                term_btn.connect_clicked(move |_| {
                    on_term(target_dir.clone());
                });
            }
            box_.append(&term_btn);

            {
                let right = gtk::GestureClick::new();
                right.set_button(3);
                let weak_browser = Rc::downgrade(self);
                let target_dir = dir_path.clone();
                let box_ref = box_.clone();
                right.connect_pressed(move |_g, _n, x, y| {
                    let Some(browser) = weak_browser.upgrade() else {
                        return;
                    };
                    let popover = gtk::Popover::new();
                    let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
                    menu.add_css_class("menu");
                    menu.set_margin_top(6);
                    menu.set_margin_bottom(6);
                    menu.set_margin_start(6);
                    menu.set_margin_end(6);

                    let add_action = |label: &str, icon_name: &str, cb: Box<dyn Fn()>| {
                        let btn = gtk::Button::new();
                        btn.add_css_class("flat");
                        btn.set_halign(gtk::Align::Fill);
                        let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                        content.append(&gtk::Image::from_icon_name(icon_name));
                        let lbl = gtk::Label::new(Some(label));
                        lbl.set_xalign(0.0);
                        lbl.set_hexpand(true);
                        content.append(&lbl);
                        btn.set_child(Some(&content));
                        let pop = popover.clone();
                        btn.connect_clicked(move |_| {
                            pop.popdown();
                            cb();
                        });
                        menu.append(&btn);
                    };

                    {
                        let on_term = browser.on_terminal.clone();
                        let p = target_dir.clone();
                        add_action(
                            "New Terminal Here",
                            "utilities-terminal-symbolic",
                            Box::new(move || on_term(p.clone())),
                        );
                    }
                    {
                        let on_win = browser.on_new_window.clone();
                        let p = target_dir.clone();
                        add_action(
                            "New Window Here",
                            "window-new-symbolic",
                            Box::new(move || on_win(p.clone())),
                        );
                    }
                    {
                        let b = browser.clone();
                        let p = target_dir.clone();
                        add_action(
                            "Go Into Folder",
                            "go-next-symbolic",
                            Box::new(move || b.load(&p)),
                        );
                    }

                    popover.set_child(Some(&menu));
                    popover.set_parent(&box_ref);
                    popover
                        .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    popover.connect_closed(|p| p.unparent());
                    popover.popup();
                });
                box_.add_controller(right);
            }

            row.set_child(Some(&box_));
            self.list_box.append(&row);
        }

        let is_empty = shown == 0;
        self.empty_label.set_visible(is_empty);
        self.scroller.set_visible(!is_empty);
    }

    fn rebuild_crumbs(self: &Rc<Self>, path: &Path) {
        while let Some(child) = self.crumbs.first_child() {
            self.crumbs.remove(&child);
        }
        let mut entries: Vec<(String, Option<PathBuf>)> = Vec::new();
        let mut acc = PathBuf::new();
        for component in path.components() {
            acc.push(component);
            let name = component.as_os_str().to_string_lossy().to_string();
            if name == "/" || name.is_empty() {
                continue;
            }
            entries.push((name, Some(acc.clone())));
        }
        if entries.is_empty() {
            entries.push(("/".to_string(), Some(PathBuf::from("/"))));
        }
        if entries.len() > 3 {
            let first = entries[0].clone();
            let tail = entries[entries.len() - 2..].to_vec();
            entries = vec![first, ("…".to_string(), None)];
            entries.extend(tail);
        }
        let total = entries.len();
        for (index, (part, target)) in entries.into_iter().enumerate() {
            match target {
                None => {
                    let ellipsis = gtk::Label::new(Some("…"));
                    ellipsis.add_css_class("dim-label");
                    self.crumbs.append(&ellipsis);
                }
                Some(target_path) => {
                    let button = gtk::Button::with_label(&part);
                    button.add_css_class("flat");
                    button.add_css_class("grove-crumb");
                    if index + 1 == total {
                        button.add_css_class("grove-crumb-current");
                    }
                    let weak = Rc::downgrade(self);
                    button.connect_clicked(move |_| {
                        if let Some(b) = weak.upgrade() {
                            b.load(&target_path);
                        }
                    });
                    self.crumbs.append(&button);
                }
            }
        }
    }
}

/// Build a compact one-line subtitle and a detailed multi-line breakdown for any layout document.
pub fn summarize_layout_document(doc: &serde_json::Value) -> (String, String) {
    fn collect_panes(node: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
        let Some(obj) = node.as_object() else { return };
        if obj.get("type").and_then(serde_json::Value::as_str) == Some("split") {
            if let Some(a) = obj.get("a") {
                collect_panes(a, out);
            }
            if let Some(b) = obj.get("b") {
                collect_panes(b, out);
            }
        } else {
            out.push(node.clone());
        }
    }

    let tabs = doc
        .get("tabs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tab_count = tabs.len();
    let mut total_panes = 0usize;
    let mut total_cmds = 0usize;
    let mut folder_names: Vec<String> = Vec::new();
    let mut details_lines: Vec<String> = Vec::new();

    for (t_idx, tab) in tabs.iter().enumerate() {
        let t_title = tab
            .get("title")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Tab {}", t_idx + 1));
        let brain_flag = match tab.get("brain").and_then(serde_json::Value::as_bool) {
            Some(true) => " [Brain + Sub-Agents]",
            Some(false) => " [Terminals Only]",
            None => "",
        };
        let tree = tab.get("layout").unwrap_or(tab);
        let mut panes = Vec::new();
        collect_panes(tree, &mut panes);
        total_panes += panes.len();
        details_lines.push(format!(
            "Tab {}: {} ({} pane{}){}",
            t_idx + 1,
            t_title,
            panes.len(),
            if panes.len() == 1 { "" } else { "s" },
            brain_flag
        ));

        for (p_idx, p) in panes.iter().enumerate() {
            let pid = p
                .get("id")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| format!("#{s}"))
                .unwrap_or_else(|| format!("pane {}", p_idx + 1));
            let cwd = p
                .get("cwd")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("~");
            let short_folder = Path::new(cwd)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| cwd.to_string());
            if !short_folder.is_empty()
                && short_folder != "~"
                && !folder_names.contains(&short_folder)
            {
                folder_names.push(short_folder);
            }
            let cmd = p
                .get("command")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let mode = p
                .get("mode")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("run");
            if !cmd.is_empty() {
                total_cmds += 1;
                details_lines.push(format!("  • {pid}  cwd: {cwd}  cmd: {cmd} ({mode})"));
            } else {
                details_lines.push(format!("  • {pid}  cwd: {cwd}  (shell)"));
            }
        }
    }

    let mut bits = vec![
        format!("{tab_count} tab{}", if tab_count == 1 { "" } else { "s" }),
        format!(
            "{total_panes} pane{}",
            if total_panes == 1 { "" } else { "s" }
        ),
    ];
    if total_cmds > 0 {
        bits.push(format!(
            "{total_cmds} cmd{}",
            if total_cmds == 1 { "" } else { "s" }
        ));
    }
    if !folder_names.is_empty() {
        let preview: Vec<String> = folder_names.into_iter().take(2).collect();
        bits.push(preview.join(", "));
    }
    (bits.join(" · "), details_lines.join("\n"))
}

/// Summary of one running layout for rendering in the sidebar.
#[derive(Clone, Debug)]
pub struct LayoutSummary {
    pub id: usize,
    pub name: String,
    pub subtitle: String,
    pub attention: bool,
    pub active: bool,
    pub document: serde_json::Value,
    pub path: Option<PathBuf>,
}

/// Summary of a remembered previous layout stored in `config.json`.
#[derive(Clone, Debug)]
pub struct RecentLayoutSummary {
    pub name: String,
    pub subtitle: String,
    pub document: serde_json::Value,
    pub path: Option<PathBuf>,
}

/// Summary of a saved workspace in `config.json`.
#[derive(Clone, Debug)]
pub struct WorkspaceSummary {
    pub name: String,
    pub subtitle: String,
    pub document: serde_json::Value,
}

/// Sidebar page showing running layouts + previous layouts + saved layout files + saved workspaces.
pub struct RunningLayoutList {
    pub root: gtk::Box,
    listbox: gtk::ListBox,
    recent_group: gtk::Box,
    recent_list: gtk::ListBox,
    files_group: gtk::Box,
    files_list: gtk::ListBox,
    workspaces_group: gtk::Box,
    workspaces_list: gtk::ListBox,
    updating: Cell<bool>,
    on_activate: Rc<dyn Fn(usize)>,
    on_close: Rc<dyn Fn(usize)>,
    on_edit: Rc<dyn Fn(usize)>,
    on_save: Rc<dyn Fn(usize)>,
    on_open_recent: Rc<dyn Fn(RecentLayoutSummary)>,
    on_remove_recent: Rc<dyn Fn(String)>,
    on_open_file: Rc<dyn Fn(PathBuf)>,
    on_edit_file: Rc<dyn Fn(PathBuf)>,
    on_delete_file: Rc<dyn Fn(PathBuf)>,
    on_reveal_folder: Rc<dyn Fn(PathBuf)>,
    on_open_folder_external: Rc<dyn Fn(PathBuf)>,
    on_open_workspace: Rc<dyn Fn(String)>,
    on_delete_workspace: Rc<dyn Fn(String)>,
    on_info_doc: Rc<dyn Fn(String, Option<PathBuf>, serde_json::Value, Option<usize>)>,
}

impl RunningLayoutList {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        on_activate: Rc<dyn Fn(usize)>,
        on_close: Rc<dyn Fn(usize)>,
        on_edit: Rc<dyn Fn(usize)>,
        on_save: Rc<dyn Fn(usize)>,
        on_new_layout: Rc<dyn Fn()>,
        on_build_layout: Rc<dyn Fn()>,
        on_open_layout: Rc<dyn Fn()>,
        on_open_recent: Rc<dyn Fn(RecentLayoutSummary)>,
        on_remove_recent: Rc<dyn Fn(String)>,
        on_clear_recent: Rc<dyn Fn()>,
        on_open_file: Rc<dyn Fn(PathBuf)>,
        on_edit_file: Rc<dyn Fn(PathBuf)>,
        on_delete_file: Rc<dyn Fn(PathBuf)>,
        on_reveal_folder: Rc<dyn Fn(PathBuf)>,
        on_open_folder_external: Rc<dyn Fn(PathBuf)>,
        on_open_workspace: Rc<dyn Fn(String)>,
        on_delete_workspace: Rc<dyn Fn(String)>,
        on_info_doc: Rc<dyn Fn(String, Option<PathBuf>, serde_json::Value, Option<usize>)>,
    ) -> Rc<RunningLayoutList> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let running_heading = gtk::Label::new(Some("RUNNING LAYOUTS"));
        running_heading.add_css_class("grove-section-header");
        running_heading.set_xalign(0.0);

        let listbox = gtk::ListBox::new();
        listbox.add_css_class("boxed-list");
        listbox.add_css_class("grove-layouts");
        listbox.set_selection_mode(gtk::SelectionMode::Single);
        listbox.set_margin_top(2);
        listbox.set_margin_bottom(6);
        listbox.set_margin_start(6);
        listbox.set_margin_end(6);

        // Previous / Recent layouts section (remembered in config.json)
        let recent_group = gtk::Box::new(gtk::Orientation::Vertical, 4);
        recent_group.set_margin_top(6);
        recent_group.set_margin_bottom(6);
        recent_group.set_margin_start(6);
        recent_group.set_margin_end(6);
        recent_group.set_visible(false);

        let recent_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let recent_heading = gtk::Label::new(Some("PREVIOUS LAYOUTS"));
        recent_heading.add_css_class("grove-section-header");
        recent_heading.set_xalign(0.0);
        recent_heading.set_hexpand(true);
        recent_hdr.append(&recent_heading);

        let clear_recent_btn = gtk::Button::from_icon_name("edit-clear-all-symbolic");
        clear_recent_btn.add_css_class("flat");
        clear_recent_btn.set_valign(gtk::Align::Center);
        clear_recent_btn.set_tooltip_text(Some("Clear all previous layouts from history"));
        clear_recent_btn.connect_clicked(move |_| on_clear_recent());
        recent_hdr.append(&clear_recent_btn);
        recent_group.append(&recent_hdr);

        let recent_list = gtk::ListBox::new();
        recent_list.add_css_class("boxed-list");
        recent_list.add_css_class("grove-workspaces");
        recent_list.set_selection_mode(gtk::SelectionMode::None);
        recent_group.append(&recent_list);

        // Saved layout files section (~/.config/choab-terminal/layouts/*.json)
        let files_group = gtk::Box::new(gtk::Orientation::Vertical, 4);
        files_group.set_margin_top(6);
        files_group.set_margin_bottom(6);
        files_group.set_margin_start(6);
        files_group.set_margin_end(6);

        let layouts_dir = choab_core::layouts::default_dir();
        let files_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let files_heading = gtk::Label::new(Some("SAVED LAYOUT FILES"));
        files_heading.add_css_class("grove-section-header");
        files_heading.set_xalign(0.0);
        files_heading.set_hexpand(true);
        files_hdr.append(&files_heading);

        let browse_layouts_btn = gtk::Button::from_icon_name("choab-folder-symbolic");
        browse_layouts_btn.add_css_class("flat");
        browse_layouts_btn.set_valign(gtk::Align::Center);
        browse_layouts_btn.set_tooltip_text(Some(&format!(
            "Browse saved layouts folder in Files sidebar ({})",
            layouts_dir.display()
        )));
        {
            let cb = on_reveal_folder.clone();
            let dir = layouts_dir.clone();
            browse_layouts_btn.connect_clicked(move |_| cb(dir.clone()));
        }
        files_hdr.append(&browse_layouts_btn);

        let open_layouts_dir_btn = gtk::Button::from_icon_name("folder-open-symbolic");
        open_layouts_dir_btn.add_css_class("flat");
        open_layouts_dir_btn.set_valign(gtk::Align::Center);
        open_layouts_dir_btn.set_tooltip_text(Some(&format!(
            "Open saved layouts folder in system file manager ({})",
            layouts_dir.display()
        )));
        {
            let cb = on_open_folder_external.clone();
            let dir = layouts_dir.clone();
            open_layouts_dir_btn.connect_clicked(move |_| cb(dir.clone()));
        }
        files_hdr.append(&open_layouts_dir_btn);
        files_group.append(&files_hdr);

        let dir_pretty = crate::terminal::pretty_path(&layouts_dir);
        let files_dir_lbl = gtk::Label::new(Some(&dir_pretty));
        files_dir_lbl.set_xalign(0.0);
        files_dir_lbl.set_margin_start(4);
        files_dir_lbl.set_margin_end(4);
        files_dir_lbl.set_selectable(true);
        files_dir_lbl.set_ellipsize(pango::EllipsizeMode::Start);
        files_dir_lbl.add_css_class("dim-label");
        files_dir_lbl.add_css_class("caption");
        files_dir_lbl.add_css_class("monospace");
        files_dir_lbl.set_tooltip_text(Some(&layouts_dir.display().to_string()));
        files_group.append(&files_dir_lbl);

        let files_list = gtk::ListBox::new();
        files_list.add_css_class("boxed-list");
        files_list.add_css_class("grove-workspaces");
        files_list.set_selection_mode(gtk::SelectionMode::None);
        files_group.append(&files_list);

        // Saved workspaces section
        let workspaces_group = gtk::Box::new(gtk::Orientation::Vertical, 4);
        workspaces_group.set_margin_top(6);
        workspaces_group.set_margin_bottom(6);
        workspaces_group.set_margin_start(6);
        workspaces_group.set_margin_end(6);
        workspaces_group.set_visible(false);

        let ws_heading = gtk::Label::new(Some("SAVED WORKSPACES"));
        ws_heading.add_css_class("grove-section-header");
        ws_heading.set_xalign(0.0);
        workspaces_group.append(&ws_heading);

        let workspaces_list = gtk::ListBox::new();
        workspaces_list.add_css_class("boxed-list");
        workspaces_list.add_css_class("grove-workspaces");
        workspaces_list.set_selection_mode(gtk::SelectionMode::None);
        workspaces_group.append(&workspaces_list);

        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        holder.append(&running_heading);
        holder.append(&listbox);
        holder.append(&recent_group);
        holder.append(&files_group);
        holder.append(&workspaces_group);

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .child(&holder)
            .build();
        root.append(&scroll);

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.set_margin_top(6);
        footer.set_margin_bottom(10);
        footer.set_margin_start(6);
        footer.set_margin_end(6);

        let new_button = gtk::Button::from_icon_name("list-add-symbolic");
        new_button.set_tooltip_text(Some("New empty layout (Ctrl+Shift+L)"));
        new_button.add_css_class("flat");
        new_button.connect_clicked(move |_| on_new_layout());
        footer.append(&new_button);

        let build_button = gtk::Button::from_icon_name("document-edit-symbolic");
        build_button.set_tooltip_text(Some("Open Visual Layout Builder"));
        build_button.add_css_class("flat");
        build_button.connect_clicked(move |_| on_build_layout());
        footer.append(&build_button);

        let open_button = gtk::Button::new();
        open_button.add_css_class("pill");
        open_button.set_hexpand(true);
        open_button.set_tooltip_text(Some("Load a layout JSON file from disk"));
        let open_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        open_box.set_halign(gtk::Align::Center);
        open_box.append(&gtk::Image::from_icon_name("folder-open-symbolic"));
        let label = gtk::Label::new(Some("Open…"));
        label.set_ellipsize(pango::EllipsizeMode::End);
        open_box.append(&label);
        open_button.set_child(Some(&open_box));
        open_button.connect_clicked(move |_| on_open_layout());
        footer.append(&open_button);
        root.append(&footer);

        let list = Rc::new(RunningLayoutList {
            root,
            listbox: listbox.clone(),
            recent_group,
            recent_list,
            files_group,
            files_list,
            workspaces_group,
            workspaces_list,
            updating: Cell::new(false),
            on_activate,
            on_close,
            on_edit,
            on_save,
            on_open_recent,
            on_remove_recent,
            on_open_file,
            on_edit_file,
            on_delete_file,
            on_reveal_folder,
            on_open_folder_external,
            on_open_workspace,
            on_delete_workspace,
            on_info_doc,
        });

        {
            let weak = Rc::downgrade(&list);
            listbox.connect_row_selected(move |_lb, row| {
                let Some(list) = weak.upgrade() else { return };
                if list.updating.get() {
                    return;
                }
                let Some(row) = row else { return };
                if let Ok(layout_id) = row.widget_name().parse::<usize>() {
                    (list.on_activate)(layout_id);
                }
            });
        }

        list
    }

    pub fn refresh(
        &self,
        summaries: &[LayoutSummary],
        recent: &[RecentLayoutSummary],
        workspaces: &[WorkspaceSummary],
    ) {
        self.updating.set(true);
        while let Some(child) = self.listbox.first_child() {
            self.listbox.remove(&child);
        }

        if summaries.is_empty() {
            let empty =
                gtk::Label::new(Some("No running layout.\nLoad a layout file or press ＋."));
            empty.add_css_class("dim-label");
            empty.set_margin_top(24);
            empty.set_margin_bottom(24);
            empty.set_justify(gtk::Justification::Center);
            let placeholder = gtk::ListBoxRow::new();
            placeholder.set_selectable(false);
            placeholder.set_activatable(false);
            placeholder.set_child(Some(&empty));
            self.listbox.append(&placeholder);
        } else {
            let mut active_row = None;
            for item in summaries {
                let row = self.build_layout_row(item);
                self.listbox.append(&row);
                if item.active {
                    active_row = Some(row);
                }
            }
            if let Some(row) = active_row {
                self.listbox.select_row(Some(&row));
            }
        }

        // Previous / Recent layouts remembered in config.json
        while let Some(child) = self.recent_list.first_child() {
            self.recent_list.remove(&child);
        }
        if recent.is_empty() {
            self.recent_group.set_visible(false);
        } else {
            self.recent_group.set_visible(true);
            for item in recent {
                let (_short_sub, details) = summarize_layout_document(&item.document);
                let row = gtk::ListBoxRow::new();
                row.set_selectable(false);
                row.set_tooltip_text(Some(&format!(
                    "{} — {}\n\n{}",
                    item.name, item.subtitle, details
                )));

                let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                box_.set_margin_top(5);
                box_.set_margin_bottom(5);
                box_.set_margin_start(8);
                box_.set_margin_end(4);

                let icon = gtk::Image::from_icon_name("document-open-recent-symbolic");
                icon.set_valign(gtk::Align::Center);
                box_.append(&icon);

                let text_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
                text_col.set_hexpand(true);
                let lbl = gtk::Label::new(Some(&item.name));
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&lbl);
                let sub = gtk::Label::new(Some(&item.subtitle));
                sub.set_xalign(0.0);
                sub.add_css_class("dim-label");
                sub.add_css_class("caption");
                sub.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&sub);
                box_.append(&text_col);

                let info_btn = gtk::Button::from_icon_name("dialog-information-symbolic");
                info_btn.add_css_class("flat");
                info_btn.add_css_class("grove-row-action");
                info_btn.set_valign(gtk::Align::Center);
                info_btn.set_tooltip_text(Some("View layout tabs, panes, folders & commands"));
                {
                    let cb = self.on_info_doc.clone();
                    let it = item.clone();
                    info_btn.connect_clicked(move |_| {
                        cb(it.name.clone(), it.path.clone(), it.document.clone(), None);
                    });
                }
                box_.append(&info_btn);

                let open_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
                open_btn.add_css_class("flat");
                open_btn.add_css_class("grove-row-action");
                open_btn.set_valign(gtk::Align::Center);
                open_btn.set_tooltip_text(Some("Reopen this previous layout"));
                {
                    let cb = self.on_open_recent.clone();
                    let it = item.clone();
                    open_btn.connect_clicked(move |_| cb(it.clone()));
                }
                box_.append(&open_btn);

                let del_btn = gtk::Button::from_icon_name("window-close-symbolic");
                del_btn.add_css_class("flat");
                del_btn.add_css_class("grove-row-action");
                del_btn.set_valign(gtk::Align::Center);
                del_btn.set_tooltip_text(Some("Remove from previous layouts"));
                {
                    let cb = self.on_remove_recent.clone();
                    let n = item.name.clone();
                    del_btn.connect_clicked(move |_| cb(n.clone()));
                }
                box_.append(&del_btn);

                row.set_child(Some(&box_));
                self.recent_list.append(&row);
            }
        }

        // Saved layout files from ~/.config/choab-terminal/layouts/
        while let Some(child) = self.files_list.first_child() {
            self.files_list.remove(&child);
        }
        let saved_files = choab_core::layouts::list_layouts();
        self.files_group.set_visible(true);
        if saved_files.is_empty() {
            let empty = gtk::Label::new(Some("No saved layout files yet."));
            empty.add_css_class("dim-label");
            empty.add_css_class("caption");
            empty.set_margin_top(10);
            empty.set_margin_bottom(10);
            empty.set_margin_start(8);
            empty.set_xalign(0.0);
            let placeholder = gtk::ListBoxRow::new();
            placeholder.set_selectable(false);
            placeholder.set_activatable(false);
            placeholder.set_child(Some(&empty));
            self.files_list.append(&placeholder);
        } else {
            for path in saved_files {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "layout".into());
                let parsed_doc = choab_core::layouts::read_file(&path).ok();
                let (sub_text, details_text) = parsed_doc
                    .as_ref()
                    .map(summarize_layout_document)
                    .unwrap_or_else(|| ("layout file".into(), path.to_string_lossy().to_string()));
                let running_id = summaries
                    .iter()
                    .find(|s| {
                        s.path.as_deref() == Some(path.as_path())
                            || s.name.eq_ignore_ascii_case(&name)
                    })
                    .map(|s| s.id);

                let row = gtk::ListBoxRow::new();
                row.set_selectable(false);
                row.set_tooltip_text(Some(&format!(
                    "{}\nFile: {}\n{}\n\n{}",
                    name,
                    path.display(),
                    sub_text,
                    details_text
                )));

                let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                box_.set_margin_top(5);
                box_.set_margin_bottom(5);
                box_.set_margin_start(8);
                box_.set_margin_end(4);

                let icon = gtk::Image::from_icon_name("view-grid-symbolic");
                icon.set_valign(gtk::Align::Center);
                box_.append(&icon);

                let text_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
                text_col.set_hexpand(true);
                let title_str = if running_id.is_some() {
                    format!("{name} · running")
                } else {
                    name.clone()
                };
                let lbl = gtk::Label::new(Some(&title_str));
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&lbl);
                let sub = gtk::Label::new(Some(&sub_text));
                sub.set_xalign(0.0);
                sub.add_css_class("dim-label");
                sub.add_css_class("caption");
                sub.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&sub);
                box_.append(&text_col);

                if let Some(doc) = parsed_doc.clone() {
                    let info_btn = gtk::Button::from_icon_name("dialog-information-symbolic");
                    info_btn.add_css_class("flat");
                    info_btn.add_css_class("grove-row-action");
                    info_btn.set_valign(gtk::Align::Center);
                    info_btn.set_tooltip_text(Some("View saved layout info, file path, tabs & panes"));
                    let cb = self.on_info_doc.clone();
                    let n = name.clone();
                    let p = path.clone();
                    info_btn.connect_clicked(move |_| {
                        cb(n.clone(), Some(p.clone()), doc.clone(), running_id);
                    });
                    box_.append(&info_btn);
                }

                let open_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
                open_btn.add_css_class("flat");
                open_btn.add_css_class("grove-row-action");
                open_btn.set_valign(gtk::Align::Center);
                open_btn.set_tooltip_text(Some("Open / Launch this saved layout"));
                {
                    let cb = self.on_open_file.clone();
                    let p = path.clone();
                    open_btn.connect_clicked(move |_| cb(p.clone()));
                }
                box_.append(&open_btn);

                let edit_btn = gtk::Button::from_icon_name("document-edit-symbolic");
                edit_btn.add_css_class("flat");
                edit_btn.add_css_class("grove-row-action");
                edit_btn.set_valign(gtk::Align::Center);
                edit_btn.set_tooltip_text(Some("Edit in Visual Layout Builder"));
                {
                    let cb = self.on_edit_file.clone();
                    let p = path.clone();
                    edit_btn.connect_clicked(move |_| cb(p.clone()));
                }
                box_.append(&edit_btn);

                let del_btn = gtk::Button::from_icon_name("user-trash-symbolic");
                del_btn.add_css_class("flat");
                del_btn.add_css_class("grove-row-action");
                del_btn.set_valign(gtk::Align::Center);
                del_btn.set_tooltip_text(Some(&format!("Delete file {}", path.display())));
                {
                    let cb = self.on_delete_file.clone();
                    let p = path.clone();
                    del_btn.connect_clicked(move |_| cb(p.clone()));
                }
                box_.append(&del_btn);

                if let Some(rid) = running_id {
                    let close_btn = gtk::Button::from_icon_name("window-close-symbolic");
                    close_btn.add_css_class("flat");
                    close_btn.add_css_class("grove-row-action");
                    close_btn.set_valign(gtk::Align::Center);
                    close_btn.set_tooltip_text(Some("Close the running instance of this layout"));
                    let cb = self.on_close.clone();
                    close_btn.connect_clicked(move |_| cb(rid));
                    box_.append(&close_btn);
                }

                // Right-click menu for full control over saved layout files
                let click = gtk::GestureClick::builder().button(3).build();
                {
                    let row_weak = row.downgrade();
                    let p_for_menu = path.clone();
                    let on_open = self.on_open_file.clone();
                    let on_edit = self.on_edit_file.clone();
                    let on_del = self.on_delete_file.clone();
                    let on_reveal = self.on_reveal_folder.clone();
                    let on_ext = self.on_open_folder_external.clone();
                    click.connect_pressed(move |_, _, x, y| {
                        let Some(row) = row_weak.upgrade() else { return };
                        let pop = gtk::Popover::new();
                        pop.set_parent(&row);
                        pop.set_has_arrow(false);
                        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
                        menu.set_margin_top(4);
                        menu.set_margin_bottom(4);
                        menu.set_margin_start(4);
                        menu.set_margin_end(4);

                        let add_menu_item =
                            |label: &str, icon_name: &str, cb: Box<dyn Fn()>| {
                                let btn = gtk::Button::new();
                                btn.add_css_class("flat");
                                let c = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                c.append(&gtk::Image::from_icon_name(icon_name));
                                let l = gtk::Label::new(Some(label));
                                l.set_xalign(0.0);
                                c.append(&l);
                                btn.set_child(Some(&c));
                                let pop_c = pop.clone();
                                btn.connect_clicked(move |_| {
                                    pop_c.popdown();
                                    cb();
                                });
                                menu.append(&btn);
                            };

                        {
                            let cb = on_open.clone();
                            let p = p_for_menu.clone();
                            add_menu_item(
                                "Open / Launch Layout",
                                "media-playback-start-symbolic",
                                Box::new(move || cb(p.clone())),
                            );
                        }
                        {
                            let cb = on_edit.clone();
                            let p = p_for_menu.clone();
                            add_menu_item(
                                "Edit in Visual Builder",
                                "document-edit-symbolic",
                                Box::new(move || cb(p.clone())),
                            );
                        }
                        menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                        {
                            let cb = on_reveal.clone();
                            let dir = p_for_menu
                                .parent()
                                .map(Path::to_path_buf)
                                .unwrap_or_else(choab_core::layouts::default_dir);
                            add_menu_item(
                                "Browse Folder in Sidebar",
                                "folder-symbolic",
                                Box::new(move || cb(dir.clone())),
                            );
                        }
                        {
                            let cb = on_ext.clone();
                            let dir = p_for_menu
                                .parent()
                                .map(Path::to_path_buf)
                                .unwrap_or_else(choab_core::layouts::default_dir);
                            add_menu_item(
                                "Open Folder in File Manager",
                                "folder-open-symbolic",
                                Box::new(move || cb(dir.clone())),
                            );
                        }
                        {
                            let full_str = p_for_menu.display().to_string();
                            add_menu_item(
                                "Copy Full File Path",
                                "edit-copy-symbolic",
                                Box::new(move || {
                                    if let Some(d) = gdk::Display::default() {
                                        d.clipboard().set_text(&full_str);
                                    }
                                }),
                            );
                        }
                        menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                        {
                            let cb = on_del.clone();
                            let p = p_for_menu.clone();
                            add_menu_item(
                                "Delete File from Disk…",
                                "user-trash-symbolic",
                                Box::new(move || cb(p.clone())),
                            );
                        }

                        pop.set_child(Some(&menu));
                        pop.connect_closed(|p| p.unparent());
                        pop.popup();
                    });
                }
                row.add_controller(click);

                row.set_child(Some(&box_));
                self.files_list.append(&row);
            }
        }

        // Saved workspaces
        while let Some(child) = self.workspaces_list.first_child() {
            self.workspaces_list.remove(&child);
        }
        if workspaces.is_empty() {
            self.workspaces_group.set_visible(false);
        } else {
            self.workspaces_group.set_visible(true);
            for ws in workspaces {
                let (_sub, details) = summarize_layout_document(&ws.document);
                let row = gtk::ListBoxRow::new();
                row.set_selectable(false);
                row.set_tooltip_text(Some(&format!(
                    "{} — {}\n\n{}",
                    ws.name, ws.subtitle, details
                )));
                let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                box_.set_margin_top(5);
                box_.set_margin_bottom(5);
                box_.set_margin_start(8);
                box_.set_margin_end(4);

                let icon = gtk::Image::from_icon_name("folder-saved-search-symbolic");
                icon.set_valign(gtk::Align::Center);
                box_.append(&icon);

                let text_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
                text_col.set_hexpand(true);
                let lbl = gtk::Label::new(Some(&ws.name));
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&lbl);
                let sub = gtk::Label::new(Some(&ws.subtitle));
                sub.set_xalign(0.0);
                sub.add_css_class("dim-label");
                sub.add_css_class("caption");
                sub.set_ellipsize(pango::EllipsizeMode::End);
                text_col.append(&sub);
                box_.append(&text_col);

                let info_btn = gtk::Button::from_icon_name("dialog-information-symbolic");
                info_btn.add_css_class("flat");
                info_btn.add_css_class("grove-row-action");
                info_btn.set_valign(gtk::Align::Center);
                info_btn.set_tooltip_text(Some("View workspace tabs, panes, folders & commands"));
                {
                    let cb = self.on_info_doc.clone();
                    let w = ws.clone();
                    info_btn.connect_clicked(move |_| {
                        cb(w.name.clone(), None, w.document.clone(), None);
                    });
                }
                box_.append(&info_btn);

                let open_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
                open_btn.add_css_class("flat");
                open_btn.add_css_class("grove-row-action");
                open_btn.set_valign(gtk::Align::Center);
                open_btn.set_tooltip_text(Some("Open workspace"));
                {
                    let cb = self.on_open_workspace.clone();
                    let n = ws.name.clone();
                    open_btn.connect_clicked(move |_| cb(n.clone()));
                }
                box_.append(&open_btn);

                let del_btn = gtk::Button::from_icon_name("user-trash-symbolic");
                del_btn.add_css_class("flat");
                del_btn.add_css_class("grove-row-action");
                del_btn.set_valign(gtk::Align::Center);
                del_btn.set_tooltip_text(Some("Delete workspace"));
                {
                    let cb = self.on_delete_workspace.clone();
                    let n = ws.name.clone();
                    del_btn.connect_clicked(move |_| cb(n.clone()));
                }
                box_.append(&del_btn);

                row.set_child(Some(&box_));
                self.workspaces_list.append(&row);
            }
        }

        self.updating.set(false);
    }

    fn build_layout_row(&self, item: &LayoutSummary) -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(&item.id.to_string());

        let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        box_.set_margin_top(6);
        box_.set_margin_bottom(6);
        box_.set_margin_start(8);
        box_.set_margin_end(4);

        let dot = gtk::Image::from_icon_name("media-record-symbolic");
        dot.add_css_class("grove-layout-dot");
        dot.set_valign(gtk::Align::Center);
        dot.set_visible(item.attention);
        box_.append(&dot);

        let icon = gtk::Image::from_icon_name("choab-terminal-symbolic");
        icon.set_valign(gtk::Align::Center);
        box_.append(&icon);

        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text.set_hexpand(true);
        let title = gtk::Label::new(Some(&item.name));
        title.set_xalign(0.0);
        title.add_css_class("heading");
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_max_width_chars(16);

        let subtitle = gtk::Label::new(Some(&item.subtitle));
        subtitle.set_xalign(0.0);
        subtitle.add_css_class("dim-label");
        subtitle.add_css_class("caption");
        subtitle.set_ellipsize(pango::EllipsizeMode::End);
        subtitle.set_max_width_chars(18);

        let (_sub, details) = summarize_layout_document(&item.document);
        row.set_tooltip_text(Some(&format!(
            "{} — {}\n\n{}",
            item.name, item.subtitle, details
        )));

        text.append(&title);
        text.append(&subtitle);
        box_.append(&text);

        let info_btn = gtk::Button::from_icon_name("dialog-information-symbolic");
        info_btn.add_css_class("flat");
        info_btn.add_css_class("grove-row-action");
        info_btn.set_valign(gtk::Align::Center);
        info_btn.set_tooltip_text(Some("View running layout tabs, panes, folders & commands"));
        {
            let cb = self.on_info_doc.clone();
            let it = item.clone();
            info_btn.connect_clicked(move |_| {
                cb(
                    it.name.clone(),
                    it.path.clone(),
                    it.document.clone(),
                    Some(it.id),
                );
            });
        }
        box_.append(&info_btn);

        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.add_css_class("grove-row-action");
        close.set_valign(gtk::Align::Center);
        close.set_tooltip_text(Some("Close this layout and its terminals"));
        {
            let on_close = self.on_close.clone();
            let id = item.id;
            close.connect_clicked(move |_| on_close(id));
        }
        box_.append(&close);

        let popover = gtk::Popover::new();
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        menu.add_css_class("menu");
        menu.set_margin_top(6);
        menu.set_margin_bottom(6);
        menu.set_margin_start(6);
        menu.set_margin_end(6);

        let add_menu_item = |label: &str, icon_name: &str, cb: Box<dyn Fn()>| {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_halign(gtk::Align::Fill);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            content.append(&gtk::Image::from_icon_name(icon_name));
            let lbl = gtk::Label::new(Some(label));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);
            content.append(&lbl);
            button.set_child(Some(&content));
            let pop = popover.clone();
            button.connect_clicked(move |_| {
                pop.popdown();
                cb();
            });
            menu.append(&button);
        };

        {
            let on_edit = self.on_edit.clone();
            let id = item.id;
            add_menu_item(
                "Edit This Layout…",
                "document-edit-symbolic",
                Box::new(move || on_edit(id)),
            );
        }
        {
            let on_save = self.on_save.clone();
            let id = item.id;
            add_menu_item(
                "Save Layout to File…",
                "document-save-symbolic",
                Box::new(move || on_save(id)),
            );
        }
        {
            let on_close = self.on_close.clone();
            let id = item.id;
            add_menu_item(
                "Close This Layout",
                "window-close-symbolic",
                Box::new(move || on_close(id)),
            );
        }

        popover.set_child(Some(&menu));
        let menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("Layout actions: edit, save, close")
            .valign(gtk::Align::Center)
            .popover(&popover)
            .build();
        menu_button.add_css_class("flat");
        menu_button.add_css_class("grove-row-action");
        box_.append(&menu_button);

        {
            let right = gtk::GestureClick::new();
            right.set_button(3);
            let pop = popover.clone();
            right.connect_pressed(move |_g, _n, _x, _y| {
                pop.popup();
            });
            box_.add_controller(right);
        }

        row.set_child(Some(&box_));
        row
    }
}
