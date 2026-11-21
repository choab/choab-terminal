//! The Grove window: sidebar (file browser + running layouts + saved layouts),
//! header bar, tab strips, pane trees, status bar, visual layout editor,
//! preferences, workspaces, session restore, and CLI remote control.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk4 as gtk;
use serde_json::{json, Value};

use crate::browser::{FileBrowser, LayoutSummary, RecentLayoutSummary, RunningLayoutList};
use crate::editor::show_layout_editor;
use crate::panes::{build_tree, schedule_paned_ratio, serialize_tree, Spawner};
use crate::prefs::show_preferences;
use crate::tabstrip::{Tab, TabStrip};
use crate::terminal::{pretty_path, MarkerKind, TermAction, TerminalWidget};

const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Tabs and windows",
        &[
            ("New tab", "Ctrl+Shift+T"),
            ("New window", "Ctrl+Shift+N"),
            ("Close pane (or tab)", "Ctrl+Shift+W"),
            ("Next / previous tab", "Ctrl+Page Down / Up"),
        ],
    ),
    (
        "Panes",
        &[
            ("Split to the right", "Ctrl+Shift+D"),
            ("Split below", "Ctrl+Shift+E"),
            ("Next / previous pane", "Ctrl+Alt+Right / Left"),
            ("Zoom in / out / reset", "Ctrl++ / - / 0"),
        ],
    ),
    (
        "Sidebar and layouts",
        &[
            ("Show / hide sidebar", "F9"),
            ("Focus the folder browser", "Ctrl+Shift+F"),
            ("Parent folder / home", "Alt+Up / Alt+Home"),
            ("New layout", "Ctrl+Shift+L"),
            ("Close current layout", "Ctrl+Shift+Q"),
            ("Next / previous layout", "Ctrl+Alt+Page Down / Up"),
        ],
    ),
    (
        "Workspaces and terminal",
        &[
            ("Save the current tabs and panes", "Ctrl+Shift+S"),
            ("Copy / paste", "Ctrl+Shift+C / V"),
            ("Preferences", "Ctrl+,"),
            ("Keyboard shortcuts", "Ctrl+?"),
            ("Quit", "Ctrl+Q"),
        ],
    ),
];

#[derive(Clone)]
pub struct PendingCommand {
    pub terminal: Rc<TerminalWidget>,
    pub command: String,
    pub mode: String,
}

pub struct RunningLayout {
    pub id: usize,
    pub name: RefCell<String>,
    pub path: RefCell<Option<PathBuf>>,
    pub document: RefCell<Option<Value>>,
    pub attention: Cell<bool>,
    pub pending: RefCell<Vec<PendingCommand>>,
    pub tabs: Rc<RefCell<Vec<Tab>>>,
    pub stack: gtk::Stack,
    pub strip: Rc<TabStrip>,
    pub stack_name: String,
}

impl RunningLayout {
    pub fn tab_count(&self) -> usize {
        self.tabs.borrow().len()
    }

    pub fn terminal_count(&self) -> usize {
        self.tabs
            .borrow()
            .iter()
            .map(|t| t.terms.borrow().len())
            .sum()
    }

    pub fn terminals(&self) -> Vec<Rc<TerminalWidget>> {
        let mut out = Vec::new();
        for tab in self.tabs.borrow().iter() {
            out.extend(tab.terms.borrow().iter().cloned());
        }
        out
    }

    pub fn focused_terminal(&self) -> Option<Rc<TerminalWidget>> {
        let idx = self.strip.selected();
        self.tabs
            .borrow()
            .get(idx)
            .and_then(|tab| tab.focused_term())
    }

    pub fn subtitle(&self) -> String {
        let tabs = self.tab_count();
        let panes = self.terminal_count();
        let mut bits = vec![
            format!("{tabs} tab{}", if tabs == 1 { "" } else { "s" }),
            format!("{panes} terminal{}", if panes == 1 { "" } else { "s" }),
        ];
        let waiting = self.pending.borrow().len();
        if waiting > 0 {
            bits.push(format!(
                "{waiting} command{} waiting",
                if waiting == 1 { "" } else { "s" }
            ));
        }
        if let Some(p) = self.path.borrow().as_ref() {
            if let Some(name) = p.file_name() {
                bits.push(name.to_string_lossy().to_string());
            }
        }
        bits.join(" · ")
    }

    pub fn pending_descriptions(&self) -> Vec<String> {
        self.pending
            .borrow()
            .iter()
            .map(|entry| {
                let action = if entry.mode == "type" {
                    "type it"
                } else {
                    "run it"
                };
                format!("{}   ({action})", entry.command)
            })
            .collect()
    }

    pub fn resolve_pending(&self, mode: &str) {
        let entries: Vec<PendingCommand> = self.pending.borrow_mut().drain(..).collect();
        for entry in entries {
            let chosen = if mode == "as-written" {
                if entry.mode.is_empty() {
                    "run"
                } else {
                    &entry.mode
                }
            } else {
                mode
            };
            entry.terminal.apply_command(chosen, Some(&entry.command));
        }
    }
}

pub struct Window {
    pub root: adw::ApplicationWindow,
    pub config: Rc<RefCell<choab_core::config::Config>>,
    pub layouts: RefCell<Vec<Rc<RunningLayout>>>,
    pub active_layout_id: Cell<usize>,
    next_layout_id: Cell<usize>,
    views: gtk::Stack,
    titles: gtk::Stack,
    paned: gtk::Paned,
    sidebar_view: adw::ToolbarView,
    sidebar_toggle: gtk::ToggleButton,
    sidebar_visible: Cell<bool>,
    setting_position: Cell<bool>,
    sidebar_ready: Cell<bool>,
    view_stack: adw::ViewStack,
    page_toggle: adw::ToggleGroup,
    pub files_page: Rc<FileBrowser>,
    pub layouts_page: Rc<RunningLayoutList>,
    workflow_bar: gtk::Box,
    wf_agents_box: gtk::Box,
    wf_steps_box: gtk::Box,
    wf_sync_toggle: gtk::ToggleButton,
    active_workflow_step: RefCell<Option<String>>,
    next_mark_seq: Cell<usize>,
    statusbar: gtk::Box,
    sb_layout_label: gtk::Label,
    sb_counts_label: gtk::Label,
    sb_term_btn: gtk::Button,
    sb_cwd_btn: gtk::Button,
    sb_theme_label: gtk::Label,
    sb_zoom_btn: gtk::Button,
    /// every live terminal in this window, by its stable id
    terminals: Rc<RefCell<HashMap<String, Rc<TerminalWidget>>>>,
    next_tab_id: Cell<usize>,
    next_term_id: Rc<RefCell<usize>>,
    removing_layout: Cell<bool>,
    command_dialog_open: Cell<bool>,
}

impl Window {
    pub fn new(
        app: &adw::Application,
        config: Rc<RefCell<choab_core::config::Config>>,
    ) -> Rc<Window> {
        let root = adw::ApplicationWindow::builder()
            .application(app)
            .title(choab_core::config::APP_NAME)
            .default_width(1180)
            .default_height(750)
            .width_request(560)
            .height_request(360)
            .build();
        root.add_css_class("grove-window");

        let views = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(90)
            .vexpand(true)
            .hexpand(true)
            .build();

        let titles = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(90)
            .hexpand(true)
            .halign(gtk::Align::Fill)
            .build();

        let empty_title = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let content_header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(true)
            .title_widget(&empty_title)
            .build();

        let sidebar_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show or hide the sidebar (F9)")
            .valign(gtk::Align::Center)
            .build();
        sidebar_toggle.add_css_class("grove-sidebar-toggle");
        content_header.pack_start(&sidebar_toggle);
        content_header.pack_start(&titles);

        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Main menu")
            .valign(gtk::Align::Center)
            .menu_model(&build_main_menu())
            .build();
        content_header.pack_end(&menu_button);

        let prefs_button = gtk::Button::builder()
            .icon_name("emblem-system-symbolic")
            .tooltip_text("Preferences & Theme Editor (Ctrl+,)")
            .valign(gtk::Align::Center)
            .action_name("win.preferences")
            .build();
        content_header.pack_end(&prefs_button);

        let builder_button = gtk::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text("Visual Layout Builder")
            .valign(gtk::Align::Center)
            .action_name("win.layout-edit")
            .build();
        content_header.pack_end(&builder_button);

        let split_button = gtk::MenuButton::builder()
            .icon_name("view-dual-symbolic")
            .tooltip_text("Split the focused pane")
            .valign(gtk::Align::Center)
            .menu_model(&build_split_menu())
            .build();
        content_header.pack_end(&split_button);

        // Bottom status bar
        let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        statusbar.add_css_class("grove-statusbar");

        let sb_layout_btn = gtk::Button::new();
        sb_layout_btn.add_css_class("flat");
        sb_layout_btn.add_css_class("grove-status-pill");
        sb_layout_btn.set_tooltip_text(Some("Active running layout (click to open Layouts sidebar)"));
        let sb_layout_inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let sb_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sb_dot.add_css_class("grove-status-dot");
        sb_dot.set_valign(gtk::Align::Center);
        sb_layout_inner.append(&sb_dot);
        let sb_layout_label = gtk::Label::new(Some("Layout"));
        sb_layout_inner.append(&sb_layout_label);
        sb_layout_btn.set_child(Some(&sb_layout_inner));
        statusbar.append(&sb_layout_btn);

        let sb_counts_label = gtk::Label::new(Some("1 tab · 1 pane"));
        sb_counts_label.add_css_class("dim-label");
        statusbar.append(&sb_counts_label);

        let sb_term_btn = gtk::Button::with_label("#t1");
        sb_term_btn.add_css_class("flat");
        sb_term_btn.add_css_class("grove-status-pill");
        sb_term_btn.set_tooltip_text(Some("Focused terminal ID — click to edit ID or per-pane theme"));
        statusbar.append(&sb_term_btn);

        let sb_cwd_btn = gtk::Button::with_label("~");
        sb_cwd_btn.add_css_class("flat");
        sb_cwd_btn.add_css_class("grove-status-pill");
        sb_cwd_btn.set_tooltip_text(Some("Current folder — click to reveal in sidebar file browser"));
        statusbar.append(&sb_cwd_btn);

        let sb_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sb_spacer.set_hexpand(true);
        statusbar.append(&sb_spacer);

        let sb_theme_btn = gtk::MenuButton::builder()
            .valign(gtk::Align::Center)
            .tooltip_text("Quick appearance & theme switcher")
            .build();
        sb_theme_btn.add_css_class("flat");
        sb_theme_btn.add_css_class("grove-status-pill");
        let sb_theme_inner = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        sb_theme_inner.append(&gtk::Image::from_icon_name("applications-graphics-symbolic"));
        let sb_theme_label = gtk::Label::new(Some("Theme"));
        sb_theme_inner.append(&sb_theme_label);
        sb_theme_btn.set_child(Some(&sb_theme_inner));
        statusbar.append(&sb_theme_btn);

        let sb_zoom_btn = gtk::Button::with_label("100%");
        sb_zoom_btn.add_css_class("flat");
        sb_zoom_btn.add_css_class("grove-status-pill");
        sb_zoom_btn.set_tooltip_text(Some("Font scale — click to reset to 100%"));
        statusbar.append(&sb_zoom_btn);

        // Subagent Workflow Timeline & Synchronized Scroll Bar
        let workflow_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        workflow_bar.add_css_class("grove-workflow-bar");
        workflow_bar.set_visible(false);

        let wf_agents_title = gtk::Label::new(Some("AGENTS"));
        wf_agents_title.add_css_class("grove-wf-title");
        workflow_bar.append(&wf_agents_title);

        let wf_agents_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        workflow_bar.append(&wf_agents_box);

        let wf_sep = gtk::Separator::new(gtk::Orientation::Vertical);
        wf_sep.set_margin_start(4);
        wf_sep.set_margin_end(4);
        workflow_bar.append(&wf_sep);

        let wf_tl_title = gtk::Label::new(Some("WORKFLOW"));
        wf_tl_title.add_css_class("grove-wf-title");
        workflow_bar.append(&wf_tl_title);

        let wf_steps_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let wf_steps_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .propagate_natural_height(true)
            .child(&wf_steps_box)
            .build();
        workflow_bar.append(&wf_steps_scroll);

        let wf_mark_btn = gtk::Button::with_label("＋ Mark");
        wf_mark_btn.add_css_class("flat");
        wf_mark_btn.add_css_class("grove-wf-step");
        wf_mark_btn.set_tooltip_text(Some(
            "Stamp a synchronized workflow checkpoint across all panes in this tab",
        ));
        workflow_bar.append(&wf_mark_btn);

        let wf_demo_btn = gtk::Button::with_label("⚡ Demo Team");
        wf_demo_btn.add_css_class("flat");
        wf_demo_btn.add_css_class("grove-wf-step");
        wf_demo_btn.set_tooltip_text(Some(
            "Spawn a 4-pane subagent team (queen + api + web + tests) with synchronized scrollback checkpoints",
        ));
        workflow_bar.append(&wf_demo_btn);

        let wf_sync_toggle = gtk::ToggleButton::with_label("🔗 Sync Scroll");
        wf_sync_toggle.add_css_class("flat");
        wf_sync_toggle.add_css_class("grove-wf-sync");
        wf_sync_toggle.set_active(config.borrow().get_bool("sync-scroll"));
        wf_sync_toggle.set_tooltip_text(Some(
            "When enabled, scrolling any subagent pane back to a request or resolution scrolls all sibling panes to the same part",
        ));
        workflow_bar.append(&wf_sync_toggle);

        let center_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        center_column.set_hexpand(true);
        center_column.set_vexpand(true);
        center_column.append(&workflow_bar);
        center_column.append(&views);

        let content_view = adw::ToolbarView::new();
        content_view.add_top_bar(&content_header);
        content_view.set_content(Some(&center_column));
        content_view.add_bottom_bar(&statusbar);

        // Sidebar
        let view_stack = adw::ViewStack::new();
        let page_toggle = adw::ToggleGroup::new();
        page_toggle.add(
            adw::Toggle::builder()
                .name("files")
                .icon_name("folder-symbolic")
                .tooltip("Files")
                .build(),
        );
        page_toggle.add(
            adw::Toggle::builder()
                .name("layouts")
                .icon_name("view-grid-symbolic")
                .tooltip("Running layouts")
                .build(),
        );

        let sidebar_header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .title_widget(&page_toggle)
            .build();

        let sidebar_menu_btn = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("Sidebar actions")
            .menu_model(&build_sidebar_menu())
            .build();
        sidebar_header.pack_end(&sidebar_menu_btn);

        let new_here = gtk::Button::builder()
            .icon_name("utilities-terminal-symbolic")
            .tooltip_text("New terminal in this folder")
            .action_name("win.new-tab-here")
            .build();
        sidebar_header.pack_end(&new_here);

        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_css_class("grove-sidebar");
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.set_content(Some(&view_stack));

        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .wide_handle(false)
            .hexpand(true)
            .vexpand(true)
            .resize_start_child(false)
            .shrink_start_child(false)
            .resize_end_child(true)
            .shrink_end_child(true)
            .start_child(&sidebar_view)
            .end_child(&content_view)
            .build();
        paned.add_css_class("grove-split");

        let show_sidebar = config.borrow().get_bool("show-sidebar");
        sidebar_toggle.set_active(show_sidebar);
        if !show_sidebar {
            paned.set_start_child(None::<&gtk::Widget>);
        }

        let root_toolbar = adw::ToolbarView::new();
        root_toolbar.set_content(Some(&paned));
        root.set_content(Some(&root_toolbar));

        // Callbacks wired via holder
        let start_dir = choab_core::config::start_directory(&config.borrow());
        let holder: Rc<RefCell<Option<WindowWeak>>> = Rc::new(RefCell::new(None));

        let files_page = FileBrowser::new(
            config.clone(),
            start_dir,
            {
                let h = holder.clone();
                Rc::new(move |dir| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.new_tab(Some(dir));
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |dir| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.open_new_window(Some(dir), false);
                    }
                })
            },
        );

        let layouts_page = RunningLayoutList::new(
            {
                let h = holder.clone();
                Rc::new(move |id| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.activate_layout_by_id(id, true);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |id| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.remove_layout_by_id(id, true);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |id| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.edit_layout_by_id(id);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |id| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.save_layout_by_id(Some(id));
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move || {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.new_empty_layout();
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move || {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.edit_current_layout();
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move || {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.choose_layout();
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |recent: RecentLayoutSummary| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.load_document_with(
                            &recent.document,
                            None,
                            Some(&recent.name),
                            recent.path,
                        );
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |name: String| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.config.borrow_mut().remove_recent_layout(&name);
                        w.refresh_layouts_sidebar();
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |path| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.open_layout(&path);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |path| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        match choab_core::layouts::read_file(&path) {
                            Ok(doc) => w.edit_document(Some(doc)),
                            Err(err) => w.error_dialog("Layout problem", &err.to_string()),
                        }
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |name| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.open_workspace(&name);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |name| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.delete_workspace(&name);
                    }
                })
            },
        );

        view_stack.add_titled_with_icon(
            &files_page.root,
            Some("files"),
            "Files",
            "folder-symbolic",
        );
        view_stack.add_titled_with_icon(
            &layouts_page.root,
            Some("layouts"),
            "Layouts",
            "view-grid-symbolic",
        );

        let initial_page = {
            let p = config.borrow().get_str("sidebar-page");
            if p == "layouts" || p == "workspaces" {
                "layouts"
            } else {
                "files"
            }
        };
        view_stack.set_visible_child_name(initial_page);
        page_toggle.set_active_name(Some(initial_page));

        let window = Rc::new(Window {
            root,
            config,
            layouts: RefCell::new(Vec::new()),
            active_layout_id: Cell::new(0),
            next_layout_id: Cell::new(1),
            views,
            titles,
            paned,
            sidebar_view,
            sidebar_toggle,
            sidebar_visible: Cell::new(show_sidebar),
            setting_position: Cell::new(false),
            sidebar_ready: Cell::new(false),
            view_stack,
            page_toggle,
            files_page,
            layouts_page,
            workflow_bar,
            wf_agents_box,
            wf_steps_box,
            wf_sync_toggle: wf_sync_toggle.clone(),
            active_workflow_step: RefCell::new(None),
            next_mark_seq: Cell::new(1),
            statusbar,
            sb_layout_label,
            sb_counts_label,
            sb_term_btn: sb_term_btn.clone(),
            sb_cwd_btn: sb_cwd_btn.clone(),
            sb_theme_label,
            sb_zoom_btn: sb_zoom_btn.clone(),
            terminals: Default::default(),
            next_tab_id: Cell::new(0),
            next_term_id: Rc::new(RefCell::new(0)),
            removing_layout: Cell::new(false),
            command_dialog_open: Cell::new(false),
        });

        *holder.borrow_mut() = Some(WindowWeak::from(&window));
        window.wire_sidebar();
        window.wire_workflow_bar(&wf_mark_btn, &wf_demo_btn, &wf_sync_toggle);
        window.wire_statusbar(
            &sb_layout_btn,
            &sb_term_btn,
            &sb_cwd_btn,
            &sb_theme_btn,
            &sb_zoom_btn,
        );
        window.install_actions();
        window.install_accels();
        window.apply_settings("");
        window
    }

    pub fn open_new_window(&self, cwd: Option<PathBuf>, empty: bool) -> Rc<Window> {
        let app = self
            .root
            .application()
            .and_then(|a| a.downcast::<adw::Application>().ok())
            .expect("adw::Application");
        let win = Window::new(&app, self.config.clone());
        register_window(&win);
        crate::connect_close(&win);
        if !empty {
            win.new_tab(cwd);
        }
        win.root.present();
        win
    }

    // -- statusbar -------------------------------------------------------
    fn wire_statusbar(
        self: &Rc<Self>,
        sb_layout_btn: &gtk::Button,
        sb_term_btn: &gtk::Button,
        sb_cwd_btn: &gtk::Button,
        sb_theme_btn: &gtk::MenuButton,
        sb_zoom_btn: &gtk::Button,
    ) {
        {
            let weak = WindowWeak::from(self);
            sb_layout_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    if !w.sidebar_visible.get() {
                        w.show_sidebar(true, true);
                    }
                    w.view_stack.set_visible_child_name("layouts");
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            sb_term_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    if let Some(term) = w.active_layout().and_then(|l| l.focused_terminal()) {
                        w.edit_terminal_meta(&term);
                    }
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            sb_cwd_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    let cwd = w.focused_cwd();
                    w.files_page.load(&cwd);
                    if !w.sidebar_visible.get() {
                        w.show_sidebar(true, true);
                    }
                    w.view_stack.set_visible_child_name("files");
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            sb_zoom_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.zoom(0);
                }
            });
        }

        // Quick Appearance & Theme Switcher popover on the statusbar
        let popover = gtk::Popover::new();
        let pop_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        pop_box.set_margin_top(10);
        pop_box.set_margin_bottom(10);
        pop_box.set_margin_start(10);
        pop_box.set_margin_end(10);

        let add_style_row = |title: &str, options: &[(&str, &str)], key: &'static str| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let lbl = gtk::Label::new(Some(title));
            lbl.add_css_class("dim-label");
            lbl.add_css_class("caption");
            lbl.set_xalign(0.0);
            lbl.set_width_chars(8);
            row.append(&lbl);
            for (label, val) in options {
                let btn = gtk::Button::with_label(label);
                btn.add_css_class("flat");
                let weak = WindowWeak::from(self);
                let v = (*val).to_string();
                let pop = popover.clone();
                btn.connect_clicked(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.config.borrow_mut().set(key, Value::String(v.clone()));
                        for win in live_windows() {
                            win.apply_settings(key);
                        }
                    }
                    pop.popdown();
                });
                row.append(&btn);
            }
            pop_box.append(&row);
        };

        add_style_row(
            "Tabs:",
            &[
                ("Chrome", "chrome"),
                ("Underline", "underline"),
                ("Pill", "pill"),
                ("Segmented", "segmented"),
            ],
            "tab-style",
        );
        add_style_row(
            "Header:",
            &[
                ("Tinted", "tinted"),
                ("Flat", "flat"),
                ("Accent", "accent"),
                ("Glass", "glass"),
            ],
            "header-style",
        );
        add_style_row(
            "Captions:",
            &[("Auto", "split"), ("Always", "always"), ("Off", "never")],
            "pane-headers",
        );

        let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
        pop_box.append(&sep);

        let theme_list = gtk::ListBox::new();
        theme_list.set_selection_mode(gtk::SelectionMode::None);
        theme_list.add_css_class("navigation-sidebar");
        for tid in choab_core::themes::order() {
            let t = choab_core::themes::get(Some(&tid));
            let btn = gtk::Button::with_label(&format!("{}  ·  {}", t.name, t.kind));
            btn.add_css_class("flat");
            btn.set_halign(gtk::Align::Fill);
            let weak = WindowWeak::from(self);
            let pop = popover.clone();
            btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.config.borrow_mut().set("theme-chosen", Value::Bool(true));
                    w.config
                        .borrow_mut()
                        .set("theme", Value::String(tid.clone()));
                    for win in live_windows() {
                        win.apply_settings("theme");
                    }
                }
                pop.popdown();
            });
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&btn));
            theme_list.append(&row);
        }
        let theme_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .min_content_height(220)
            .max_content_height(260)
            .child(&theme_list)
            .build();
        pop_box.append(&theme_scroll);

        let open_prefs_btn = gtk::Button::with_label("All Preferences & Theme Editor…");
        open_prefs_btn.add_css_class("suggested-action");
        {
            let weak = WindowWeak::from(self);
            let pop = popover.clone();
            open_prefs_btn.connect_clicked(move |_| {
                pop.popdown();
                if let Some(w) = weak.upgrade() {
                    w.open_preferences();
                }
            });
        }
        pop_box.append(&open_prefs_btn);

        popover.set_child(Some(&pop_box));
        sb_theme_btn.set_popover(Some(&popover));
    }

    pub fn update_statusbar(&self) {
        let show = self.config.borrow().get_bool("show-statusbar");
        self.statusbar.set_visible(show);
        if !show {
            return;
        }
        if let Some(layout) = self.active_layout() {
            self.sb_layout_label.set_text(&layout.name.borrow());
            let tabs = layout.tab_count();
            let panes = layout.terminal_count();
            self.sb_counts_label.set_text(&format!(
                "{tabs} tab{} · {panes} pane{}",
                if tabs == 1 { "" } else { "s" },
                if panes == 1 { "" } else { "s" }
            ));
            if let Some(term) = layout.focused_terminal() {
                let id = term.id();
                self.sb_term_btn
                    .set_label(&format!("#{}", if id.is_empty() { "term" } else { &id }));
                let cwd = term.current_cwd();
                self.sb_cwd_btn.set_label(&pretty_path(&cwd));
            }
        }
        let cfg = self.config.borrow();
        let theme = choab_core::themes::get(Some(&cfg.get_str("theme")));
        self.sb_theme_label.set_text(&theme.name);
        let scale = (cfg.get_f64("font-scale") * 100.0).round() as i32;
        self.sb_zoom_btn.set_label(&format!("{scale}%"));
    }

    // -- sidebar ---------------------------------------------------------
    fn wire_sidebar(self: &Rc<Self>) {
        // Two-way sync between page_toggle and view_stack
        {
            let weak = WindowWeak::from(self);
            self.page_toggle.connect_active_name_notify(move |group| {
                let Some(w) = weak.upgrade() else { return };
                let target = group
                    .active_name()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "files".into());
                if w.view_stack.visible_child_name().as_deref() != Some(&target) {
                    w.view_stack.set_visible_child_name(&target);
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            self.view_stack
                .connect_visible_child_name_notify(move |stack| {
                    let Some(w) = weak.upgrade() else { return };
                    if let Some(name) = stack.visible_child_name() {
                        if w.page_toggle.active_name().as_deref() != Some(name.as_str()) {
                            w.page_toggle.set_active_name(Some(name.as_str()));
                        }
                        w.config
                            .borrow_mut()
                            .set("sidebar-page", Value::String(name.to_string()));
                    }
                });
        }

        // Sidebar toggle button
        {
            let weak = WindowWeak::from(self);
            self.sidebar_toggle.connect_toggled(move |btn| {
                if let Some(w) = weak.upgrade() {
                    w.show_sidebar(btn.is_active(), true);
                }
            });
        }

        // Sidebar paned width persistence (no capture GestureDrag on paned so child clicks work!)
        {
            let weak = WindowWeak::from(self);
            self.paned.connect_map(move |_| {
                let Some(w) = weak.upgrade() else { return };
                w.apply_sidebar_width();
                let weak2 = WindowWeak::from(&w);
                glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                    if let Some(w2) = weak2.upgrade() {
                        w2.apply_sidebar_width();
                        w2.sidebar_ready.set(true);
                    }
                });
            });
        }
        {
            let weak = WindowWeak::from(self);
            self.paned.connect_position_notify(move |paned| {
                let Some(w) = weak.upgrade() else { return };
                if !w.sidebar_ready.get() || w.setting_position.get() {
                    return;
                }
                let pos = paned.position();
                if pos >= 110 && paned.start_child().is_some() {
                    w.config.borrow_mut().set("sidebar-width", json!(pos));
                }
            });
        }
    }

    pub fn show_sidebar(&self, visible: bool, persist: bool) {
        if visible && self.paned.start_child().is_none() {
            self.setting_position.set(true);
            self.paned.set_start_child(Some(&self.sidebar_view));
            self.setting_position.set(false);
            self.apply_sidebar_width();
        } else if !visible && self.paned.start_child().is_some() {
            self.setting_position.set(true);
            self.paned.set_start_child(None::<&gtk::Widget>);
            self.setting_position.set(false);
        }
        self.sidebar_visible.set(visible);
        if persist {
            self.config
                .borrow_mut()
                .set("show-sidebar", Value::Bool(visible));
        }
        if self.sidebar_toggle.is_active() != visible {
            self.sidebar_toggle.set_active(visible);
        }
    }

    fn sidebar_width(&self) -> i32 {
        let w = self.config.borrow().get_i64("sidebar-width");
        let w = if w <= 0 { 190 } else { w };
        w.clamp(120, 2000) as i32
    }

    fn apply_sidebar_width(&self) {
        if self.paned.start_child().is_none() {
            return;
        }
        let pos = self.sidebar_width();
        if self.paned.position() == pos {
            return;
        }
        self.setting_position.set(true);
        self.paned.set_position(pos);
        self.setting_position.set(false);
    }

    pub fn set_sidebar_width(&self, px: i32) {
        let px = px.max(120);
        self.config
            .borrow_mut()
            .set("sidebar-width", json!(px));
        if !self.sidebar_visible.get() {
            self.show_sidebar(true, true);
        }
        self.apply_sidebar_width();
    }

    pub fn set_sidebar_ratio(&self, ratio: f64) {
        let width = self.root.width().max(1150) as f64;
        self.set_sidebar_width((width * ratio).round() as i32);
    }

    // -- running layouts -------------------------------------------------
    pub fn active_layout(&self) -> Option<Rc<RunningLayout>> {
        let active_id = self.active_layout_id.get();
        let layouts = self.layouts.borrow();
        layouts
            .iter()
            .find(|l| l.id == active_id)
            .cloned()
            .or_else(|| layouts.first().cloned())
    }

    fn unique_layout_name(&self, base: &str) -> String {
        let base = if base.trim().is_empty() {
            "Layout"
        } else {
            base.trim()
        };
        let taken: std::collections::HashSet<String> = self
            .layouts
            .borrow()
            .iter()
            .map(|l| l.name.borrow().clone())
            .collect();
        if !taken.contains(base) {
            return base.to_string();
        }
        let mut idx = 2;
        while taken.contains(&format!("{base} {idx}")) {
            idx += 1;
        }
        format!("{base} {idx}")
    }

    pub fn add_layout(
        self: &Rc<Self>,
        name: &str,
        path: Option<PathBuf>,
        document: Option<Value>,
    ) -> Rc<RunningLayout> {
        let id = self.next_layout_id.get();
        self.next_layout_id.set(id + 1);
        let unique_name = self.unique_layout_name(name);
        let stack_name = format!("layout-{id}");

        let tabs: Rc<RefCell<Vec<Tab>>> = Default::default();
        let tab_style = self.config.borrow().get_str("tab-style");
        let strip = Rc::new(TabStrip::new(tabs.clone(), &tab_style));
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(90)
            .vexpand(true)
            .hexpand(true)
            .build();

        let layout = Rc::new(RunningLayout {
            id,
            name: RefCell::new(unique_name),
            path: RefCell::new(path),
            document: RefCell::new(document),
            attention: Cell::new(false),
            pending: RefCell::new(Vec::new()),
            tabs,
            stack: stack.clone(),
            strip: strip.clone(),
            stack_name: stack_name.clone(),
        });

        // wire strip callbacks for this layout
        {
            let weak_win = WindowWeak::from(self);
            let layout_id = id;
            let on_select: Rc<dyn Fn(usize)> = Rc::new(move |index| {
                if let Some(w) = weak_win.upgrade() {
                    w.select_tab_in_layout(layout_id, index);
                }
            });
            let weak_win2 = WindowWeak::from(self);
            let on_close: Rc<dyn Fn(usize)> = Rc::new(move |index| {
                if let Some(w) = weak_win2.upgrade() {
                    w.request_close_tab_in_layout(layout_id, index);
                }
            });
            let weak_win3 = WindowWeak::from(self);
            let on_new: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(w) = weak_win3.upgrade() {
                    w.new_tab(None);
                }
            });
            let weak_win4 = WindowWeak::from(self);
            let on_rename: Rc<dyn Fn(usize)> = Rc::new(move |index| {
                if let Some(w) = weak_win4.upgrade() {
                    w.rename_tab_dialog(layout_id, index);
                }
            });
            strip.connect_callbacks(on_select, on_close, on_new, on_rename);
        }

        self.views.add_named(&stack, Some(&stack_name));
        self.titles.add_named(&strip.root, Some(&stack_name));
        self.layouts.borrow_mut().push(layout.clone());
        self.activate_layout_by_id(id, false);
        layout
    }

    pub fn activate_layout_by_id(self: &Rc<Self>, layout_id: usize, ask: bool) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        self.active_layout_id.set(layout_id);
        if layout.attention.get() {
            layout.attention.set(false);
        }
        self.views.set_visible_child_name(&layout.stack_name);
        self.titles.set_visible_child_name(&layout.stack_name);
        self.update_window_title();
        self.update_statusbar();
        self.update_workflow_bar();
        if let Some(term) = layout.focused_terminal() {
            term.area.grab_focus();
        }
        self.refresh_layouts_sidebar();
        if ask && !layout.pending.borrow().is_empty() {
            let weak = WindowWeak::from(self);
            glib::idle_add_local_once(move || {
                if let Some(w) = weak.upgrade() {
                    w.ask_pending_commands(layout_id);
                }
            });
        }
    }

    pub fn record_layout_in_history(&self, layout: &Rc<RunningLayout>) {
        if layout.tab_count() == 0 {
            return;
        }
        let doc = self.snapshot_running_layout(layout);
        let name = layout.name.borrow().clone();
        let path_str = layout
            .path
            .borrow()
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());
        self.config
            .borrow_mut()
            .record_recent_layout(&name, path_str.as_deref(), doc);
    }

    pub fn remove_layout_by_id(self: &Rc<Self>, layout_id: usize, close_terminals: bool) {
        if self.removing_layout.get() {
            return;
        }
        let pos = self
            .layouts
            .borrow()
            .iter()
            .position(|l| l.id == layout_id);
        let Some(index) = pos else { return };

        if let Some(layout) = self.layouts.borrow().get(index).cloned() {
            self.record_layout_in_history(&layout);
        }

        self.removing_layout.set(true);
        let layout = self.layouts.borrow_mut().remove(index);
        if close_terminals {
            for term in layout.terminals() {
                let tid = term.id();
                self.terminals.borrow_mut().remove(&tid);
                let _ = std::fs::remove_file(crate::paths::mirror_path(&tid));
                term.shutdown();
            }
        }
        self.views.remove(&layout.stack);
        self.titles.remove(&layout.strip.root);
        self.removing_layout.set(false);

        if self.layouts.borrow().is_empty() {
            self.root.close();
            return;
        }
        self.save_session();
        if self.active_layout_id.get() == layout_id {
            let next_id = {
                let layouts = self.layouts.borrow();
                let next_idx = index.min(layouts.len() - 1);
                layouts[next_idx].id
            };
            self.activate_layout_by_id(next_id, true);
        } else {
            self.refresh_layouts_sidebar();
            self.update_statusbar();
            self.update_workflow_bar();
        }
    }

    pub fn new_empty_layout(self: &Rc<Self>) -> Rc<RunningLayout> {
        let layout = self.add_layout("Layout", None, None);
        self.new_tab_into(&layout, None);
        self.view_stack.set_visible_child_name("layouts");
        self.refresh_layouts_sidebar();
        layout
    }

    pub fn cycle_layout(self: &Rc<Self>, delta: i32) {
        let ids: Vec<usize> = self.layouts.borrow().iter().map(|l| l.id).collect();
        if ids.len() < 2 {
            return;
        }
        let current = self.active_layout_id.get();
        let pos = ids.iter().position(|id| *id == current).unwrap_or(0) as i32;
        let next = (pos + delta).rem_euclid(ids.len() as i32) as usize;
        self.activate_layout_by_id(ids[next], true);
    }

    pub fn refresh_layouts_sidebar(&self) {
        let active_id = self.active_layout_id.get();
        let running_names: std::collections::HashSet<String> = self
            .layouts
            .borrow()
            .iter()
            .map(|l| l.name.borrow().clone())
            .collect();
        let summaries: Vec<LayoutSummary> = self
            .layouts
            .borrow()
            .iter()
            .map(|l| LayoutSummary {
                id: l.id,
                name: l.name.borrow().clone(),
                subtitle: l.subtitle(),
                attention: l.attention.get() || !l.pending.borrow().is_empty(),
                active: l.id == active_id,
            })
            .collect();

        let recent_raw = self.config.borrow().recent_layouts();
        let mut recent_summaries = Vec::new();
        for entry in recent_raw {
            let Some(name) = entry.get("name").and_then(Value::as_str) else {
                continue;
            };
            if running_names.contains(name) {
                continue;
            }
            let Some(doc) = entry.get("document").cloned() else {
                continue;
            };
            let tabs = doc
                .get("tabs")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(1);
            let updated = entry.get("updated").and_then(Value::as_str).unwrap_or("");
            let subtitle = if updated.is_empty() {
                format!("{tabs} tab{}", if tabs == 1 { "" } else { "s" })
            } else {
                format!(
                    "{tabs} tab{} · {updated}",
                    if tabs == 1 { "" } else { "s" }
                )
            };
            let path = entry
                .get("path")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            recent_summaries.push(RecentLayoutSummary {
                name: name.to_string(),
                subtitle,
                document: doc,
                path,
            });
        }

        let mut workspaces: Vec<String> = self
            .config
            .borrow()
            .workspaces()
            .keys()
            .cloned()
            .collect();
        workspaces.sort();
        self.layouts_page
            .refresh(&summaries, &recent_summaries, &workspaces);
    }

    // -- terminals and tabs ----------------------------------------------
    fn spawner(self: &Rc<Self>) -> Spawner {
        let weak = WindowWeak::from(self);
        Spawner {
            config: self.config.clone(),
            on_zoom: Rc::new(move |direction| {
                if let Some(w) = weak.upgrade() {
                    w.zoom(direction);
                }
            }),
            next_id: self.next_term_id.clone(),
        }
    }

    fn spawn_one(self: &Rc<Self>, cwd: Option<PathBuf>) -> Rc<TerminalWidget> {
        let dir = cwd.unwrap_or_else(|| self.focused_cwd());
        let node = json!({
            "type": "term",
            "cwd": dir.to_string_lossy(),
            "command": "",
            "mode": "skip",
        });
        let term = self.spawner().spawn(&node);
        self.register_terminal(&term);
        term
    }

    fn focused_cwd(&self) -> PathBuf {
        if let Some(layout) = self.active_layout() {
            if let Some(term) = layout.focused_terminal() {
                return term.current_cwd();
            }
        }
        choab_core::config::start_directory(&self.config.borrow())
    }

    fn register_terminal(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let id = term.id();
        self.terminals.borrow_mut().insert(id, term.clone());

        // Title changed callback
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_title(Rc::new(move |_title| {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    w.relabel_tab_of(&t);
                }
            }));
        }

        // Focus callback
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_focus(Rc::new(move || {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    w.on_terminal_focused(&t);
                }
            }));
        }

        // Bell callback
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_bell(Rc::new(move || {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    w.on_terminal_belled(&t);
                }
            }));
        }

        // Exit callback (respects close-on-exit)
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_exit(Rc::new(move || {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    if w.config.borrow().get_bool("close-on-exit") {
                        w.close_specific_terminal(&t);
                    }
                }
            }));
        }

        // Context menu / pane header action callback
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_action(Rc::new(move |action| {
                let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) else {
                    return;
                };
                w.on_terminal_focused(&t);
                match action {
                    TermAction::SplitRight => w.split(gtk::Orientation::Horizontal),
                    TermAction::SplitDown => w.split(gtk::Orientation::Vertical),
                    TermAction::ClosePane => w.close_specific_terminal(&t),
                    TermAction::EditMeta => w.edit_terminal_meta(&t),
                }
            }));
        }

        // Synchronized scrollback callback: when user scrolls this pane, scroll
        // sibling panes in the same tab to the matching step or timestamp!
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_scroll_sync(Rc::new(move |step_opt, ts_opt, at_bottom| {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    w.on_pane_scrolled(&t, step_opt, ts_opt, at_bottom);
                }
            }));
        }

        // Workflow marker added callback: refresh the workflow timeline bar
        {
            let weak = WindowWeak::from(self);
            term.connect_marker_added(Rc::new(move |_marker| {
                if let Some(w) = weak.upgrade() {
                    w.update_workflow_bar();
                }
            }));
        }
    }

    // -- subagent workflow timeline & synchronized scroll ----------------
    fn wire_workflow_bar(
        self: &Rc<Self>,
        wf_mark_btn: &gtk::Button,
        wf_demo_btn: &gtk::Button,
        wf_sync_toggle: &gtk::ToggleButton,
    ) {
        {
            let weak = WindowWeak::from(self);
            wf_mark_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    let seq = w.next_mark_seq.get();
                    w.next_mark_seq.set(seq + 1);
                    let step_id = format!("M{seq}");
                    w.mark_workflow_step_all(
                        &step_id,
                        &format!("Checkpoint {seq}"),
                        MarkerKind::Task,
                    );
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            wf_demo_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.launch_demo_subagent_workflow();
                }
            });
        }
        {
            let weak = WindowWeak::from(self);
            wf_sync_toggle.connect_toggled(move |btn| {
                if let Some(w) = weak.upgrade() {
                    w.config
                        .borrow_mut()
                        .set("sync-scroll", Value::Bool(btn.is_active()));
                }
            });
        }
    }

    fn on_pane_scrolled(
        &self,
        source_term: &Rc<TerminalWidget>,
        step_opt: Option<String>,
        ts_opt: Option<u64>,
        at_bottom: bool,
    ) {
        if !self.config.borrow().get_bool("sync-scroll") {
            return;
        }
        let Some(layout) = self.active_layout() else {
            return;
        };
        let tab_idx = layout.strip.selected();
        let siblings: Vec<Rc<TerminalWidget>> = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let out: Vec<Rc<TerminalWidget>> = tab
                .terms
                .borrow()
                .iter()
                .filter(|t| !Rc::ptr_eq(t, source_term))
                .cloned()
                .collect();
            out
        };
        if siblings.is_empty() {
            return;
        }
        if at_bottom {
            *self.active_workflow_step.borrow_mut() = None;
            for sib in siblings {
                sib.scroll_to_bottom();
            }
            self.update_workflow_bar();
            return;
        }
        *self.active_workflow_step.borrow_mut() = step_opt.clone();
        for sib in siblings {
            let mut matched = false;
            if let Some(ref step) = step_opt {
                matched = sib.scroll_to_step(step);
            }
            if !matched {
                if let Some(ts) = ts_opt {
                    sib.scroll_to_timestamp(ts, step_opt.clone());
                }
            }
        }
        self.update_workflow_bar();
    }

    pub fn jump_to_workflow_step(&self, step_id: &str) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let tab_idx = layout.strip.selected();
        let terms: Vec<Rc<TerminalWidget>> = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let out = tab.terms.borrow().clone();
            out
        };
        if step_id.eq_ignore_ascii_case("live") {
            self.jump_to_live();
            return;
        }
        *self.active_workflow_step.borrow_mut() = Some(step_id.to_string());
        // Find timestamp of this step from any pane that has it
        let fallback_ts = terms.iter().find_map(|t| {
            t.markers()
                .into_iter()
                .find(|m| m.step_id.eq_ignore_ascii_case(step_id))
                .map(|m| m.timestamp_ms)
        });
        for term in terms {
            if !term.scroll_to_step(step_id) {
                if let Some(ts) = fallback_ts {
                    term.scroll_to_timestamp(ts, Some(step_id.to_string()));
                }
            }
        }
        self.update_workflow_bar();
    }

    pub fn jump_to_live(&self) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let tab_idx = layout.strip.selected();
        let terms: Vec<Rc<TerminalWidget>> = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let out = tab.terms.borrow().clone();
            out
        };
        *self.active_workflow_step.borrow_mut() = None;
        for term in terms {
            term.scroll_to_bottom();
        }
        self.update_workflow_bar();
    }

    pub fn mark_workflow_step_all(&self, step_id: &str, label: &str, kind: MarkerKind) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let tab_idx = layout.strip.selected();
        let terms: Vec<Rc<TerminalWidget>> = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let out = tab.terms.borrow().clone();
            out
        };
        for term in terms {
            term.add_workflow_marker(step_id, label, kind);
        }
        self.update_workflow_bar();
    }

    pub fn update_workflow_bar(&self) {
        let show_pref = self.config.borrow().get_bool("show-workflow-bar");
        let sync_on = self.config.borrow().get_bool("sync-scroll");
        if self.wf_sync_toggle.is_active() != sync_on {
            self.wf_sync_toggle.set_active(sync_on);
        }
        let Some(layout) = self.active_layout() else {
            self.workflow_bar.set_visible(false);
            return;
        };
        let tab_idx = layout.strip.selected();
        let (terms, focused_idx) = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else {
                self.workflow_bar.set_visible(false);
                return;
            };
            let out = (tab.terms.borrow().clone(), tab.focused.get());
            out
        };

        // Gather unique workflow checkpoints across all panes in the tab, ordered by timestamp
        let mut all_markers = Vec::new();
        for term in &terms {
            for m in term.markers() {
                all_markers.push(m);
            }
        }
        all_markers.sort_by_key(|m| m.timestamp_ms);
        let mut unique_steps: Vec<crate::terminal::WorkflowMarker> = Vec::new();
        for m in all_markers {
            if let Some(existing) = unique_steps
                .iter_mut()
                .find(|e| e.step_id.eq_ignore_ascii_case(&m.step_id))
            {
                // upgrade status if a later event resolved or blocked the step
                if m.kind == MarkerKind::Resolved || m.kind == MarkerKind::Question {
                    existing.kind = m.kind;
                    existing.label = m.label.clone();
                }
            } else {
                unique_steps.push(m);
            }
        }

        let visible = show_pref && (terms.len() > 1 || !unique_steps.is_empty());
        self.workflow_bar.set_visible(visible);
        if !visible {
            return;
        }

        while let Some(child) = self.wf_agents_box.first_child() {
            self.wf_agents_box.remove(&child);
        }
        for (idx, term) in terms.iter().enumerate() {
            let id = term.id();
            let status = term.status_caption.borrow().clone();
            let btn = gtk::Button::with_label(&format!("● {id}"));
            btn.add_css_class("flat");
            btn.add_css_class("grove-wf-agent");
            if idx == focused_idx {
                btn.add_css_class("focused");
            }
            if !status.is_empty() {
                btn.set_tooltip_text(Some(&format!("{id} — {status}")));
            }
            let term_c = term.clone();
            btn.connect_clicked(move |_| {
                term_c.area.grab_focus();
            });
            self.wf_agents_box.append(&btn);
        }

        while let Some(child) = self.wf_steps_box.first_child() {
            self.wf_steps_box.remove(&child);
        }
        let active_step = self.active_workflow_step.borrow().clone();
        if unique_steps.is_empty() {
            let hint = gtk::Label::new(Some(
                "Scroll any pane or press ＋ Mark / ⚡ Demo Team to sync subagent history",
            ));
            hint.add_css_class("dim-label");
            hint.add_css_class("caption");
            self.wf_steps_box.append(&hint);
        } else {
            for m in &unique_steps {
                let icon = match m.kind {
                    MarkerKind::Task => "●",
                    MarkerKind::Working => "⚙",
                    MarkerKind::Question => "⚑",
                    MarkerKind::Resolved => "✔",
                };
                let clean_lbl = m
                    .label
                    .trim_start_matches(&m.step_id)
                    .trim_start_matches(':')
                    .trim()
                    .trim_start_matches("TASK:")
                    .trim_start_matches("RESULT:")
                    .trim_start_matches("QUESTION:")
                    .trim_start_matches("WAIT:")
                    .trim_start_matches("WORK:")
                    .trim();
                let short_lbl: String = clean_lbl.chars().take(12).collect();
                let pill_text = if short_lbl.is_empty() {
                    format!("{icon} {}", m.step_id)
                } else {
                    format!("{icon} {} · {short_lbl}", m.step_id)
                };
                let btn = gtk::Button::with_label(&pill_text);
                btn.add_css_class("flat");
                btn.add_css_class("grove-wf-step");
                match m.kind {
                    MarkerKind::Task => btn.add_css_class("task"),
                    MarkerKind::Working => btn.add_css_class("working"),
                    MarkerKind::Question => btn.add_css_class("question"),
                    MarkerKind::Resolved => btn.add_css_class("done"),
                }
                if active_step
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&m.step_id))
                {
                    btn.add_css_class("active-step");
                }
                btn.set_tooltip_text(Some(&format!(
                    "Click to scroll all subagent panes to checkpoint {} ({})",
                    m.step_id, m.label
                )));
                let step_id = m.step_id.clone();
                let win_id = self.active_layout_id.get();
                btn.connect_clicked(move |_| {
                    for w in live_windows() {
                        if w.active_layout_id.get() == win_id {
                            w.jump_to_workflow_step(&step_id);
                        }
                    }
                });
                self.wf_steps_box.append(&btn);
            }

            let live_btn = gtk::Button::with_label("▶ Live");
            live_btn.add_css_class("flat");
            live_btn.add_css_class("grove-wf-step");
            if active_step.is_none() {
                live_btn.add_css_class("active-step");
            }
            live_btn.set_tooltip_text(Some("Return all subagent panes to the live prompt"));
            let win_id = self.active_layout_id.get();
            live_btn.connect_clicked(move |_| {
                for w in live_windows() {
                    if w.active_layout_id.get() == win_id {
                        w.jump_to_live();
                    }
                }
            });
            self.wf_steps_box.append(&live_btn);
        }
    }

    /// Spawn a live 4-pane subagent team (`queen`, `api`, `web`, `tests`) and
    /// populate a multi-stage coordinated workflow with synchronized scrollback
    /// checkpoints so the user can test synchronized scrolling and timeline pills.
    pub fn launch_demo_subagent_workflow(self: &Rc<Self>) {
        // Ensure unique IDs if demo was already run
        let prefix = if self.find_terminal("queen").is_some() {
            format!("q{}_", self.next_layout_id.get())
        } else {
            String::new()
        };
        let q_id = format!("{prefix}queen");
        let a_id = format!("{prefix}api");
        let w_id = format!("{prefix}web");
        let t_id = format!("{prefix}tests");

        let doc = json!({
            "format": choab_core::layouts::FORMAT,
            "version": 1,
            "name": "agent-team",
            "commands": "skip",
            "tabs": [{
                "title": "subagent-team",
                "layout": {
                    "type": "split",
                    "orientation": "h",
                    "ratio": 0.44,
                    "a": {
                        "type": "terminal",
                        "id": q_id,
                        "title": "coordinator · write",
                        "cwd": "~"
                    },
                    "b": {
                        "type": "split",
                        "orientation": "v",
                        "ratio": 0.50,
                        "a": {
                            "type": "terminal",
                            "id": a_id,
                            "title": "read-only · api",
                            "cwd": "~"
                        },
                        "b": {
                            "type": "split",
                            "orientation": "h",
                            "ratio": 0.50,
                            "a": {
                                "type": "terminal",
                                "id": w_id,
                                "title": "read-only · web",
                                "cwd": "~"
                            },
                            "b": {
                                "type": "terminal",
                                "id": t_id,
                                "title": "read-only · tests",
                                "cwd": "~"
                            }
                        }
                    }
                }
            }]
        });

        self.load_document_with(&doc, Some("skip"), Some("agent-team"), None);

        // Feed multi-stage subagent workflow output into the 4 panes with spacer
        // lines so scrolling back in `queen` synchronously scrolls `api`, `web`,
        // and `tests` to the exact same workflow step!
        let weak = WindowWeak::from(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(550), move || {
            let Some(win) = weak.upgrade() else { return };
            let (Some(q), Some(a), Some(w), Some(t)) = (
                win.find_terminal(&q_id),
                win.find_terminal(&a_id),
                win.find_terminal(&w_id),
                win.find_terminal(&t_id),
            ) else {
                return;
            };

            let script = |step1: &str, step2: &str, step3: &str, step4: &str| -> String {
                format!(
                    "clear; \
                     printf '\\033[1;35m[STEP T1] {step1}\\033[0m\\n'; \
                     for i in $(seq 1 12); do printf '  [T1] scan module %02d .. ok\\n' $i; done; \
                     printf '\\033[1;36m[STEP T2] {step2}\\033[0m\\n'; \
                     for i in $(seq 1 12); do printf '  [T2] call-site %02d .. pass\\n' $i; done; \
                     printf '\\033[1;33m[STEP T3] {step3}\\033[0m\\n'; \
                     for i in $(seq 1 12); do printf '  [T3] session check %02d ..\\n' $i; done; \
                     printf '\\033[1;32m[STEP T4] {step4}\\033[0m\\n'; \
                     for i in $(seq 1 6); do printf '  [T4] test %02d .. green\\n' $i; done\r"
                )
            };

            q.send_input(&script(
                "TASK: Plan auth refactor",
                "RESULT: api patch ready",
                "QUESTION: redis vs memory",
                "RESULT: 3/3 green, merge",
            ));
            a.send_input(&script(
                "TASK: Scan auth routes",
                "RESULT: 0001.patch ready",
                "WAIT: session store check",
                "RESULT: API verified",
            ));
            w.send_input(&script(
                "TASK: Audit token hooks",
                "RESULT: headers updated",
                "WAIT: cookie flags sync",
                "RESULT: web bundle clean",
            ));
            t.send_input(&script(
                "TASK: Auth test fixtures",
                "WORK: middleware suite",
                "QUESTION: redis or mem?",
                "RESULT: 14/14 passing",
            ));

            q.set_status_caption("coordinator · 3/3 green");
            a.set_status_caption("T2 · done");
            w.set_status_caption("T2 · done");
            t.set_status_caption("T4 · done");
            win.update_workflow_bar();
        });
    }

    pub fn new_tab(self: &Rc<Self>, cwd: Option<PathBuf>) {
        let layout = self
            .active_layout()
            .unwrap_or_else(|| self.add_layout("Layout", None, None));
        self.new_tab_into(&layout, cwd);
    }

    pub fn new_tab_into(
        self: &Rc<Self>,
        layout: &Rc<RunningLayout>,
        cwd: Option<PathBuf>,
    ) {
        let term = self.spawn_one(cwd);
        self.add_tab_into(
            layout,
            term.pane_box.clone().upcast(),
            vec![term],
            None,
            true,
        );
    }

    fn add_tab_into(
        self: &Rc<Self>,
        layout: &Rc<RunningLayout>,
        root: gtk::Widget,
        terms: Vec<Rc<TerminalWidget>>,
        fixed_title: Option<String>,
        select: bool,
    ) {
        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("grove-tab-page");
        content.set_hexpand(true);
        content.set_vexpand(true);
        content.append(&root);

        let initial_title = fixed_title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Terminal".to_string());

        let tab = Tab {
            id: tab_id,
            title: RefCell::new(initial_title),
            fixed_title: RefCell::new(fixed_title.filter(|s| !s.is_empty())),
            tooltip: RefCell::new(String::new()),
            content: content.clone(),
            terms: RefCell::new(terms.clone()),
            focused: Cell::new(0),
        };
        layout
            .stack
            .add_named(&content, Some(&format!("tab-{tab_id}")));
        layout.tabs.borrow_mut().push(tab);

        let index = layout.tabs.borrow().len() - 1;
        if let Some(first_term) = terms.first() {
            self.relabel_tab_of(first_term);
        }
        self.apply_pane_chrome_for_tab(layout, index);

        if select {
            self.select_tab_in_layout(layout.id, index);
            if let Some(term) = terms.first() {
                term.area.grab_focus();
            }
        } else {
            layout.strip.rebuild();
        }
        self.record_layout_in_history(layout);
        self.save_session();
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        self.update_workflow_bar();
    }

    pub fn select_tab_in_layout(&self, layout_id: usize, index: usize) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let (content, focused_term) = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(index) else { return };
            (tab.content.clone(), tab.focused_term())
        };
        layout.strip.set_selected(index);
        layout.stack.set_visible_child(&content);
        layout.strip.rebuild();
        self.apply_pane_chrome_for_tab(&layout, index);
        if let Some(term) = focused_term {
            term.area.grab_focus();
        }
        self.update_window_title();
        self.update_statusbar();
        self.update_workflow_bar();
    }

    pub fn rename_tab_dialog(self: &Rc<Self>, layout_id: usize, index: usize) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let current = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(index) else { return };
            let fixed = tab.fixed_title.borrow().clone();
            fixed.unwrap_or_else(|| tab.title.borrow().clone())
        };

        let dialog = adw::AlertDialog::builder()
            .heading("Rename Tab")
            .body("Set a custom title for this tab (leave empty to follow the shell's title).")
            .build();
        let entry = gtk::Entry::builder()
            .text(&current)
            .placeholder_text("e.g. dev-server")
            .margin_top(6)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("save", "Rename");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");

        let weak = WindowWeak::from(self);
        dialog.connect_response(None, move |_, resp| {
            if resp != "save" {
                return;
            }
            let Some(w) = weak.upgrade() else { return };
            let text = entry.text().trim().to_string();
            let focused_term = {
                let tabs = layout.tabs.borrow();
                let Some(tab) = tabs.get(index) else { return };
                if text.is_empty() {
                    *tab.fixed_title.borrow_mut() = None;
                } else {
                    *tab.fixed_title.borrow_mut() = Some(text.clone());
                    *tab.title.borrow_mut() = text;
                }
                tab.focused_term()
            };
            if let Some(term) = focused_term {
                w.relabel_tab_of(&term);
            }
            layout.strip.rebuild();
            w.update_window_title();
        });
        dialog.present(Some(&self.root));
    }

    pub fn request_close_tab_in_layout(self: &Rc<Self>, layout_id: usize, index: usize) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let confirm = self.config.borrow().get_bool("confirm-close");
        let is_busy = layout
            .tabs
            .borrow()
            .get(index)
            .is_some_and(|tab| tab.terms.borrow().iter().any(|t| t.is_busy()));

        if confirm && is_busy {
            let dialog = adw::AlertDialog::builder()
                .heading("Close this tab?")
                .body("A command is still running in it. Closing the tab will stop it.")
                .build();
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("close", "Close Tab");
            dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            let weak = WindowWeak::from(self);
            dialog.connect_response(None, move |_, resp| {
                if resp == "close" {
                    if let Some(w) = weak.upgrade() {
                        w.force_close_tab_in_layout(layout_id, index);
                    }
                }
            });
            dialog.present(Some(&self.root));
            return;
        }
        self.force_close_tab_in_layout(layout_id, index);
    }

    pub fn force_close_tab_in_layout(self: &Rc<Self>, layout_id: usize, index: usize) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let tab = {
            let mut tabs = layout.tabs.borrow_mut();
            if index >= tabs.len() {
                return;
            }
            tabs.remove(index)
        };
        for term in tab.terms.borrow().iter() {
            let tid = term.id();
            self.terminals.borrow_mut().remove(&tid);
            let _ = std::fs::remove_file(crate::paths::mirror_path(&tid));
            term.shutdown();
        }
        layout.stack.remove(&tab.content);
        if layout.tabs.borrow().is_empty() {
            self.remove_layout_by_id(layout_id, false);
            return;
        }
        let next = index.min(layout.tabs.borrow().len() - 1);
        self.select_tab_in_layout(layout_id, next);
        self.refresh_layouts_sidebar();
    }

    pub fn cycle_tab(&self, delta: i32) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let n = layout.tab_count();
        if n < 2 {
            return;
        }
        let cur = layout.strip.selected() as i32;
        let next = (cur + delta).rem_euclid(n as i32) as usize;
        self.select_tab_in_layout(layout.id, next);
    }

    fn on_terminal_focused(&self, term: &Rc<TerminalWidget>) {
        let ptr = Rc::as_ptr(term);
        for layout in self.layouts.borrow().iter() {
            let mut found_tab = None;
            {
                let tabs = layout.tabs.borrow();
                for (tab_idx, tab) in tabs.iter().enumerate() {
                    if let Some(pos) = tab
                        .terms
                        .borrow()
                        .iter()
                        .position(|t| Rc::as_ptr(t) == ptr)
                    {
                        tab.focused.set(pos);
                        found_tab = Some(tab_idx);
                        break;
                    }
                }
            }
            if let Some(tab_idx) = found_tab {
                self.apply_pane_chrome_for_tab(layout, tab_idx);
                self.relabel_tab_of(term);
                self.update_statusbar();
                self.update_workflow_bar();
                return;
            }
        }
    }

    fn on_terminal_belled(&self, term: &Rc<TerminalWidget>) {
        let ptr = Rc::as_ptr(term);
        let active_id = self.active_layout_id.get();
        for layout in self.layouts.borrow().iter() {
            let owns = layout.tabs.borrow().iter().any(|tab| {
                tab.terms
                    .borrow()
                    .iter()
                    .any(|t| Rc::as_ptr(t) == ptr)
            });
            if owns {
                if layout.id != active_id && !layout.attention.get() {
                    layout.attention.set(true);
                    self.refresh_layouts_sidebar();
                }
                return;
            }
        }
    }

    fn relabel_tab_of(&self, term: &Rc<TerminalWidget>) {
        let ptr = Rc::as_ptr(term);
        for layout in self.layouts.borrow().iter() {
            let mut updated = false;
            {
                let tabs = layout.tabs.borrow();
                for tab in tabs.iter() {
                    let owns = tab
                        .terms
                        .borrow()
                        .iter()
                        .any(|t| Rc::as_ptr(t) == ptr);
                    if !owns {
                        continue;
                    }
                    let focused = tab.focused_term().unwrap_or_else(|| term.clone());
                    let fixed = tab.fixed_title.borrow().clone();
                    let osc_title = focused.title();
                    let base = fixed
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            if osc_title.trim().is_empty() {
                                None
                            } else {
                                Some(osc_title.trim().to_string())
                            }
                        })
                        .unwrap_or_else(|| pretty_path(&focused.current_cwd()));
                    let alias = focused.id();
                    let auto_id = alias.starts_with('t')
                        && alias[1..].chars().all(|c| c.is_ascii_digit());
                    let status = focused.status_caption.borrow().clone();
                    let mut next_title = if !alias.is_empty() && !auto_id {
                        format!("{base} | {alias}")
                    } else {
                        base
                    };
                    if !status.is_empty() {
                        next_title = format!("{next_title} · {status}");
                    }
                    let cwd = focused.current_cwd().to_string_lossy().to_string();
                    *tab.tooltip.borrow_mut() = cwd;
                    let mut cur = tab.title.borrow_mut();
                    if *cur != next_title {
                        *cur = next_title;
                        updated = true;
                    }
                    break;
                }
            }
            if updated {
                layout.strip.rebuild();
                self.update_window_title();
                self.update_statusbar();
                return;
            }
        }
    }

    fn update_window_title(&self) {
        if let Some(layout) = self.active_layout() {
            let idx = layout.strip.selected();
            let tab_title = layout
                .tabs
                .borrow()
                .get(idx)
                .map(|t| t.title.borrow().clone())
                .unwrap_or_else(|| layout.name.borrow().clone());
            self.root.set_title(Some(&format!(
                "{tab_title} — {}",
                choab_core::config::APP_NAME
            )));
        } else {
            self.root.set_title(Some(choab_core::config::APP_NAME));
        }
    }

    fn apply_pane_chrome_for_tab(&self, layout: &Rc<RunningLayout>, tab_index: usize) {
        let (dim, header_mode, pane_gap) = {
            let cfg = self.config.borrow();
            (
                cfg.get_bool("dim-unfocused"),
                cfg.get_str("pane-headers"),
                cfg.get_i64("pane-gap") as i32,
            )
        };
        let tabs = layout.tabs.borrow();
        let Some(tab) = tabs.get(tab_index) else {
            return;
        };
        let terms = tab.terms.borrow();
        let multi = terms.len() > 1;
        let focused_idx = tab.focused.get();
        for (i, term) in terms.iter().enumerate() {
            if dim && multi && i != focused_idx {
                term.pane_box.add_css_class("dimmed");
            } else {
                term.pane_box.remove_css_class("dimmed");
            }
            term.update_pane_chrome(multi, &header_mode, pane_gap);
        }
    }

    // -- panes -----------------------------------------------------------
    pub fn split(self: &Rc<Self>, orientation: gtk::Orientation) {
        self.split_with_node(orientation, None);
    }

    pub fn split_with_node(
        self: &Rc<Self>,
        orientation: gtk::Orientation,
        custom_node: Option<Value>,
    ) -> Option<Rc<TerminalWidget>> {
        let layout = self.active_layout()?;
        let index = layout.strip.selected();
        let (pane, cwd, container) = {
            let tabs = layout.tabs.borrow();
            let tab = tabs.get(index)?;
            let term = tab.focused_term()?;
            (
                term.pane_box.clone(),
                term.current_cwd(),
                tab.content.clone(),
            )
        };

        let new_term = match custom_node {
            Some(node) => {
                let term = self.spawner().spawn(&node);
                self.register_terminal(&term);
                term
            }
            None => self.spawn_one(Some(cwd)),
        };
        let new_pane = new_term.pane_box.clone();

        let slot = pane.parent().map(|parent| {
            if let Some(paned) = parent.downcast_ref::<gtk::Paned>() {
                let is_start = paned.start_child().as_ref() == Some(pane.upcast_ref());
                if is_start {
                    paned.set_start_child(None::<&gtk::Widget>);
                } else {
                    paned.set_end_child(None::<&gtk::Widget>);
                }
                Slot::Paned(parent.clone(), is_start)
            } else {
                if let Some(box_) = parent.downcast_ref::<gtk::Box>() {
                    box_.remove(&pane);
                }
                Slot::Box(parent.clone())
            }
        });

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
        paned.add_css_class("grove-paned");
        paned.set_start_child(Some(&pane));
        paned.set_end_child(Some(&new_pane));

        match slot {
            Some(Slot::Paned(parent, true)) => {
                parent
                    .downcast::<gtk::Paned>()
                    .unwrap()
                    .set_start_child(Some(&paned));
            }
            Some(Slot::Paned(parent, false)) => {
                parent
                    .downcast::<gtk::Paned>()
                    .unwrap()
                    .set_end_child(Some(&paned));
            }
            Some(Slot::Box(parent)) => {
                parent.downcast::<gtk::Box>().unwrap().append(&paned);
            }
            None => container.append(&paned),
        }

        schedule_paned_ratio(&paned, 0.5);

        {
            let tabs = layout.tabs.borrow();
            let tab = &tabs[index];
            let mut terms = tab.terms.borrow_mut();
            terms.push(new_term.clone());
            tab.focused.set(terms.len() - 1);
        }
        self.apply_pane_chrome_for_tab(&layout, index);
        layout.strip.rebuild();
        new_term.area.grab_focus();
        self.record_layout_in_history(&layout);
        self.save_session();
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        self.update_workflow_bar();
        Some(new_term)
    }

    pub fn close_focused_pane(self: &Rc<Self>) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let index = layout.strip.selected();
        let term = {
            let tabs = layout.tabs.borrow();
            tabs.get(index).and_then(|t| t.focused_term())
        };
        if let Some(term) = term {
            self.close_specific_terminal(&term);
        } else {
            self.request_close_tab_in_layout(layout.id, index);
        }
    }

    pub fn close_specific_terminal(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let ptr = Rc::as_ptr(term);
        let mut found = None;
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (tab_idx, tab) in tabs.iter().enumerate() {
                if tab
                    .terms
                    .borrow()
                    .iter()
                    .any(|t| Rc::as_ptr(t) == ptr)
                {
                    found = Some((layout.clone(), tab_idx));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let Some((layout, tab_idx)) = found else {
            return;
        };

        let term_count = layout
            .tabs
            .borrow()
            .get(tab_idx)
            .map(|t| t.term_count())
            .unwrap_or(0);
        if term_count <= 1 {
            self.force_close_tab_in_layout(layout.id, tab_idx);
            return;
        }

        let pane = term.pane_box.clone();
        let dead_parent = pane.parent();
        let sibling = dead_parent.as_ref().and_then(|parent| {
            if let Some(paned) = parent.downcast_ref::<gtk::Paned>() {
                let is_start = paned.start_child().as_ref() == Some(pane.upcast_ref());
                let sib = if is_start {
                    paned.end_child()
                } else {
                    paned.start_child()
                };
                paned.set_start_child(None::<&gtk::Widget>);
                paned.set_end_child(None::<&gtk::Widget>);
                sib
            } else {
                if let Some(box_) = parent.downcast_ref::<gtk::Box>() {
                    box_.remove(&pane);
                }
                None
            }
        });

        let tid = term.id();
        self.terminals.borrow_mut().remove(&tid);
        let _ = std::fs::remove_file(crate::paths::mirror_path(&tid));
        term.shutdown();

        if let (Some(sibling), Some(dead)) = (sibling, dead_parent) {
            if let Some(grand) = dead.parent() {
                if let Some(gp) = grand.downcast_ref::<gtk::Paned>() {
                    if gp.start_child().as_ref() == Some(dead.upcast_ref()) {
                        gp.set_start_child(Some(&sibling));
                    } else {
                        gp.set_end_child(Some(&sibling));
                    }
                } else if let Some(gb) = grand.downcast_ref::<gtk::Box>() {
                    gb.remove(&dead);
                    gb.append(&sibling);
                }
            }
        }

        let next_focus = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else {
                return;
            };
            let mut terms = tab.terms.borrow_mut();
            if let Some(pos) = terms.iter().position(|t| Rc::as_ptr(t) == ptr) {
                terms.remove(pos);
            }
            if !terms.is_empty() {
                let idx = tab.focused.get().min(terms.len() - 1);
                tab.focused.set(idx);
                terms.get(idx).cloned()
            } else {
                None
            }
        };

        self.apply_pane_chrome_for_tab(&layout, tab_idx);
        layout.strip.rebuild();
        if let Some(next_term) = next_focus {
            next_term.area.grab_focus();
        } else {
            self.force_close_tab_in_layout(layout.id, tab_idx);
        }
        self.record_layout_in_history(&layout);
        self.save_session();
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        self.update_workflow_bar();
    }

    pub fn focus_pane(&self, delta: i32) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let index = layout.strip.selected();
        let next_term = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(index) else { return };
            let terms = tab.terms.borrow();
            if terms.len() < 2 {
                return;
            }
            let cur = tab.focused.get() as i32;
            let next = (cur + delta).rem_euclid(terms.len() as i32) as usize;
            tab.focused.set(next);
            terms.get(next).cloned()
        };
        self.apply_pane_chrome_for_tab(&layout, index);
        if let Some(term) = next_term {
            term.area.grab_focus();
        }
    }

    // -- zoom ------------------------------------------------------------
    pub fn zoom(self: &Rc<Self>, direction: i32) {
        {
            let mut cfg = self.config.borrow_mut();
            let current = cfg.get_f64("font-scale");
            let next = match direction {
                0 => 1.0,
                d => ((current + 0.1 * d as f64) * 100.0).round() / 100.0,
            }
            .clamp(0.5, 3.0);
            cfg.set("font-scale", json!(next));
        }
        self.apply_settings("font-scale");
    }

    // -- addressable terminals & meta ------------------------------------
    pub fn find_terminal(&self, id: &str) -> Option<Rc<TerminalWidget>> {
        self.terminals.borrow().get(id).cloned()
    }

    pub fn focus_terminal(self: &Rc<Self>, id: &str) -> bool {
        let Some(term) = self.find_terminal(id) else {
            return false;
        };
        let ptr = Rc::as_ptr(&term);
        let mut target = None;
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (tab_idx, tab) in tabs.iter().enumerate() {
                if let Some(pane_pos) = tab
                    .terms
                    .borrow()
                    .iter()
                    .position(|t| Rc::as_ptr(t) == ptr)
                {
                    target = Some((layout.id, tab_idx, pane_pos));
                    break;
                }
            }
            if target.is_some() {
                break;
            }
        }
        let Some((layout_id, tab_idx, pane_pos)) = target else {
            return false;
        };
        self.activate_layout_by_id(layout_id, false);
        self.select_tab_in_layout(layout_id, tab_idx);
        if let Some(layout) = self.active_layout() {
            if let Some(tab) = layout.tabs.borrow().get(tab_idx) {
                tab.focused.set(pane_pos);
            }
            self.apply_pane_chrome_for_tab(&layout, tab_idx);
        }
        term.area.grab_focus();
        self.root.present();
        true
    }

    /// Ensure a pane with `id` exists in the active tab (splitting the focused
    /// pane if `id` is not found yet), optionally setting its title and running
    /// a command.
    pub fn ensure_pane(
        self: &Rc<Self>,
        id: &str,
        cwd: Option<PathBuf>,
        cmd: Option<String>,
        title: Option<String>,
        orientation: Option<gtk::Orientation>,
    ) -> Rc<TerminalWidget> {
        let clean_id = id.trim();
        if !clean_id.is_empty() {
            if let Some(existing) = self.find_terminal(clean_id) {
                if let Some(ref t) = title {
                    if !t.trim().is_empty() {
                        existing.set_status_caption(t);
                    }
                }
                if let Some(ref c) = cmd {
                    if !c.trim().is_empty() {
                        existing.queue_input(format!("{c}\r"));
                    }
                }
                self.focus_terminal(clean_id);
                self.update_workflow_bar();
                return existing;
            }
        }

        if self.layouts.borrow().is_empty() {
            self.new_tab(cwd.clone());
        } else if self
            .active_layout()
            .is_some_and(|l| l.tab_count() == 0)
        {
            self.new_tab(cwd.clone());
        }

        let dir = cwd.unwrap_or_else(|| self.focused_cwd());
        let command_str = cmd.unwrap_or_default();
        let title_str = title.unwrap_or_default();

        // Smart auto-orientation: split horizontally if focused pane is wider than tall
        let orient = orientation.unwrap_or_else(|| {
            if let Some(focused) = self.active_layout().and_then(|l| l.focused_terminal()) {
                let w = focused.pane_box.width();
                let h = focused.pane_box.height();
                if w > 0 && h > 0 && (w as f64) < (h as f64) * 1.15 {
                    gtk::Orientation::Vertical
                } else {
                    gtk::Orientation::Horizontal
                }
            } else {
                gtk::Orientation::Horizontal
            }
        });

        let node = json!({
            "type": "term",
            "id": clean_id,
            "title": title_str,
            "cwd": dir.to_string_lossy(),
            "command": command_str,
            "mode": if command_str.trim().is_empty() { "skip" } else { "run" },
        });

        if let Some(term) = self.split_with_node(orient, Some(node.clone())) {
            return term;
        }

        let term = self.spawner().spawn(&node);
        self.register_terminal(&term);
        let layout = self
            .active_layout()
            .unwrap_or_else(|| self.add_layout("Layout", None, None));
        self.add_tab_into(&layout, term.pane_box.clone().upcast(), vec![term.clone()], None, true);
        term
    }

    pub fn list_panes_summary(&self) -> String {
        let mut lines = Vec::new();
        let active_lid = self.active_layout_id.get();
        for layout in self.layouts.borrow().iter() {
            let l_active = if layout.id == active_lid { "*" } else { " " };
            let l_name = layout.name.borrow().clone();
            for (t_idx, tab) in layout.tabs.borrow().iter().enumerate() {
                let t_title = tab.title.borrow().clone();
                let focused_idx = tab.focused.get();
                for (p_idx, term) in tab.terms.borrow().iter().enumerate() {
                    let p_focus = if layout.id == active_lid
                        && layout.strip.selected() == t_idx
                        && p_idx == focused_idx
                    {
                        "focused"
                    } else {
                        "idle"
                    };
                    let busy = if term.is_busy() { "busy" } else { p_focus };
                    let status = term.status_caption.borrow().clone();
                    let status_col = if status.is_empty() {
                        "-".to_string()
                    } else {
                        status
                    };
                    let cwd = pretty_path(&term.current_cwd());
                    let steps: Vec<String> = term
                        .markers()
                        .into_iter()
                        .map(|m| format!("{}:{}", m.step_id, m.kind.tag()))
                        .collect();
                    let steps_str = if steps.is_empty() {
                        "-".to_string()
                    } else {
                        steps.join(",")
                    };
                    lines.push(format!(
                        "{l_active} id={:<10} state={:<7} status={:<18} cwd={:<20} layout={l_name}/{t_title} steps={steps_str}",
                        term.id(),
                        busy,
                        status_col,
                        cwd
                    ));
                }
            }
        }
        if lines.is_empty() {
            "No active terminal panes.\n".to_string()
        } else {
            lines.join("\n") + "\n"
        }
    }

    pub fn type_into(self: &Rc<Self>, id: &str, text: &str, press_enter: bool) -> bool {
        self.type_into_with_step(id, text, press_enter, None, None);
        true
    }

    pub fn type_into_with_step(
        self: &Rc<Self>,
        id: &str,
        text: &str,
        press_enter: bool,
        explicit_step: Option<&str>,
        caller_cwd: Option<PathBuf>,
    ) -> String {
        let term = self
            .find_terminal(id)
            .unwrap_or_else(|| self.ensure_pane(id, caller_cwd, None, None, None));
        let mut stamped_step = String::new();
        if (press_enter || explicit_step.is_some()) && !text.trim().is_empty() {
            let step_id = match explicit_step.filter(|s| !s.trim().is_empty()) {
                Some(s) => s.trim().to_string(),
                None => {
                    let seq = self.next_mark_seq.get();
                    self.next_mark_seq.set(seq + 1);
                    format!("S{seq}")
                }
            };
            stamped_step = step_id.clone();
            let label: String = format!("{id}: {}", text.trim()).chars().take(28).collect();
            // Stamp synchronized checkpoint across all panes in the tab that owns `term`
            let ptr = Rc::as_ptr(&term);
            for layout in self.layouts.borrow().iter() {
                for tab in layout.tabs.borrow().iter() {
                    if tab.terms.borrow().iter().any(|t| Rc::as_ptr(t) == ptr) {
                        for sibling in tab.terms.borrow().iter() {
                            sibling.add_workflow_marker(&step_id, &label, MarkerKind::Task);
                        }
                    }
                }
            }
        }
        let payload = if press_enter {
            format!("{text}\r")
        } else {
            text.to_string()
        };
        term.queue_input(payload);
        self.focus_terminal(id);
        self.update_workflow_bar();
        stamped_step
    }

    pub fn set_terminal_title(self: &Rc<Self>, id: &str, title: &str) -> bool {
        let term = self
            .find_terminal(id)
            .unwrap_or_else(|| self.ensure_pane(id, None, None, Some(title.to_string()), None));
        term.set_status_caption(title);
        let kind = MarkerKind::from_str(title);
        let step_id = title
            .split_whitespace()
            .next()
            .unwrap_or(id)
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
            .to_string();
        if !step_id.is_empty() {
            let ptr = Rc::as_ptr(&term);
            for layout in self.layouts.borrow().iter() {
                for tab in layout.tabs.borrow().iter() {
                    if tab.terms.borrow().iter().any(|t| Rc::as_ptr(t) == ptr) {
                        for sibling in tab.terms.borrow().iter() {
                            sibling.add_workflow_marker(&step_id, title, kind);
                        }
                    }
                }
            }
        }
        self.relabel_tab_of(&term);
        for layout in self.layouts.borrow().iter() {
            for idx in 0..layout.tab_count() {
                self.apply_pane_chrome_for_tab(layout, idx);
            }
        }
        self.update_workflow_bar();
        true
    }

    pub fn edit_terminal_meta(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let cur_id = term.id();
        let cur_theme = term.theme_override();
        let cur_status = term.status_caption.borrow().clone();
        let dialog = adw::AlertDialog::builder()
            .heading(format!(
                "Terminal {}",
                if cur_id.is_empty() { "(no id)" } else { &cur_id }
            ))
            .body(
                "Give it an id so tools and agents can address it directly (e.g. web, t1), set an optional caption badge, and pick a theme for this terminal only.",
            )
            .build();

        let id_entry = gtk::Entry::builder()
            .text(&cur_id)
            .placeholder_text("e.g. web")
            .build();

        let status_entry = gtk::Entry::builder()
            .text(&cur_status)
            .placeholder_text("e.g. T2 · working (optional)")
            .build();

        let mut theme_labels = vec!["Inherit window theme".to_string()];
        theme_labels.extend(choab_core::themes::names());
        let mut theme_values = vec![String::new()];
        theme_values.extend(choab_core::themes::order());
        let label_refs: Vec<&str> = theme_labels.iter().map(String::as_str).collect();
        let theme_combo = gtk::DropDown::from_strings(&label_refs);
        let selected = theme_values
            .iter()
            .position(|v| v == &cur_theme)
            .unwrap_or(0);
        theme_combo.set_selected(selected as u32);

        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let l1 = gtk::Label::new(Some("Terminal id"));
        l1.set_xalign(0.0);
        box_.append(&l1);
        box_.append(&id_entry);

        let l_st = gtk::Label::new(Some("Caption / status badge"));
        l_st.set_xalign(0.0);
        box_.append(&l_st);
        box_.append(&status_entry);

        let l2 = gtk::Label::new(Some("Theme"));
        l2.set_xalign(0.0);
        box_.append(&l2);
        box_.append(&theme_combo);

        dialog.set_extra_child(Some(&box_));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("save", "Save");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");

        let weak = WindowWeak::from(self);
        let term_c = term.clone();
        dialog.connect_response(None, move |_, resp| {
            if resp != "save" {
                return;
            }
            let Some(w) = weak.upgrade() else { return };
            let new_id = id_entry.text().trim().to_string();
            let old_id = term_c.id();
            if !new_id.is_empty() && new_id != old_id {
                if let Some(existing) = w.terminals.borrow().get(&new_id) {
                    if !Rc::ptr_eq(existing, &term_c) {
                        w.error_dialog(
                            "Duplicate terminal id",
                            &format!("Another terminal already uses “{new_id}”."),
                        );
                        return;
                    }
                }
                w.terminals.borrow_mut().remove(&old_id);
                term_c.set_id(&new_id);
                w.terminals.borrow_mut().insert(new_id, term_c.clone());
            }
            term_c.set_status_caption(&status_entry.text());
            let idx = theme_combo.selected() as usize;
            let chosen_theme = theme_values.get(idx).cloned().unwrap_or_default();
            term_c.set_theme_override(&chosen_theme);
            term_c.apply_config(&w.config.borrow());
            for layout in w.layouts.borrow().iter() {
                for tidx in 0..layout.tab_count() {
                    w.apply_pane_chrome_for_tab(layout, tidx);
                }
            }
            w.relabel_tab_of(&term_c);
        });

        dialog.present(Some(&self.root));
    }

    // -- layout documents ------------------------------------------------
    pub fn snapshot_running_layout(&self, layout: &Rc<RunningLayout>) -> Value {
        let mut trees = Vec::new();
        let mut titles = Vec::new();
        {
            let tabs = layout.tabs.borrow();
            let terminals = self.terminals.borrow();
            for tab in tabs.iter() {
                let root = tab
                    .content
                    .first_child()
                    .map(|child| serialize_tree(&child, &terminals))
                    .unwrap_or(Value::Null);
                trees.push(root);
                titles.push(tab.fixed_title.borrow().clone());
            }
        }
        let (width, height) = (self.root.width() as i64, self.root.height() as i64);
        let mut document = choab_core::layouts::document_from_state(
            &layout.name.borrow(),
            &trees,
            "ask",
            Some((width.max(600), height.max(400))),
            Some(self.sidebar_width() as i64),
        );
        if let Some(array) = document["tabs"].as_array_mut() {
            for (index, fixed) in titles.into_iter().enumerate() {
                if let (Some(title), Some(entry)) = (fixed, array.get_mut(index)) {
                    entry["title"] = Value::String(title);
                }
            }
        }
        document
    }

    pub fn snapshot_layout(&self) -> Value {
        if let Some(layout) = self.active_layout() {
            self.snapshot_running_layout(&layout)
        } else {
            choab_core::layouts::document_from_state("layout", &[], "ask", None, None)
        }
    }

    pub fn load_document_with(
        self: &Rc<Self>,
        document: &Value,
        mode: Option<&str>,
        name_override: Option<&str>,
        path: Option<PathBuf>,
    ) -> Rc<RunningLayout> {
        let doc = choab_core::layouts::normalise(document);
        let effective_mode = match mode {
            Some("ask") | None => None,
            other => other,
        };
        let resolved = choab_core::layouts::state_from_document(&doc, effective_mode);
        let is_pending =
            matches!(mode, None | Some("ask")) && choab_core::layouts::has_commands(&doc);
        let mut state = resolved.clone();
        if is_pending {
            if let Some(tabs) = state.get_mut("tabs").and_then(Value::as_array_mut) {
                choab_core::layouts::mark_pending(tabs);
            }
        }

        if doc.get("window").is_some() {
            if let Some(size) = state.get("size").and_then(Value::as_array) {
                let w = size.first().and_then(Value::as_i64).unwrap_or(1150) as i32;
                let h = size.get(1).and_then(Value::as_i64).unwrap_or(740) as i32;
                self.root.set_default_size(w, h);
            }
            if let Some(sb) = state.get("sidebar").and_then(Value::as_i64) {
                if sb > 0 {
                    self.set_sidebar_width(sb as i32);
                }
            }
        }

        let layout_name = name_override
            .or_else(|| doc.get("name").and_then(Value::as_str))
            .unwrap_or("layout");
        let layout = self.add_layout(layout_name, path, Some(doc.clone()));

        let titles: Vec<Option<String>> = doc
            .get("tabs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|t| {
                        t.get("title")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let spawner = self.spawner();
        if let Some(tabs) = state.get("tabs").and_then(Value::as_array).cloned() {
            for (index, tree) in tabs.into_iter().enumerate() {
                let (root, terms) = build_tree(&tree, &spawner, true);
                for term in &terms {
                    self.register_terminal(term);
                }
                let title = titles.get(index).cloned().flatten();
                if let Some(root) = root {
                    self.add_tab_into(&layout, root, terms, title, index == 0);
                }
            }
        }

        if is_pending {
            let wanted: Vec<(String, String)> = resolved
                .get("tabs")
                .and_then(Value::as_array)
                .map(|tabs| {
                    tabs.iter()
                        .flat_map(collect_terminal_commands)
                        .collect()
                })
                .unwrap_or_default();
            let all_terms = layout.terminals();
            let mut pending_list = Vec::new();
            for (idx, term) in all_terms.into_iter().enumerate() {
                if let Some((cmd, m)) = wanted.get(idx) {
                    if !cmd.trim().is_empty() {
                        *term.command.borrow_mut() = cmd.clone();
                        pending_list.push(PendingCommand {
                            terminal: term,
                            command: cmd.clone(),
                            mode: m.clone(),
                        });
                    }
                }
            }
            *layout.pending.borrow_mut() = pending_list;
        }

        self.view_stack.set_visible_child_name("layouts");
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        if !layout.pending.borrow().is_empty() && self.active_layout_id.get() == layout.id {
            let weak = WindowWeak::from(self);
            let lid = layout.id;
            glib::idle_add_local_once(move || {
                if let Some(w) = weak.upgrade() {
                    w.ask_pending_commands(lid);
                }
            });
        }
        layout
    }

    pub fn load_document(self: &Rc<Self>, document: &Value, mode: Option<&str>) {
        self.load_document_with(document, mode, None, None);
    }

    fn ask_pending_commands(self: &Rc<Self>, layout_id: usize) {
        if self.command_dialog_open.get() || self.active_layout_id.get() != layout_id {
            return;
        }
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let described = layout.pending_descriptions();
        if described.is_empty() {
            return;
        }
        let mut shown: Vec<String> = described
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, t)| format!("    {}. {t}", i + 1))
            .collect();
        if described.len() > 6 {
            shown.push(format!("    … and {} more", described.len() - 6));
        }
        let count = described.len();
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Commands in “{}”", layout.name.borrow()))
            .body(format!(
                "{count} command{} written in this layout:\n\n{}\n\nRun them, type them at the prompt without pressing Enter, or just leave the shells alone.",
                if count == 1 { " is" } else { "s are" },
                shown.join("\n")
            ))
            .build();
        dialog.add_response("later", "Later");
        dialog.add_response("skip", "Just Shells");
        dialog.add_response("type", "Type All");
        dialog.add_response("run", "Run All");
        dialog.add_response("as-written", "As Written");
        dialog.set_response_appearance("as-written", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("as-written"));
        dialog.set_close_response("later");

        self.command_dialog_open.set(true);
        let weak = WindowWeak::from(self);
        dialog.connect_response(None, move |_, resp| {
            let Some(w) = weak.upgrade() else { return };
            w.command_dialog_open.set(false);
            if matches!(resp, "as-written" | "run" | "type" | "skip") {
                layout.resolve_pending(resp);
                w.refresh_layouts_sidebar();
            }
        });
        dialog.present(Some(&self.root));
    }

    pub fn open_layout(self: &Rc<Self>, path: &Path) {
        match choab_core::layouts::read_file(path) {
            Ok(document) => {
                self.ask_layout_mode(document, Some(path.to_path_buf()));
            }
            Err(err) => self.error_dialog("Layout problem", &err.to_string()),
        }
    }

    fn ask_layout_mode(self: &Rc<Self>, document: Value, path: Option<PathBuf>) {
        let name = document
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("layout");
        let commands = choab_core::layouts::has_commands(&document);
        let body = format!(
            "It joins the running layouts in the sidebar; the other layouts keep running. {}",
            if commands {
                "Its commands are asked about when you open it."
            } else {
                "It has no commands."
            }
        );
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Add “{name}” to this window?"))
            .body(body)
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("window", "New Window");
        dialog.add_response("edit", "Edit First");
        dialog.add_response("add", "Add to Window");
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");

        let weak = WindowWeak::from(self);
        dialog.connect_response(None, move |_, resp| {
            let Some(w) = weak.upgrade() else { return };
            match resp {
                "edit" => w.edit_document(Some(document.clone())),
                "window" => {
                    let nw = w.open_new_window(None, true);
                    nw.load_document_with(&document, None, None, path.clone());
                }
                "add" => {
                    w.load_document_with(&document, None, None, path.clone());
                }
                _ => {}
            }
        });
        dialog.present(Some(&self.root));
    }

    pub fn choose_layout(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open layout").build();
        let dir = choab_core::layouts::default_dir();
        let _ = std::fs::create_dir_all(&dir);
        dialog.set_initial_folder(Some(&gio::File::for_path(&dir)));
        let weak = WindowWeak::from(self);
        dialog.open(Some(&self.root), None::<&gio::Cancellable>, move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            if let Some(window) = weak.upgrade() {
                window.open_layout(&path);
            }
        });
    }

    pub fn save_layout_by_id(self: &Rc<Self>, layout_id: Option<usize>) {
        let target = layout_id
            .and_then(|id| self.layouts.borrow().iter().find(|l| l.id == id).cloned())
            .or_else(|| self.active_layout());
        let Some(target) = target else { return };

        let dialog = gtk::FileDialog::builder().title("Save layout as").build();
        let dir = choab_core::layouts::default_dir();
        let _ = std::fs::create_dir_all(&dir);
        dialog.set_initial_folder(Some(&gio::File::for_path(&dir)));
        let init_name = target.name.borrow().replace(' ', "-");
        dialog.set_initial_name(Some(&format!("{init_name}.json")));
        let weak = WindowWeak::from(self);
        dialog.save(Some(&self.root), None::<&gio::Cancellable>, move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            let Some(window) = weak.upgrade() else { return };
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "layout".into());
            let mut document = window.snapshot_running_layout(&target);
            document["name"] = name.clone().into();
            match choab_core::layouts::write_file(&path, &document) {
                Ok(()) => {
                    *target.name.borrow_mut() = name;
                    *target.path.borrow_mut() = Some(path);
                    window.refresh_layouts_sidebar();
                }
                Err(err) => window.error_dialog("Cannot write layout", &err.to_string()),
            }
        });
    }

    pub fn edit_layout_by_id(self: &Rc<Self>, layout_id: usize) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let mut doc = self.snapshot_running_layout(&layout);
        doc["name"] = Value::String(layout.name.borrow().clone());
        self.edit_document(Some(doc));
    }

    pub fn edit_current_layout(self: &Rc<Self>) {
        if let Some(layout) = self.active_layout() {
            self.edit_layout_by_id(layout.id);
        } else {
            self.edit_document(None);
        }
    }

    pub fn edit_document(self: &Rc<Self>, document: Option<Value>) {
        let weak = WindowWeak::from(self);
        show_layout_editor(
            &self.root,
            self.config.clone(),
            document,
            Rc::new(move |doc, mode| {
                if let Some(w) = weak.upgrade() {
                    w.load_document(&doc, Some(&mode));
                }
            }),
        );
    }

    // -- workspaces ------------------------------------------------------
    pub fn save_workspace_as(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::builder()
            .heading("Save layout as workspace")
            .body("Tabs, panes, folders and commands are saved together, so you can reopen this arrangement later.")
            .build();
        let entry = gtk::Entry::builder()
            .placeholder_text("e.g. dev-web")
            .margin_top(6)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("save", "Save");
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        {
            let weak = WindowWeak::from(self);
            dialog.connect_response(None, move |_dialog, response| {
                if response != "save" {
                    return;
                }
                let Some(window) = weak.upgrade() else { return };
                let name = entry.text().trim().to_string();
                if name.is_empty() {
                    return;
                }
                let document = window.snapshot_layout();
                let trees: Vec<Value> = document["tabs"]
                    .as_array()
                    .map(|tabs| {
                        tabs.iter()
                            .map(|tab| tab.get("layout").cloned().unwrap_or(Value::Null))
                            .collect()
                    })
                    .unwrap_or_default();
                window
                    .config
                    .borrow_mut()
                    .save_workspace(&name, Value::Array(trees));
                window.refresh_layouts_sidebar();
                window.view_stack.set_visible_child_name("layouts");
            });
        }
        dialog.present(Some(&self.root));
    }

    pub fn open_workspace(self: &Rc<Self>, name: &str) {
        let entry = self.config.borrow().workspaces().get(name).cloned();
        let Some(entry) = entry else { return };
        let trees = entry
            .get("tabs")
            .and_then(Value::as_array)
            .cloned()
            .or_else(|| entry.get("tree").cloned().map(|t| vec![t]))
            .unwrap_or_default();
        if trees.is_empty() {
            return;
        }
        let document = json!({
            "format": choab_core::layouts::FORMAT,
            "version": 1,
            "name": name,
            "commands": "ask",
            "tabs": trees
                .iter()
                .enumerate()
                .map(|(index, tree)| json!({
                    "title": format!("tab {}", index + 1),
                    "layout": tree,
                }))
                .collect::<Vec<_>>(),
        });
        self.load_document_with(&document, None, Some(name), None);
    }

    pub fn delete_workspace(&self, name: &str) {
        self.config.borrow_mut().delete_workspace(name);
        self.refresh_layouts_sidebar();
    }

    // -- session ---------------------------------------------------------
    pub fn serialize_session(&self) -> Value {
        let active_id = self.active_layout_id.get();
        let mut active_idx = 0usize;
        let mut entries = Vec::new();
        for (i, layout) in self.layouts.borrow().iter().enumerate() {
            if layout.id == active_id {
                active_idx = i;
            }
            entries.push(json!({
                "name": layout.name.borrow().clone(),
                "path": layout.path.borrow().as_ref().map(|p| p.to_string_lossy().to_string()),
                "document": self.snapshot_running_layout(layout),
            }));
        }
        json!({
            "layouts": entries,
            "active": active_idx,
            "size": [self.root.width().max(600), self.root.height().max(400)],
            "sidebar": self.sidebar_width(),
        })
    }

    pub fn save_session(&self) {
        if !self.config.borrow().get_bool("restore-session") {
            return;
        }
        let windows = WINDOWS.with(|windows| {
            windows
                .borrow()
                .iter()
                .filter(|w| !w.layouts.borrow().is_empty())
                .map(|window| window.serialize_session())
                .collect::<Vec<_>>()
        });
        if !windows.is_empty() {
            self.config
                .borrow_mut()
                .store_session(Value::Array(windows));
        }
    }

    pub fn restore_session(self: &Rc<Self>, state: &Value) {
        if let Some(size) = state.get("size").and_then(Value::as_array) {
            let width = size.first().and_then(Value::as_i64).unwrap_or(1150);
            let height = size.get(1).and_then(Value::as_i64).unwrap_or(740);
            self.root.set_default_size(width as i32, height as i32);
        }
        if let Some(sb) = state.get("sidebar").and_then(Value::as_i64) {
            if sb > 0 {
                self.set_sidebar_width(sb as i32);
            }
        }
        let entries = state
            .get("layouts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut restored_ids = Vec::new();
        for entry in entries {
            let Some(document) = entry.get("document") else {
                continue;
            };
            if document
                .get("tabs")
                .and_then(Value::as_array)
                .is_some_and(|tabs| !tabs.is_empty())
            {
                let mode = if choab_core::layouts::has_commands(document) {
                    None
                } else {
                    Some("skip")
                };
                let name = entry.get("name").and_then(Value::as_str);
                let path = entry
                    .get("path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from);
                let layout = self.load_document_with(document, mode, name, path);
                restored_ids.push(layout.id);
            }
        }
        if restored_ids.is_empty() {
            self.new_tab(None);
        } else {
            let active = state
                .get("active")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            if let Some(&id) = restored_ids.get(active) {
                self.activate_layout_by_id(id, true);
            }
        }
    }

    // -- apply settings --------------------------------------------------
    pub fn apply_settings(&self, changed: &str) {
        if matches!(changed, "theme" | "header-style" | "") {
            crate::apply_theme_with_config(&self.config.borrow());
        }
        if matches!(changed, "opacity" | "") {
            let opacity = self.config.borrow().get_f64("opacity").clamp(0.5, 1.0);
            self.root.set_opacity(opacity);
        }
        if matches!(changed, "tab-style" | "") {
            let style = self.config.borrow().get_str("tab-style");
            for layout in self.layouts.borrow().iter() {
                layout.strip.set_style(&style);
            }
        }
        if matches!(changed, "dim-unfocused" | "pane-headers" | "pane-gap" | "") {
            for layout in self.layouts.borrow().iter() {
                for idx in 0..layout.tab_count() {
                    self.apply_pane_chrome_for_tab(layout, idx);
                }
            }
        }
        if matches!(changed, "show-sidebar" | "") {
            let show = self.config.borrow().get_bool("show-sidebar");
            self.show_sidebar(show, false);
        }
        if matches!(changed, "sidebar-width" | "") {
            self.apply_sidebar_width();
        }
        if matches!(changed, "show-hidden" | "") {
            let cur = self.files_page.current_folder();
            self.files_page.load(&cur);
        }
        let cfg = self.config.borrow();
        for term in self.terminals.borrow().values() {
            term.apply_config(&cfg);
        }
        drop(cfg);
        self.update_statusbar();
        self.update_workflow_bar();
    }

    // -- actions & shortcuts ---------------------------------------------
    fn install_actions(self: &Rc<Self>) {
        let add = |name: &str, cb: Box<dyn Fn(&Rc<Window>)>| {
            let action = gio::SimpleAction::new(name, None);
            let weak = WindowWeak::from(self);
            action.connect_activate(move |_, _| {
                if let Some(w) = weak.upgrade() {
                    cb(&w);
                }
            });
            self.root.add_action(&action);
        };

        add("new-tab", Box::new(|w| w.new_tab(None)));
        add(
            "new-window",
            Box::new(|w| {
                w.open_new_window(None, false);
            }),
        );
        add("close-tab", Box::new(|w| w.close_focused_pane()));
        add(
            "split-right",
            Box::new(|w| w.split(gtk::Orientation::Horizontal)),
        );
        add(
            "split-down",
            Box::new(|w| w.split(gtk::Orientation::Vertical)),
        );
        add("pane-next", Box::new(|w| w.focus_pane(1)));
        add("pane-prev", Box::new(|w| w.focus_pane(-1)));
        add("tab-next", Box::new(|w| w.cycle_tab(1)));
        add("tab-prev", Box::new(|w| w.cycle_tab(-1)));
        add("layout-next", Box::new(|w| w.cycle_layout(1)));
        add("layout-prev", Box::new(|w| w.cycle_layout(-1)));
        add(
            "layout-new",
            Box::new(|w| {
                w.new_empty_layout();
            }),
        );
        add("layout-open", Box::new(|w| w.choose_layout()));
        add("layout-save", Box::new(|w| w.save_layout_by_id(None)));
        add("layout-edit", Box::new(|w| w.edit_current_layout()));
        add(
            "demo-workflow",
            Box::new(|w| w.launch_demo_subagent_workflow()),
        );
        add(
            "layout-close",
            Box::new(|w| {
                if let Some(l) = w.active_layout() {
                    w.remove_layout_by_id(l.id, true);
                }
            }),
        );
        add(
            "copy",
            Box::new(|w| {
                if let Some(term) = w.active_layout().and_then(|l| l.focused_terminal()) {
                    term.copy_text();
                }
            }),
        );
        add(
            "paste",
            Box::new(|w| {
                if let Some(term) = w.active_layout().and_then(|l| l.focused_terminal()) {
                    term.paste_text();
                }
            }),
        );
        add("zoom-in", Box::new(|w| w.zoom(1)));
        add("zoom-out", Box::new(|w| w.zoom(-1)));
        add("zoom-reset", Box::new(|w| w.zoom(0)));
        add(
            "toggle-sidebar",
            Box::new(|w| w.show_sidebar(!w.sidebar_visible.get(), true)),
        );
        add("save-workspace", Box::new(|w| w.save_workspace_as()));
        add("preferences", Box::new(|w| w.open_preferences()));
        add("shortcuts", Box::new(|w| w.show_shortcuts()));
        add("about", Box::new(|w| w.show_about()));
        add(
            "focus-files",
            Box::new(|w| w.view_stack.set_visible_child_name("files")),
        );
        add(
            "layouts-page",
            Box::new(|w| w.view_stack.set_visible_child_name("layouts")),
        );
        add("dir-up", Box::new(|w| w.files_page.go_up()));
        add("dir-home", Box::new(|w| w.files_page.go_home()));
        add(
            "new-tab-here",
            Box::new(|w| w.new_tab(Some(w.files_page.current_folder()))),
        );
        add(
            "new-window-here",
            Box::new(|w| {
                w.open_new_window(Some(w.files_page.current_folder()), false);
            }),
        );
        add(
            "toggle-hidden",
            Box::new(|w| {
                let cur = w.files_page.show_hidden_check.is_active();
                w.files_page.show_hidden_check.set_active(!cur);
            }),
        );
        add(
            "sidebar-third",
            Box::new(|w| w.set_sidebar_ratio(1.0 / 3.0)),
        );
        add(
            "sidebar-two-thirds",
            Box::new(|w| w.set_sidebar_ratio(2.0 / 3.0)),
        );
        add("sidebar-narrow", Box::new(|w| w.set_sidebar_width(173)));
        add("close-window", Box::new(|w| w.root.close()));
    }

    fn install_accels(&self) {
        let Some(app) = self.root.application() else {
            return;
        };
        let accels: &[(&str, &[&str])] = &[
            ("win.new-tab", &["<Control><Shift>t"]),
            ("win.new-window", &["<Control><Shift>n"]),
            ("win.close-tab", &["<Control><Shift>w"]),
            ("win.split-right", &["<Control><Shift>d"]),
            ("win.split-down", &["<Control><Shift>e"]),
            ("win.pane-next", &["<Control><Alt>Right"]),
            ("win.pane-prev", &["<Control><Alt>Left"]),
            ("win.tab-next", &["<Control>Page_Down"]),
            ("win.tab-prev", &["<Control>Page_Up"]),
            ("win.layout-next", &["<Control><Alt>Page_Down"]),
            ("win.layout-prev", &["<Control><Alt>Page_Up"]),
            ("win.layout-new", &["<Control><Shift>l"]),
            ("win.layout-close", &["<Control><Shift>q"]),
            ("win.copy", &["<Control><Shift>c"]),
            ("win.paste", &["<Control><Shift>v"]),
            ("win.zoom-in", &["<Control>plus", "<Control>equal"]),
            ("win.zoom-out", &["<Control>minus"]),
            ("win.zoom-reset", &["<Control>0"]),
            ("win.toggle-sidebar", &["F9"]),
            ("win.save-workspace", &["<Control><Shift>s"]),
            ("win.preferences", &["<Control>comma"]),
            ("win.shortcuts", &["<Control>question"]),
            ("win.focus-files", &["<Control><Shift>f"]),
            ("win.dir-up", &["<Alt>Up"]),
            ("win.dir-home", &["<Alt>Home"]),
        ];
        for (action, keys) in accels {
            app.set_accels_for_action(action, keys);
        }
    }

    pub fn open_preferences(self: &Rc<Self>) {
        show_preferences(
            &self.root,
            self.config.clone(),
            Rc::new(move |changed| {
                for w in live_windows() {
                    w.apply_settings(changed);
                }
            }),
        );
    }

    pub fn show_shortcuts(&self) {
        let dialog = adw::PreferencesDialog::builder()
            .title("Keyboard Shortcuts")
            .build();
        for (title, rows) in SHORTCUTS {
            let page = adw::PreferencesPage::new();
            let group = adw::PreferencesGroup::builder().title(*title).build();
            page.add(&group);
            for (label, accel) in *rows {
                let row = adw::ActionRow::builder().title(*label).build();
                let keycap = gtk::Label::new(Some(*accel));
                keycap.add_css_class("keycap");
                keycap.add_css_class("dim-label");
                keycap.set_valign(gtk::Align::Center);
                row.add_suffix(&keycap);
                group.add(&row);
            }
            dialog.add(&page);
        }
        dialog.present(Some(&self.root));
    }

    pub fn show_about(&self) {
        let about = adw::AboutDialog::builder()
            .application_name(format!(
                "{} — terminals and workspaces",
                choab_core::config::APP_NAME
            ))
            .application_icon("utilities-terminal")
            .version(choab_core::config::VERSION)
            .developer_name("built together with pi")
            .comments(
                "A native cross-platform terminal with a folder browser, saved layouts, split panes, theme editor and subagent relay.",
            )
            .license_type(gtk::License::MitX11)
            .build();
        about.present(Some(&self.root));
    }

    pub fn error_dialog(&self, heading: &str, body: &str) {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .build();
        dialog.add_response("ok", "OK");
        dialog.present(Some(&self.root));
    }
}

fn collect_terminal_commands(node: &Value) -> Vec<(String, String)> {
    if node.get("type").and_then(Value::as_str) == Some("split") {
        let mut out = node
            .get("a")
            .map(collect_terminal_commands)
            .unwrap_or_default();
        out.extend(
            node.get("b")
                .map(collect_terminal_commands)
                .unwrap_or_default(),
        );
        return out;
    }
    let cmd = node
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mode = node
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("run")
        .to_string();
    vec![(cmd, mode)]
}

fn build_split_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Split Right"), Some("win.split-right"));
    menu.append(Some("Split Down"), Some("win.split-down"));
    menu.append(Some("Close Pane"), Some("win.close-tab"));
    menu
}

fn build_main_menu() -> gio::Menu {
    let menu = gio::Menu::new();

    let s1 = gio::Menu::new();
    s1.append(Some("New Tab"), Some("win.new-tab"));
    s1.append(Some("New Window"), Some("win.new-window"));
    s1.append(Some("Save Layout as Workspace…"), Some("win.save-workspace"));
    menu.append_section(None, &s1);

    let s2 = gio::Menu::new();
    s2.append(Some("Open Layout File…"), Some("win.layout-open"));
    s2.append(Some("New Layout"), Some("win.layout-new"));
    s2.append(
        Some("Launch Subagent Workflow Demo"),
        Some("win.demo-workflow"),
    );
    s2.append(Some("Save Layout to File…"), Some("win.layout-save"));
    s2.append(Some("Edit This Layout…"), Some("win.layout-edit"));
    s2.append(Some("Close This Layout"), Some("win.layout-close"));
    menu.append_section(None, &s2);

    let s3 = gio::Menu::new();
    s3.append(Some("Copy"), Some("win.copy"));
    s3.append(Some("Paste"), Some("win.paste"));
    s3.append(Some("Preferences"), Some("win.preferences"));
    s3.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
    s3.append(Some("About Choab Terminal"), Some("win.about"));
    menu.append_section(None, &s3);

    menu
}

fn build_sidebar_menu() -> gio::Menu {
    let menu = gio::Menu::new();

    let s1 = gio::Menu::new();
    s1.append(Some("New Terminal Here"), Some("win.new-tab-here"));
    s1.append(Some("New Window Here"), Some("win.new-window-here"));
    s1.append(Some("Parent Folder"), Some("win.dir-up"));
    s1.append(Some("Home"), Some("win.dir-home"));
    s1.append(Some("Show Hidden Folders"), Some("win.toggle-hidden"));
    menu.append_section(None, &s1);

    let widths = gio::Menu::new();
    widths.append(Some("Sidebar: 1/3 of the window"), Some("win.sidebar-third"));
    widths.append(
        Some("Sidebar: 2/3 of the window"),
        Some("win.sidebar-two-thirds"),
    );
    widths.append(
        Some("Sidebar: narrow (173 px)"),
        Some("win.sidebar-narrow"),
    );
    menu.append_section(None, &widths);

    let layouts_menu = gio::Menu::new();
    layouts_menu.append(Some("Show Running Layouts"), Some("win.layouts-page"));
    layouts_menu.append(Some("New Layout"), Some("win.layout-new"));
    menu.append_section(None, &layouts_menu);

    menu
}

enum Slot {
    Paned(gtk::Widget, bool),
    Box(gtk::Widget),
}

/// Weak handle to a Window (breaks Rc cycles inside callbacks).
#[derive(Clone)]
pub struct WindowWeak(Weak<Window>);

impl WindowWeak {
    fn from(window: &Rc<Window>) -> WindowWeak {
        WindowWeak(Rc::downgrade(window))
    }
    fn upgrade(&self) -> Option<Rc<Window>> {
        self.0.upgrade()
    }
}

// Keep strong `Rc<Window>` handles for all open windows so `WindowWeak::upgrade()`
// always succeeds while a window is alive, and drop the `Rc<Window>` when closed.
thread_local! {
    pub static WINDOWS: RefCell<Vec<Rc<Window>>> = const { RefCell::new(Vec::new()) };
}

pub fn register_window(window: &Rc<Window>) {
    WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        if !windows.iter().any(|w| Rc::ptr_eq(w, window)) {
            windows.push(window.clone());
        }
    });
}

pub fn unregister_window(window: &Rc<Window>) {
    WINDOWS.with(|windows| {
        windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, window));
    });
}

pub fn live_windows() -> Vec<Rc<Window>> {
    WINDOWS.with(|windows| windows.borrow().clone())
}
