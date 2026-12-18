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

use crate::browser::{
    summarize_layout_document, FileBrowser, LayoutSummary, RecentLayoutSummary, RunningLayoutList,
    WorkspaceSummary,
};
use crate::editor::show_layout_editor;
use crate::panes::{infer_tab_has_brain, spawn_tab_terminals, Spawner};
use crate::prefs::show_preferences;
use crate::segmented::Segmented;
use crate::tabstrip::{Tab, TabStrip};
use crate::terminal::{pretty_path, DropEdge, MarkerKind, TermAction, TerminalWidget};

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
            ("Add pane / split right", "Ctrl+Shift+D"),
            ("Add pane / split below", "Ctrl+Shift+E"),
            ("Toggle Brain panel (Terminals Only)", "Ctrl+Shift+B"),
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
            ("Copy / paste", "Ctrl+Shift+C / V (or Ctrl+Insert / Shift+Insert)"),
            ("Select text inside a full-screen TUI", "Shift + drag (plain drag goes to the app)"),
            ("Preferences", "Ctrl+,"),
            ("Keyboard shortcuts", "Ctrl+?"),
            ("Quit", "Ctrl+Q"),
        ],
    ),
];

#[derive(Default, Debug, Clone)]
pub struct PaneOrigin {
    pub pane_id: Option<String>,
    pub tab_id: Option<usize>,
}

impl PaneOrigin {
    pub fn is_empty(&self) -> bool {
        self.pane_id
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
            && self.tab_id.is_none()
    }
}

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
    page_toggle: Segmented,
    pub files_page: Rc<FileBrowser>,
    pub layouts_page: Rc<RunningLayoutList>,
    workflow_bar: gtk::Box,
    wf_agents_box: gtk::Box,
    wf_steps_box: gtk::Box,
    active_workflow_step: RefCell<Option<String>>,
    next_mark_seq: Cell<usize>,
    statusbar: gtk::Box,
    sb_layout_label: gtk::Label,
    sb_counts_label: gtk::Label,
    sb_term_btn: gtk::Button,
    sb_cwd_btn: gtk::Button,
    sb_mode_btn: gtk::Button,
    sb_model_label: gtk::Label,
    sb_theme_label: gtk::Label,
    sb_zoom_btn: gtk::Button,
    /// every live terminal in this window, by its stable id
    terminals: Rc<RefCell<HashMap<String, Rc<TerminalWidget>>>>,
    next_tab_id: Cell<usize>,
    next_term_id: Rc<RefCell<usize>>,
    removing_layout: Cell<bool>,
    command_dialog_open: Cell<bool>,
    /// Set once the user accepted the quit confirmation, so the close request
    /// is allowed through on the second pass.
    pub quit_confirmed: Cell<bool>,
}

impl Window {
    pub fn new(
        app: &adw::Application,
        config: Rc<RefCell<choab_core::config::Config>>,
    ) -> Rc<Window> {
        let root = adw::ApplicationWindow::builder()
            .application(app)
            .title(choab_core::config::APP_NAME)
            .icon_name("choab-terminal")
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
            .icon_name("choab-sidebar-symbolic")
            .tooltip_text("Show or hide the sidebar (F9)")
            .valign(gtk::Align::Center)
            .build();
        sidebar_toggle.add_css_class("grove-sidebar-toggle");
        sidebar_toggle.add_css_class("grove-icon-btn");
        content_header.pack_start(&sidebar_toggle);
        content_header.pack_start(&titles);

        let menu_button = gtk::MenuButton::builder()
            .icon_name("choab-menu-symbolic")
            .tooltip_text("Main menu")
            .valign(gtk::Align::Center)
            .menu_model(&build_main_menu())
            .build();
        menu_button.add_css_class("grove-icon-btn");
        content_header.pack_end(&menu_button);

        let prefs_button = gtk::Button::builder()
            .icon_name("choab-settings-symbolic")
            .tooltip_text("Preferences & Theme Editor (Ctrl+,)")
            .valign(gtk::Align::Center)
            .action_name("win.preferences")
            .build();
        prefs_button.add_css_class("grove-icon-btn");
        content_header.pack_end(&prefs_button);

        let builder_button = gtk::Button::builder()
            .icon_name("choab-layouts-symbolic")
            .tooltip_text("Visual Layout Builder")
            .valign(gtk::Align::Center)
            .action_name("win.layout-edit")
            .build();
        builder_button.add_css_class("grove-icon-btn");
        content_header.pack_end(&builder_button);

        let split_button = gtk::MenuButton::builder()
            .icon_name("choab-split-right-symbolic")
            .tooltip_text("Split the focused pane")
            .valign(gtk::Align::Center)
            .menu_model(&build_split_menu())
            .build();
        split_button.add_css_class("grove-icon-btn");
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

        let sb_mode_btn = gtk::Button::with_label("Terminals");
        sb_mode_btn.add_css_class("flat");
        sb_mode_btn.add_css_class("grove-status-pill");
        sb_mode_btn.set_tooltip_text(Some(
            "Workspace layout mode — click to toggle between Terminals Only (No Brain) and Brain + Sub-Agents (Ctrl+Shift+B)",
        ));
        statusbar.append(&sb_mode_btn);

        let sb_model_btn = gtk::MenuButton::builder()
            .valign(gtk::Align::Center)
            .tooltip_text("Agent model routing & task presets (Auto / Pi Default / Manual)")
            .build();
        sb_model_btn.add_css_class("flat");
        sb_model_btn.add_css_class("grove-status-pill");
        let sb_model_inner = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        let sb_model_label = gtk::Label::new(Some("Models: Auto"));
        sb_model_inner.append(&sb_model_label);
        sb_model_btn.set_child(Some(&sb_model_inner));
        statusbar.append(&sb_model_btn);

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
        let page_toggle = Segmented::new(&[
            ("files", "choab-files-symbolic", "Files"),
            ("layouts", "choab-layouts-symbolic", "Running layouts"),
        ]);

        let sidebar_header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .title_widget(page_toggle.widget())
            .build();

        let sidebar_menu_btn = gtk::MenuButton::builder()
            .icon_name("choab-menu-symbolic")
            .tooltip_text("Sidebar actions")
            .menu_model(&build_sidebar_menu())
            .build();
        sidebar_header.pack_end(&sidebar_menu_btn);

        let new_here = gtk::Button::builder()
            .icon_name("choab-terminal-symbolic")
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
                Rc::new(move || {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.clear_recent_layouts();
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
                Rc::new(move |path| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.delete_saved_layout_file(&path);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |dir| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.reveal_folder_in_sidebar(&dir);
                    }
                })
            },
            {
                let h = holder.clone();
                Rc::new(move |dir| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.open_folder_in_file_manager(&dir);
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
            {
                let h = holder.clone();
                Rc::new(move |name, path, doc, running_id| {
                    if let Some(w) = h.borrow().as_ref().and_then(WindowWeak::upgrade) {
                        w.show_layout_info_dialog(&name, path, doc, running_id);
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
        page_toggle.set_active_name(initial_page);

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
            active_workflow_step: RefCell::new(None),
            next_mark_seq: Cell::new(1),
            statusbar,
            sb_layout_label,
            sb_counts_label,
            sb_term_btn: sb_term_btn.clone(),
            sb_cwd_btn: sb_cwd_btn.clone(),
            sb_mode_btn: sb_mode_btn.clone(),
            sb_model_label,
            sb_theme_label,
            sb_zoom_btn: sb_zoom_btn.clone(),
            terminals: Default::default(),
            next_tab_id: Cell::new(0),
            next_term_id: Rc::new(RefCell::new(0)),
            removing_layout: Cell::new(false),
            command_dialog_open: Cell::new(false),
            quit_confirmed: Cell::new(false),
        });

        *holder.borrow_mut() = Some(WindowWeak::from(&window));
        window.wire_sidebar();
        window.wire_workflow_bar(&wf_mark_btn);
        window.wire_statusbar(
            &sb_layout_btn,
            &sb_term_btn,
            &sb_cwd_btn,
            &sb_mode_btn,
            &sb_model_btn,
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
    #[allow(clippy::too_many_arguments)]
    fn wire_statusbar(
        self: &Rc<Self>,
        sb_layout_btn: &gtk::Button,
        sb_term_btn: &gtk::Button,
        sb_cwd_btn: &gtk::Button,
        sb_mode_btn: &gtk::Button,
        sb_model_btn: &gtk::MenuButton,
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
            sb_mode_btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.toggle_active_tab_brain();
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

        // Quick Agent Model Routing & Auto-Mode Popover on the statusbar
        {
            let m_pop = gtk::Popover::new();
            let m_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
            m_box.set_margin_top(10);
            m_box.set_margin_bottom(10);
            m_box.set_margin_start(10);
            m_box.set_margin_end(10);

            let mode_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let mode_lbl = gtk::Label::new(Some("Routing:"));
            mode_lbl.add_css_class("dim-label");
            mode_lbl.add_css_class("caption");
            mode_lbl.set_xalign(0.0);
            mode_lbl.set_width_chars(9);
            mode_row.append(&mode_lbl);
            for (label, val) in [
                ("Auto (Task + Pi)", "auto"),
                ("Pi Default", "pi-default"),
                ("Manual", "manual"),
            ] {
                let btn = gtk::Button::with_label(label);
                btn.add_css_class("flat");
                let weak = WindowWeak::from(self);
                let v = val.to_string();
                let pop = m_pop.clone();
                btn.connect_clicked(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.config
                            .borrow_mut()
                            .set("agent-model-mode", Value::String(v.clone()));
                        for win in live_windows() {
                            win.update_statusbar();
                        }
                    }
                    pop.popdown();
                });
                mode_row.append(&btn);
            }
            m_box.append(&mode_row);

            let add_role_row = |title: &str, key: &'static str| {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let lbl = gtk::Label::new(Some(title));
                lbl.add_css_class("dim-label");
                lbl.add_css_class("caption");
                lbl.set_xalign(0.0);
                lbl.set_width_chars(9);
                row.append(&lbl);
                for (label, val) in [
                    ("Auto", "auto"),
                    ("DeepSeek", "commandcode/deepseek/deepseek-v4.1-flash"),
                    ("Muse", "commandcode/meta/muse-ember"),
                    ("Argon", "antigravity/gemini-4-argon"),
                    ("GLM", "commandcode/z-ai/glm-5.3-flash"),
                ] {
                    let btn = gtk::Button::with_label(label);
                    btn.add_css_class("flat");
                    let weak = WindowWeak::from(self);
                    let v = val.to_string();
                    let pop = m_pop.clone();
                    btn.connect_clicked(move |_| {
                        if let Some(w) = weak.upgrade() {
                            w.config.borrow_mut().set(key, Value::String(v.clone()));
                            for win in live_windows() {
                                win.update_statusbar();
                            }
                        }
                        pop.popdown();
                    });
                    row.append(&btn);
                }
                m_box.append(&row);
            };
            add_role_row("Fast/Dev:", "model-fast");
            add_role_row("UI/Polish:", "model-ui");
            add_role_row("Reasoning:", "model-reasoning");
            add_role_row("Review/QA:", "model-review");

            let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
            m_box.append(&sep);

            let prefs_btn = gtk::Button::with_label("Configure Pi Models & Task Routing…");
            prefs_btn.add_css_class("suggested-action");
            {
                let weak = WindowWeak::from(self);
                let pop = m_pop.clone();
                prefs_btn.connect_clicked(move |_| {
                    pop.popdown();
                    if let Some(w) = weak.upgrade() {
                        w.open_preferences();
                    }
                });
            }
            m_box.append(&prefs_btn);

            m_pop.set_child(Some(&m_box));
            sb_model_btn.set_popover(Some(&m_pop));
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
            self.write_panes_metadata();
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
            let idx = layout.strip.selected();
            let has_brain = layout
                .tabs
                .borrow()
                .get(idx)
                .map(|t| t.has_brain.get())
                .unwrap_or_else(|| self.config.borrow().get_str("workspace-mode") == "brain");
            self.sb_mode_btn
                .set_label(if has_brain { "Brain + Agents" } else { "Terminals Only" });
            if let Some(term) = layout.focused_terminal() {
                let id = term.id();
                self.sb_term_btn
                    .set_label(&format!("#{}", if id.is_empty() { "term" } else { &id }));
                let cwd = term.current_cwd();
                self.sb_cwd_btn.set_label(&pretty_path(&cwd));
            }
        }
        let cfg = self.config.borrow();
        let model_mode = cfg.get_str("agent-model-mode");
        let model_lbl = match model_mode.as_str() {
            "pi-default" => "Models: Pi Default",
            "manual" => "Models: Manual",
            _ => "Models: Auto",
        };
        self.sb_model_label.set_text(model_lbl);
        let theme = choab_core::themes::get(Some(&cfg.get_str("theme")));
        self.sb_theme_label.set_text(&theme.name);
        let scale = (cfg.get_f64("font-scale") * 100.0).round() as i32;
        self.sb_zoom_btn.set_label(&format!("{scale}%"));
        drop(cfg);
        self.write_panes_metadata();
    }

    // -- sidebar ---------------------------------------------------------
    fn wire_sidebar(self: &Rc<Self>) {
        // Two-way sync between page_toggle and view_stack
        {
            let weak = WindowWeak::from(self);
            self.page_toggle.connect_changed(move |name| {
                let Some(w) = weak.upgrade() else { return };
                if w.view_stack.visible_child_name().as_deref() != Some(name) {
                    w.view_stack.set_visible_child_name(name);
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
                            w.page_toggle.set_active_name(&name);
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
            let weak_win5 = WindowWeak::from(self);
            let on_reorder_tab: Rc<dyn Fn(usize, usize)> = Rc::new(move |from_idx, to_idx| {
                if let Some(w) = weak_win5.upgrade() {
                    w.reorder_tab_in_layout(layout_id, from_idx, to_idx);
                }
            });
            let weak_win6 = WindowWeak::from(self);
            let on_drop_pane_on_tab: Rc<dyn Fn(String, Option<usize>)> =
                Rc::new(move |term_id, target_tab_opt| {
                    if let Some(w) = weak_win6.upgrade() {
                        w.move_terminal_to_tab(&term_id, layout_id, target_tab_opt);
                    }
                });
            strip.connect_callbacks(
                on_select,
                on_close,
                on_new,
                on_rename,
                on_reorder_tab,
                on_drop_pane_on_tab,
            );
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
            // When closing a layout from the sidebar/menu, keep the window open with a
            // fresh empty layout so the user can open another saved layout without the app quitting!
            self.new_empty_layout();
            self.save_session();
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
                document: self.snapshot_running_layout(l),
                path: l.path.borrow().clone(),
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
            let (doc_sub, _details) = summarize_layout_document(&doc);
            let updated = entry.get("updated").and_then(Value::as_str).unwrap_or("");
            let subtitle = if updated.is_empty() {
                doc_sub
            } else {
                format!("{doc_sub} · {updated}")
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

        let mut ws_keys: Vec<String> = self
            .config
            .borrow()
            .workspaces()
            .keys()
            .cloned()
            .collect();
        ws_keys.sort();
        let mut workspaces = Vec::new();
        for name in ws_keys {
            if let Some(entry) = self.config.borrow().workspaces().get(&name).cloned() {
                let trees = entry
                    .get("tabs")
                    .and_then(Value::as_array)
                    .cloned()
                    .or_else(|| entry.get("tree").cloned().map(|t| vec![t]))
                    .unwrap_or_default();
                let doc = json!({
                    "format": choab_core::layouts::FORMAT,
                    "version": 1,
                    "name": name,
                    "commands": "ask",
                    "tabs": trees
                        .iter()
                        .enumerate()
                        .map(|(i, tree)| json!({ "title": format!("tab {}", i + 1), "layout": tree }))
                        .collect::<Vec<_>>(),
                });
                let (sub, _) = summarize_layout_document(&doc);
                workspaces.push(WorkspaceSummary {
                    name,
                    subtitle: sub,
                    document: doc,
                });
            }
        }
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
        self.spawn_one_in_tab(cwd, None)
    }

    fn spawn_one_in_tab(
        self: &Rc<Self>,
        cwd: Option<PathBuf>,
        tab_id: Option<usize>,
    ) -> Rc<TerminalWidget> {
        let dir = cwd.unwrap_or_else(|| self.focused_cwd());
        let mut node = json!({
            "type": "term",
            "cwd": dir.to_string_lossy(),
            "command": "",
            "mode": "skip",
        });
        if let (Some(tid), Some(obj)) = (tab_id, node.as_object_mut()) {
            obj.insert("tab_id".into(), json!(tid));
        }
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
                        w.force_close_specific_terminal(&t);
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
                    TermAction::AddSubagent => {
                        if let Some((layout, tab_idx)) = w.find_tab_of_term(&t) {
                            let tid = t.id();
                            w.split_into_tab(&layout, tab_idx, None, true, Some(&tid));
                        } else {
                            w.split(gtk::Orientation::Horizontal);
                        }
                    }
                    TermAction::SplitRight => {
                        w.split(gtk::Orientation::Horizontal);
                    }
                    TermAction::SplitDown => {
                        w.split(gtk::Orientation::Vertical);
                    }
                    TermAction::PromoteToBrain => w.promote_to_brain(&t),
                    TermAction::MoveUp => w.move_pane_within_tab(&t, -1),
                    TermAction::MoveDown => w.move_pane_within_tab(&t, 1),
                    TermAction::MoveToNewTab => {
                        let lid = w.active_layout_id.get();
                        w.move_terminal_to_tab(&t.id(), lid, None);
                    }
                    TermAction::MoveToTabChooser => w.show_move_pane_to_tab_dialog(&t),
                    TermAction::DropPaneOnPane {
                        source_id,
                        target_id,
                        edge,
                    } => {
                        w.handle_pane_drop_on_pane(&source_id, &target_id, edge);
                    }
                    TermAction::StopProcess => {
                        t.send_interrupt();
                    }
                    TermAction::ClosePane => w.close_specific_terminal(&t),
                    TermAction::EditMeta => w.edit_terminal_meta(&t),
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

        // Persist custom card height whenever user drag-resizes or cycles height
        {
            let weak = WindowWeak::from(self);
            let weak_term = Rc::downgrade(term);
            term.connect_height_changed(Rc::new(move |new_h| {
                if let (Some(w), Some(t)) = (weak.upgrade(), weak_term.upgrade()) {
                    let tid = t.id();
                    {
                        let mut cfg = w.config.borrow_mut();
                        cfg.set("subagent-height", json!(new_h));
                        cfg.remember_pane(&tid, None, Some(new_h), None, None);
                    }
                    w.save_session();
                }
            }));
        }
    }

    // -- subagent workflow timeline & synchronized scroll ----------------
    fn wire_workflow_bar(self: &Rc<Self>, wf_mark_btn: &gtk::Button) {
        let weak = WindowWeak::from(self);
        wf_mark_btn.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                let seq = w.next_mark_seq.get();
                w.next_mark_seq.set(seq + 1);
                let step_id = format!("M{seq}");
                w.mark_workflow_step_all(&step_id, &format!("Checkpoint {seq}"), MarkerKind::Task);
            }
        });
    }

    pub fn jump_to_workflow_step(&self, step_id: &str) {
        self.jump_to_workflow_step_for_origin(step_id, &PaneOrigin::default());
    }

    pub fn jump_to_workflow_step_for_origin(&self, step_id: &str, origin: &PaneOrigin) {
        let Some((layout, tab_idx)) = self.resolve_mother_tab(origin).or_else(|| {
            let l = self.active_layout()?;
            let idx = l.strip.selected();
            Some((l, idx))
        }) else {
            return;
        };
        let terms: Vec<Rc<TerminalWidget>> = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let out = tab.terms.borrow().clone();
            out
        };
        if step_id.eq_ignore_ascii_case("live") {
            self.jump_to_live_for_origin(origin);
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
        self.jump_to_live_for_origin(&PaneOrigin::default());
    }

    pub fn jump_to_live_for_origin(&self, origin: &PaneOrigin) {
        let Some((layout, tab_idx)) = self.resolve_mother_tab(origin).or_else(|| {
            let l = self.active_layout()?;
            let idx = l.strip.selected();
            Some((l, idx))
        }) else {
            return;
        };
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
        self.mark_workflow_step_for_origin(step_id, label, kind, &PaneOrigin::default());
    }

    pub fn mark_workflow_step_for_origin(
        &self,
        step_id: &str,
        label: &str,
        kind: MarkerKind,
        origin: &PaneOrigin,
    ) {
        let Some((layout, tab_idx)) = self.resolve_mother_tab(origin).or_else(|| {
            let l = self.active_layout()?;
            let idx = l.strip.selected();
            Some((l, idx))
        }) else {
            return;
        };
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

        let clean_mode = self.config.borrow().get_bool("clean-mode");
        let visible = if clean_mode {
            show_pref && !unique_steps.is_empty()
        } else {
            show_pref && (terms.len() > 1 || !unique_steps.is_empty())
        };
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

    /// Spawn a live 4-pane subagent team (`main`, `api`, `web`, `tests`) and
    /// populate a multi-stage coordinated workflow with synchronized scrollback
    /// checkpoints so the user can test synchronized scrolling and timeline pills.
    pub fn launch_demo_subagent_workflow(self: &Rc<Self>) {
        // Ensure unique IDs if demo was already run
        let prefix = if self.find_terminal("main").is_some() {
            format!("m{}_", self.next_layout_id.get())
        } else {
            String::new()
        };
        let q_id = format!("{prefix}main");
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
                        "title": "principal · write",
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
        // lines so scrolling back in `main` synchronously scrolls `api`, `web`,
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

            q.set_status_caption("principal · 3/3 green");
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
        let upcoming_tab_id = self.next_tab_id.get();
        let term = self.spawn_one_in_tab(cwd, Some(upcoming_tab_id));
        self.add_tab_into(layout, vec![term], None, None, true);
    }

    pub fn toggle_active_tab_brain(self: &Rc<Self>) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let index = layout.strip.selected();
        let next = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(index) else { return };
            let next_val = !tab.has_brain.get();
            tab.set_has_brain(next_val);
            next_val
        };
        self.config.borrow_mut().set(
            "workspace-mode",
            Value::String(if next { "brain" } else { "terminals" }.into()),
        );
        self.apply_pane_chrome_for_tab(&layout, index);
        self.record_layout_in_history(&layout);
        self.save_session();
        self.update_statusbar();
        self.update_workflow_bar();
    }

    pub fn set_active_tab_brain(self: &Rc<Self>, enabled: bool) {
        self.set_tab_brain_for_origin(enabled, &PaneOrigin::default());
    }

    pub fn set_tab_brain_for_origin(self: &Rc<Self>, enabled: bool, origin: &PaneOrigin) {
        self.config.borrow_mut().set(
            "workspace-mode",
            Value::String(if enabled { "brain" } else { "terminals" }.into()),
        );
        let Some((layout, index)) = self.resolve_mother_tab(origin).or_else(|| {
            let l = self.active_layout()?;
            let idx = l.strip.selected();
            Some((l, idx))
        }) else {
            return;
        };
        {
            let tabs = layout.tabs.borrow();
            if let Some(tab) = tabs.get(index) {
                tab.set_has_brain(enabled);
            }
        }
        self.apply_pane_chrome_for_tab(&layout, index);
        self.record_layout_in_history(&layout);
        self.save_session();
        self.update_statusbar();
        self.update_workflow_bar();
        self.write_panes_metadata();
    }

    fn add_tab_into(
        self: &Rc<Self>,
        layout: &Rc<RunningLayout>,
        terms: Vec<Rc<TerminalWidget>>,
        fixed_title: Option<String>,
        has_brain_opt: Option<bool>,
        select: bool,
    ) {
        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        let initial_title = fixed_title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Terminal".to_string());

        let (default_has_brain, default_card_h) = {
            let cfg = self.config.borrow();
            (
                cfg.get_str("workspace-mode") == "brain",
                (cfg.get_i64("subagent-height").max(140) as i32).clamp(140, 1200),
            )
        };
        let initial_has_brain = has_brain_opt.unwrap_or(default_has_brain);

        let weak_win = WindowWeak::from(self);
        let weak_win2 = WindowWeak::from(self);
        let layout_id = layout.id;
        let tab = Tab::new(
            tab_id,
            initial_title,
            fixed_title.filter(|s| !s.is_empty()),
            terms.clone(),
            initial_has_brain,
            default_card_h,
            Rc::new(move || {
                if let Some(w) = weak_win.upgrade() {
                    if let Some((l, idx)) = w.find_tab_by_id(tab_id) {
                        w.split_into_tab(&l, idx, None, false, None);
                    } else {
                        w.split(gtk::Orientation::Horizontal);
                    }
                }
            }),
            Rc::new(move |brain_on| {
                if let Some(w) = weak_win2.upgrade() {
                    w.config.borrow_mut().set(
                        "workspace-mode",
                        Value::String(if brain_on { "brain" } else { "terminals" }.into()),
                    );
                    if let Some((l, idx)) = w.find_tab_by_id(tab_id).or_else(|| {
                        let l = w
                            .layouts
                            .borrow()
                            .iter()
                            .find(|l| l.id == layout_id)
                            .cloned()?;
                        let idx = l.strip.selected();
                        Some((l, idx))
                    }) {
                        if let Some(t) = l.tabs.borrow().get(idx) {
                            t.rearrange_panes();
                        }
                        w.apply_pane_chrome_for_tab(&l, idx);
                        w.record_layout_in_history(&l);
                    }
                    w.save_session();
                    w.update_statusbar();
                    w.update_workflow_bar();
                    w.write_panes_metadata();
                }
            }),
        );
        layout
            .stack
            .add_named(&tab.content, Some(&format!("tab-{tab_id}")));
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

    /// Programs still running in this window, as `(pane id, command)`.
    pub fn running_programs(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for layout in self.layouts.borrow().iter() {
            for tab in layout.tabs.borrow().iter() {
                for term in tab.terms.borrow().iter() {
                    let (busy, name, cmdline) = term.foreground_process_info();
                    if !busy {
                        continue;
                    }
                    let mut label = if cmdline.trim().is_empty() {
                        name
                    } else {
                        cmdline
                    };
                    label = label.trim().to_string();
                    if label.chars().count() > 72 {
                        label = label.chars().take(70).collect::<String>() + "…";
                    }
                    out.push((term.id(), label));
                }
            }
        }
        out
    }

    /// True when closing the window should ask first.
    pub fn needs_quit_confirmation(&self) -> bool {
        self.config.borrow().get_bool("confirm-exit") || !self.running_programs().is_empty()
    }

    /// Ask before closing this window, listing whatever is still running.
    pub fn request_quit(self: &Rc<Self>) {
        let body = quit_dialog_body(&self.running_programs());
        let weak = WindowWeak::from(self);
        self.show_quit_dialog(body, move || {
            if let Some(w) = weak.upgrade() {
                w.quit_confirmed.set(true);
                w.root.close();
            }
        });
    }

    fn show_quit_dialog<F>(&self, body: String, on_quit: F)
    where
        F: Fn() + 'static,
    {
        let dialog = adw::AlertDialog::builder()
            .heading("Quit Choab Terminal?")
            .body(body)
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("quit", "Quit");
        dialog.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let on_quit: Rc<dyn Fn()> = Rc::new(on_quit);
        dialog.connect_response(None, move |_, response| {
            if response == "quit" {
                on_quit();
            }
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
            crate::paths::remove_pane_files(&tid);
            term.shutdown();
        }
        layout.stack.remove(&tab.content);
        if layout.tabs.borrow().is_empty() {
            if self.layouts.borrow().len() <= 1 {
                self.record_layout_in_history(&layout);
                self.write_panes_metadata();
                // The user just closed the last tab (and was already warned about
                // anything running in it): do not ask a second time about quitting.
                self.quit_confirmed.set(true);
                self.root.close();
            } else {
                self.remove_layout_by_id(layout_id, false);
                self.write_panes_metadata();
            }
            return;
        }
        layout.strip.rebuild();
        let next = index.min(layout.tabs.borrow().len() - 1);
        self.select_tab_in_layout(layout_id, next);
        self.refresh_layouts_sidebar();
        self.write_panes_metadata();
    }

    pub fn reorder_tab_in_layout(
        &self,
        layout_id: usize,
        from_idx: usize,
        to_idx: usize,
    ) {
        let Some(layout) = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == layout_id)
            .cloned()
        else {
            return;
        };
        let new_selected = {
            let mut tabs = layout.tabs.borrow_mut();
            if from_idx >= tabs.len() || to_idx >= tabs.len() || from_idx == to_idx {
                return;
            }
            let cur_sel = layout.strip.selected();
            let moved = tabs.remove(from_idx);
            tabs.insert(to_idx, moved);
            if cur_sel == from_idx {
                to_idx
            } else if from_idx < cur_sel && to_idx >= cur_sel {
                cur_sel - 1
            } else if from_idx > cur_sel && to_idx <= cur_sel {
                cur_sel + 1
            } else {
                cur_sel
            }
        };
        layout.strip.set_selected(new_selected);
        layout.strip.rebuild();
        self.select_tab_in_layout(layout_id, new_selected);
        self.record_layout_in_history(&layout);
        self.save_session();
    }

    /// Move a live terminal pane (`term_id`) into another existing tab (`Some(target_tab_idx)`)
    /// or detach it into a brand-new tab (`None`) without restarting its shell or running command.
    pub fn move_terminal_to_tab(
        self: &Rc<Self>,
        term_id: &str,
        target_layout_id: usize,
        target_tab_idx: Option<usize>,
    ) -> bool {
        let Some(term) = self.find_terminal(term_id) else {
            return false;
        };
        let ptr = Rc::as_ptr(&term);
        let mut src_info = None;
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (t_idx, tab) in tabs.iter().enumerate() {
                if let Some(p_idx) = tab
                    .terms
                    .borrow()
                    .iter()
                    .position(|t| Rc::as_ptr(t) == ptr)
                {
                    src_info = Some((layout.clone(), t_idx, p_idx));
                    break;
                }
            }
            if src_info.is_some() {
                break;
            }
        }
        let Some((src_layout, src_tab_idx, src_pos)) = src_info else {
            return false;
        };
        let dst_layout = self
            .layouts
            .borrow()
            .iter()
            .find(|l| l.id == target_layout_id)
            .cloned()
            .unwrap_or_else(|| src_layout.clone());

        if Rc::ptr_eq(&src_layout, &dst_layout) {
            if let Some(dst_idx) = target_tab_idx {
                if dst_idx == src_tab_idx {
                    self.focus_terminal(term_id);
                    return true;
                }
            } else if src_layout
                .tabs
                .borrow()
                .get(src_tab_idx)
                .is_some_and(|t| t.term_count() <= 1)
            {
                // Already in its own single-pane tab
                self.focus_terminal(term_id);
                return true;
            }
        }

        // 1. Detach `term` from `src_tab`
        let src_tab_became_empty = {
            let tabs = src_layout.tabs.borrow();
            let Some(src_tab) = tabs.get(src_tab_idx) else {
                return false;
            };
            let mut closed_brain = false;
            let empty_after = {
                let mut terms = src_tab.terms.borrow_mut();
                if src_pos < terms.len() {
                    if src_pos == 0 && src_tab.has_brain.get() && terms.len() > 1 {
                        closed_brain = true;
                    }
                    terms.remove(src_pos);
                }
                if !terms.is_empty() {
                    let f = src_tab.focused.get().min(terms.len() - 1);
                    src_tab.focused.set(f);
                }
                terms.is_empty()
            };
            if !empty_after {
                if closed_brain {
                    src_tab.set_has_brain(false);
                } else {
                    src_tab.rearrange_panes();
                }
            } else if let Some(parent) = term.pane_box.parent() {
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
            empty_after
        };

        let mut adjusted_dst_tab_idx = target_tab_idx;
        if src_tab_became_empty {
            let removed_tab = src_layout.tabs.borrow_mut().remove(src_tab_idx);
            src_layout.stack.remove(&removed_tab.content);
            if Rc::ptr_eq(&src_layout, &dst_layout) {
                if let Some(dst_idx) = adjusted_dst_tab_idx {
                    if src_tab_idx < dst_idx {
                        adjusted_dst_tab_idx = Some(dst_idx - 1);
                    }
                }
            }
        } else {
            self.apply_pane_chrome_for_tab(&src_layout, src_tab_idx);
        }

        // 2. Attach `term` into target tab or a brand-new tab
        match adjusted_dst_tab_idx {
            Some(dst_idx) if dst_idx < dst_layout.tab_count() => {
                {
                    let tabs = dst_layout.tabs.borrow();
                    let dst_tab = &tabs[dst_idx];
                    let next_i = {
                        let mut terms = dst_tab.terms.borrow_mut();
                        terms.push(term.clone());
                        terms.len() - 1
                    };
                    dst_tab.focused.set(next_i);
                    dst_tab.rearrange_panes();
                    dst_tab.scroll_subagent_into_view(next_i);
                }
                self.apply_pane_chrome_for_tab(&dst_layout, dst_idx);
                self.relabel_tab_of(&term);
                src_layout.strip.rebuild();
                if !Rc::ptr_eq(&src_layout, &dst_layout) {
                    dst_layout.strip.rebuild();
                }
                self.activate_layout_by_id(dst_layout.id, false);
                self.select_tab_in_layout(dst_layout.id, dst_idx);
                term.area.grab_focus();
            }
            _ => {
                src_layout.strip.rebuild();
                self.add_tab_into(&dst_layout, vec![term.clone()], None, Some(false), true);
            }
        }

        self.record_layout_in_history(&dst_layout);
        self.save_session();
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        self.update_workflow_bar();
        true
    }

    /// Intelligently split, align (Horizontal `Left | Right` or Vertical `Top / Bottom`),
    /// or swap panes when `source_id` is dragged and dropped onto `target_id` at `edge`.
    pub fn handle_pane_drop_on_pane(
        self: &Rc<Self>,
        source_id: &str,
        target_id: &str,
        edge: DropEdge,
    ) -> bool {
        let (Some(src_term), Some(dst_term)) =
            (self.find_terminal(source_id), self.find_terminal(target_id))
        else {
            return false;
        };
        if Rc::ptr_eq(&src_term, &dst_term) {
            return false;
        }
        let src_ptr = Rc::as_ptr(&src_term);
        let dst_ptr = Rc::as_ptr(&dst_term);

        let mut src_loc = None;
        let mut dst_loc = None;
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (t_idx, tab) in tabs.iter().enumerate() {
                for (p_idx, t) in tab.terms.borrow().iter().enumerate() {
                    if Rc::as_ptr(t) == src_ptr {
                        src_loc = Some((layout.clone(), t_idx, p_idx));
                    }
                    if Rc::as_ptr(t) == dst_ptr {
                        dst_loc = Some((layout.clone(), t_idx, p_idx));
                    }
                }
            }
        }
        let (Some((src_l, src_t, _src_p)), Some((dst_l, dst_t, _dst_p))) = (src_loc, dst_loc)
        else {
            return false;
        };

        // If dropped onto a pane in another tab, move `source_id` into that tab first,
        // and then align it along `edge` of `target_id`!
        if !Rc::ptr_eq(&src_l, &dst_l) || src_t != dst_t {
            self.move_terminal_to_tab(source_id, dst_l.id, Some(dst_t));
        }

        if let Some(dst_idx) = dst_l.tabs.borrow().iter().position(|tab| {
            tab.terms
                .borrow()
                .iter()
                .any(|t| Rc::as_ptr(t) == dst_ptr)
        }) {
            {
                let tabs = dst_l.tabs.borrow();
                if let Some(tab) = tabs.get(dst_idx) {
                    tab.apply_drop_edge(source_id, target_id, edge);
                    if let Some(new_pos) = tab
                        .terms
                        .borrow()
                        .iter()
                        .position(|t| Rc::as_ptr(t) == src_ptr)
                    {
                        tab.focused.set(new_pos);
                    }
                }
            }
            self.apply_pane_chrome_for_tab(&dst_l, dst_idx);
            dst_l.strip.rebuild();
            src_term.area.grab_focus();
            self.record_layout_in_history(&dst_l);
            self.save_session();
            self.update_statusbar();
            self.update_workflow_bar();
            return true;
        }
        false
    }

    pub fn move_pane_within_tab(
        self: &Rc<Self>,
        term: &Rc<TerminalWidget>,
        delta: i32,
    ) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let tab_idx = layout.strip.selected();
        let moved_to = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else { return };
            let ptr = Rc::as_ptr(term);
            let mut terms = tab.terms.borrow_mut();
            let n = terms.len();
            if n < 2 {
                return;
            }
            let Some(pos) = terms.iter().position(|t| Rc::as_ptr(t) == ptr) else {
                return;
            };
            let target = (pos as i32 + delta).rem_euclid(n as i32) as usize;
            terms.swap(pos, target);
            tab.focused.set(target);
            drop(terms);
            tab.rearrange_panes();
            tab.scroll_subagent_into_view(target);
            target
        };
        let _ = moved_to;
        self.apply_pane_chrome_for_tab(&layout, tab_idx);
        layout.strip.rebuild();
        term.area.grab_focus();
        self.record_layout_in_history(&layout);
        self.save_session();
        self.update_statusbar();
        self.update_workflow_bar();
    }

    pub fn show_move_pane_to_tab_dialog(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let Some(layout) = self.active_layout() else {
            return;
        };
        let term_id = term.id();
        let cur_tab_idx = layout.strip.selected();
        let mut labels = vec!["＋ Detach into a brand-new tab".to_string()];
        let mut target_indices: Vec<Option<usize>> = vec![None];
        for (idx, tab) in layout.tabs.borrow().iter().enumerate() {
            if idx == cur_tab_idx {
                continue;
            }
            let title = tab.title.borrow().clone();
            labels.push(format!("Tab {} — {}", idx + 1, title));
            target_indices.push(Some(idx));
        }

        let dialog = adw::AlertDialog::builder()
            .heading(format!("Move Pane #{term_id} to Tab"))
            .body("Choose the destination tab for this live terminal (or drag its header bar directly onto any tab in the tab bar).")
            .build();
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let combo = gtk::DropDown::from_strings(&label_refs);
        combo.set_selected(0);
        dialog.set_extra_child(Some(&combo));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("move", "Move Pane");
        dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("move"));
        dialog.set_close_response("cancel");

        let weak = WindowWeak::from(self);
        let lid = layout.id;
        dialog.connect_response(None, move |_, resp| {
            if resp != "move" {
                return;
            }
            let Some(w) = weak.upgrade() else { return };
            let sel = combo.selected() as usize;
            let dst = target_indices.get(sel).copied().flatten();
            w.move_terminal_to_tab(&term_id, lid, dst);
        });
        dialog.present(Some(&self.root));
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
        drop(terms);
        tab.refresh_subagents_header();
    }

    // -- panes (Brain + Scrollable Sub-Agents Panel) ---------------------
    pub fn split(self: &Rc<Self>, orientation: gtk::Orientation) {
        self.split_with_node(orientation, None);
    }

    /// Split the focused terminal horizontally (`gtk::Orientation::Horizontal` = Right)
    /// or vertically (`gtk::Orientation::Vertical` = Below), or add a sub-agent.
    pub fn split_with_node(
        self: &Rc<Self>,
        orientation: gtk::Orientation,
        custom_node: Option<Value>,
    ) -> Option<Rc<TerminalWidget>> {
        let layout = self.active_layout()?;
        let index = layout.strip.selected();
        let (cwd, focused_id) = {
            let tabs = layout.tabs.borrow();
            let tab = tabs.get(index)?;
            let term = tab.focused_term()?;
            (term.current_cwd(), term.id())
        };

        let new_term = match custom_node {
            Some(node) => {
                let term = self.spawner().spawn(&node);
                self.register_terminal(&term);
                term
            }
            None => self.spawn_one(Some(cwd)),
        };
        let new_id = new_term.id();

        let new_idx = {
            let tabs = layout.tabs.borrow();
            let tab = &tabs[index];
            let next_i = {
                let mut terms = tab.terms.borrow_mut();
                terms.push(new_term.clone());
                terms.len() - 1
            };
            tab.focused.set(next_i);
            let edge = match orientation {
                gtk::Orientation::Horizontal => DropEdge::Right,
                _ => DropEdge::Bottom,
            };
            // If focused pane is inside `pane_tree` (or No-Brain mode), split directly at `focused_id` along `edge`!
            let is_brain_focus =
                tab.has_brain.get() && tab.terms.borrow().first().is_some_and(|b| b.id() == focused_id);
            if !is_brain_focus && !focused_id.is_empty() && focused_id != new_id {
                tab.apply_drop_edge(&new_id, &focused_id, edge);
            } else {
                tab.sync_pane_tree(orientation);
                tab.rearrange_panes();
            }
            tab.scroll_subagent_into_view(next_i);
            next_i
        };
        let _ = new_idx;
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

    /// Swap a sub-agent into `terms[0]` (the left-hand Brain panel) and ensure Brain mode is active.
    pub fn promote_to_brain(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let ptr = Rc::as_ptr(term);
        let Some((layout, index)) = self.find_tab_of_term(term).or_else(|| {
            let l = self.active_layout()?;
            let idx = l.strip.selected();
            Some((l, idx))
        }) else {
            return;
        };
        let swapped = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(index) else { return };
            let pos = tab
                .terms
                .borrow()
                .iter()
                .position(|t| Rc::as_ptr(t) == ptr);
            if let Some(pos) = pos {
                if pos > 0 {
                    tab.terms.borrow_mut().swap(0, pos);
                }
                tab.focused.set(0);
                tab.set_has_brain(true);
                true
            } else {
                false
            }
        };
        if swapped {
            self.config
                .borrow_mut()
                .set("workspace-mode", Value::String("brain".into()));
            self.apply_pane_chrome_for_tab(&layout, index);
            term.area.grab_focus();
            self.record_layout_in_history(&layout);
            self.save_session();
            self.update_statusbar();
            self.update_workflow_bar();
            self.write_panes_metadata();
        }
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

    /// Close a pane, asking first while a foreground program is still running.
    pub fn close_specific_terminal(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        if self.config.borrow().get_bool("confirm-close") && term.is_busy() {
            let (_, name, cmdline) = term.foreground_process_info();
            let label = if cmdline.trim().is_empty() {
                name
            } else {
                cmdline
            };
            let dialog = adw::AlertDialog::builder()
                .heading("Close this pane?")
                .body(format!(
                    "“{}” is still running. Closing the pane will stop it.",
                    label.trim()
                ))
                .build();
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("close", "Close Pane");
            dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            let weak = WindowWeak::from(self);
            let target = term.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "close" {
                    if let Some(w) = weak.upgrade() {
                        w.force_close_specific_terminal(&target);
                    }
                }
            });
            dialog.present(Some(&self.root));
            return;
        }
        self.force_close_specific_terminal(term);
    }

    /// Remove a pane without asking (shell exited, CLI `close`, confirmed dialog).
    pub fn force_close_specific_terminal(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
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

        let tid = term.id();
        self.terminals.borrow_mut().remove(&tid);
        crate::paths::remove_pane_files(&tid);
        term.shutdown();

        let next_focus = {
            let tabs = layout.tabs.borrow();
            let Some(tab) = tabs.get(tab_idx) else {
                return;
            };
            let mut closed_brain = false;
            let next_term = {
                let mut terms = tab.terms.borrow_mut();
                if let Some(pos) = terms.iter().position(|t| Rc::as_ptr(t) == ptr) {
                    if pos == 0 && tab.has_brain.get() && terms.len() > 1 {
                        closed_brain = true;
                    }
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
            if closed_brain {
                tab.set_has_brain(false);
            } else {
                tab.rearrange_panes();
            }
            next_term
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
            tab.scroll_subagent_into_view(next);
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

    /// Locate the `(RunningLayout, tab_index)` that currently owns `term`.
    pub fn find_tab_of_term(
        &self,
        term: &Rc<TerminalWidget>,
    ) -> Option<(Rc<RunningLayout>, usize)> {
        let ptr = Rc::as_ptr(term);
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (tab_idx, tab) in tabs.iter().enumerate() {
                if tab.terms.borrow().iter().any(|t| Rc::as_ptr(t) == ptr) {
                    return Some((layout.clone(), tab_idx));
                }
            }
        }
        None
    }

    /// Locate the `(RunningLayout, tab_index)` that currently owns a pane with `pane_id`
    /// (matching current `id` or original `spawn_id`, so renaming never loses mother-tab affinity).
    pub fn find_tab_of_pane(&self, pane_id: &str) -> Option<(Rc<RunningLayout>, usize)> {
        let pid = pane_id.trim();
        if pid.is_empty() {
            return None;
        }
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (tab_idx, tab) in tabs.iter().enumerate() {
                if tab
                    .terms
                    .borrow()
                    .iter()
                    .any(|t| t.id() == pid || t.spawn_id == pid)
                {
                    return Some((layout.clone(), tab_idx));
                }
            }
        }
        None
    }

    /// Locate the `(RunningLayout, tab_index)` whose stable `Tab.id == tab_id`.
    pub fn find_tab_by_id(&self, tab_id: usize) -> Option<(Rc<RunningLayout>, usize)> {
        for layout in self.layouts.borrow().iter() {
            let tabs = layout.tabs.borrow();
            for (tab_idx, tab) in tabs.iter().enumerate() {
                if tab.id == tab_id {
                    return Some((layout.clone(), tab_idx));
                }
            }
        }
        None
    }

    /// Resolve the caller's mother tab from `PaneOrigin` (`CHOAB_PANE_ID` / `--from-pane`
    /// first, then `CHOAB_TAB_ID` / `--tab-id`). Returns `None` when called externally
    /// outside any Choab pane.
    pub fn resolve_mother_tab(&self, origin: &PaneOrigin) -> Option<(Rc<RunningLayout>, usize)> {
        if let Some(ref pid) = origin.pane_id {
            if let Some(loc) = self.find_tab_of_pane(pid) {
                return Some(loc);
            }
        }
        if let Some(tid) = origin.tab_id {
            if let Some(loc) = self.find_tab_by_id(tid) {
                return Some(loc);
            }
        }
        None
    }

    /// Find a terminal strictly inside one specific tab, matching either its unique `id`
    /// or its tab-local `alias` / original `spawn_id`.
    pub fn find_terminal_in_tab(
        &self,
        layout: &Rc<RunningLayout>,
        tab_idx: usize,
        query: &str,
    ) -> Option<Rc<TerminalWidget>> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let tabs = layout.tabs.borrow();
        let tab = tabs.get(tab_idx)?;
        let terms = tab.terms.borrow();
        if let Some(exact) = terms.iter().find(|t| t.id() == q) {
            return Some(exact.clone());
        }
        terms
            .iter()
            .find(|t| t.alias() == q || t.spawn_id == q)
            .cloned()
    }

    /// Tab-contained terminal lookup:
    /// - When `origin` resolves to a mother tab, searches **strictly within that mother tab**
    ///   (never leaking across tabs).
    /// - When `origin` is empty (external CLI), searches the active tab first, then globally.
    pub fn find_terminal_for_origin(
        &self,
        query: &str,
        origin: &PaneOrigin,
    ) -> Option<Rc<TerminalWidget>> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        if let Some((layout, tab_idx)) = self.resolve_mother_tab(origin) {
            return self.find_terminal_in_tab(&layout, tab_idx, q);
        }
        if let Some(layout) = self.active_layout() {
            let idx = layout.strip.selected();
            if let Some(t) = self.find_terminal_in_tab(&layout, idx, q) {
                return Some(t);
            }
        }
        self.find_terminal(q)
    }

    /// Allocate a globally unique pane id for a new pane (appending `-2`, `-3`, … when
    /// another tab already uses `requested`), while callers can still address it by its
    /// local alias inside its mother tab.
    pub fn allocate_unique_pane_id(&self, requested: &str) -> String {
        let raw = requested.trim();
        if raw.is_empty() {
            return String::new();
        }
        let base = if raw == "queen" { "main" } else { raw };
        let terms = self.terminals.borrow();
        if !terms.contains_key(base) {
            return base.to_string();
        }
        let mut n = 2usize;
        loop {
            let candidate = format!("{base}-{n}");
            if !terms.contains_key(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    pub fn focus_terminal(self: &Rc<Self>, id: &str) -> bool {
        self.focus_terminal_for_origin(id, &PaneOrigin::default())
    }

    pub fn focus_terminal_for_origin(self: &Rc<Self>, id: &str, origin: &PaneOrigin) -> bool {
        let Some(term) = self.find_terminal_for_origin(id, origin) else {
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
                tab.scroll_subagent_into_view(pane_pos);
            }
            self.apply_pane_chrome_for_tab(&layout, tab_idx);
        }
        term.area.grab_focus();
        self.root.present();
        true
    }

    pub fn split_into_tab(
        self: &Rc<Self>,
        layout: &Rc<RunningLayout>,
        tab_index: usize,
        custom_node: Option<Value>,
        ensure_brain: bool,
        brain_pane_id: Option<&str>,
    ) -> Option<Rc<TerminalWidget>> {
        let (cwd, tab_id, resolved_creator) = {
            let tabs = layout.tabs.borrow();
            let tab = tabs.get(tab_index)?;
            let term = tab.focused_term()?;
            let creator = brain_pane_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    if ensure_brain || tab.has_brain.get() {
                        tab.terms.borrow().first().map(|t| t.id())
                    } else {
                        None
                    }
                });
            (term.current_cwd(), tab.id, creator)
        };

        let new_term = match custom_node {
            Some(mut node) => {
                if let Some(obj) = node.as_object_mut() {
                    obj.entry("tab_id").or_insert_with(|| json!(tab_id));
                    if let Some(ref creator) = resolved_creator {
                        obj.entry("creator_pane").or_insert_with(|| json!(creator));
                    }
                }
                let term = self.spawner().spawn(&node);
                self.register_terminal(&term);
                term
            }
            None => {
                if let Some(ref creator) = resolved_creator {
                    let node = json!({
                        "type": "term",
                        "cwd": cwd.to_string_lossy(),
                        "command": "",
                        "mode": "skip",
                        "tab_id": tab_id,
                        "creator_pane": creator,
                    });
                    let term = self.spawner().spawn(&node);
                    self.register_terminal(&term);
                    term
                } else {
                    self.spawn_one_in_tab(Some(cwd), Some(tab_id))
                }
            }
        };

        {
            let tabs = layout.tabs.borrow();
            let tab = &tabs[tab_index];
            let next_i = {
                let mut terms = tab.terms.borrow_mut();
                // If this tab is transitioning into Brain mode because a specific pane
                // spawned a sub-agent, ensure that calling pane becomes the Brain (index 0).
                if ensure_brain && !tab.has_brain.get() {
                    if let Some(bpid) = brain_pane_id.map(str::trim).filter(|s| !s.is_empty()) {
                        if let Some(pos) = terms
                            .iter()
                            .position(|t| t.id() == bpid || t.spawn_id == bpid)
                        {
                            if pos > 0 {
                                terms.swap(0, pos);
                            }
                        }
                    }
                }
                terms.push(new_term.clone());
                terms.len() - 1
            };
            if ensure_brain && !tab.has_brain.get() {
                tab.set_has_brain(true);
            } else {
                tab.rearrange_panes();
            }
            if layout.strip.selected() == tab_index {
                tab.focused.set(next_i);
                tab.scroll_subagent_into_view(next_i);
            }
        }
        self.apply_pane_chrome_for_tab(layout, tab_index);
        layout.strip.rebuild();
        if self.active_layout_id.get() == layout.id && layout.strip.selected() == tab_index {
            new_term.area.grab_focus();
        }
        self.record_layout_in_history(layout);
        self.save_session();
        self.refresh_layouts_sidebar();
        self.update_statusbar();
        self.update_workflow_bar();
        self.write_panes_metadata();
        Some(new_term)
    }

    /// Ensure a pane with `id` exists inside the caller's mother tab (or the active tab
    /// when invoked externally), optionally setting its title and running a command.
    #[allow(dead_code)]
    pub fn ensure_pane(
        self: &Rc<Self>,
        id: &str,
        cwd: Option<PathBuf>,
        cmd: Option<String>,
        title: Option<String>,
        orientation: Option<gtk::Orientation>,
    ) -> Rc<TerminalWidget> {
        self.ensure_pane_for_origin(id, cwd, cmd, title, orientation, &PaneOrigin::default())
    }

    pub fn ensure_pane_for_origin(
        self: &Rc<Self>,
        id: &str,
        cwd: Option<PathBuf>,
        cmd: Option<String>,
        title: Option<String>,
        orientation: Option<gtk::Orientation>,
        origin: &PaneOrigin,
    ) -> Rc<TerminalWidget> {
        let clean_id = id.trim();
        let mother = self.resolve_mother_tab(origin);

        // 1. Search strictly within mother tab (or active/global when called externally).
        if !clean_id.is_empty() {
            let existing = if let Some((ref m_layout, m_tab_idx)) = mother {
                self.find_terminal_in_tab(m_layout, m_tab_idx, clean_id)
            } else {
                self.find_terminal_for_origin(clean_id, origin)
            };
            if let Some(existing) = existing {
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
                self.update_statusbar();
                self.update_workflow_bar();
                self.write_panes_metadata();
                return existing;
            }
        }

        // 2. Ensure a window tab exists if there are none yet.
        if self.layouts.borrow().is_empty() {
            self.new_tab(cwd.clone());
        } else if self
            .active_layout()
            .is_some_and(|l| l.tab_count() == 0)
        {
            self.new_tab(cwd.clone());
        }

        // 3. Target tab: ALWAYS the caller's mother tab when known, else the active tab.
        let target_loc = mother.or_else(|| {
            let layout = self.active_layout()?;
            let idx = layout.strip.selected();
            if idx < layout.tab_count() {
                Some((layout, idx))
            } else {
                None
            }
        });

        let dir = cwd.unwrap_or_else(|| {
            if let Some((ref t_layout, t_idx)) = target_loc {
                if let Some(tab) = t_layout.tabs.borrow().get(t_idx) {
                    if let Some(bpid) = origin.pane_id.as_deref() {
                        if let Some(caller_term) = tab
                            .terms
                            .borrow()
                            .iter()
                            .find(|t| t.id() == bpid || t.spawn_id == bpid)
                        {
                            return caller_term.current_cwd();
                        }
                    }
                    if let Some(first) = tab.terms.borrow().first() {
                        return first.current_cwd();
                    }
                }
            }
            self.focused_cwd()
        });
        let command_str = cmd.unwrap_or_default();
        let title_str = title.unwrap_or_default();
        let _ = orientation;

        let unique_id = self.allocate_unique_pane_id(clean_id);
        let alias = if clean_id.is_empty() {
            unique_id.clone()
        } else if clean_id == "queen" {
            "main".to_string()
        } else {
            clean_id.to_string()
        };

        let mut node = json!({
            "type": "term",
            "id": unique_id,
            "alias": alias,
            "title": title_str,
            "cwd": dir.to_string_lossy(),
            "command": command_str,
            "mode": if command_str.trim().is_empty() { "skip" } else { "run" },
        });

        // 4. Spawn directly into the mother tab (or active tab for external callers).
        if let Some((target_layout, target_tab_idx)) = target_loc {
            let ensure_brain = !origin.is_empty()
                || target_layout
                    .tabs
                    .borrow()
                    .get(target_tab_idx)
                    .is_some_and(|t| t.has_brain.get());
            if let Some(term) = self.split_into_tab(
                &target_layout,
                target_tab_idx,
                Some(node.clone()),
                ensure_brain,
                origin.pane_id.as_deref(),
            ) {
                return term;
            }
        }

        if let Some(term) = self.split_with_node(gtk::Orientation::Horizontal, Some(node.clone()))
        {
            self.write_panes_metadata();
            return term;
        }

        let upcoming_tab_id = self.next_tab_id.get();
        if let Some(obj) = node.as_object_mut() {
            obj.insert("tab_id".into(), json!(upcoming_tab_id));
        }
        let term = self.spawner().spawn(&node);
        self.register_terminal(&term);
        let layout = self
            .active_layout()
            .unwrap_or_else(|| self.add_layout("Layout", None, None));
        self.add_tab_into(&layout, vec![term.clone()], None, None, true);
        self.write_panes_metadata();
        term
    }

    /// Write full cross-tab metadata for all panes to `$XDG_RUNTIME_DIR/choab-terminal/panes.json`
    /// so every Brain / sub-agent can strictly scope discovery and reports to its own mother tab.
    pub fn write_panes_metadata(&self) {
        let mut entries = Vec::new();
        let active_lid = self.active_layout_id.get();
        for layout in self.layouts.borrow().iter() {
            let l_name = layout.name.borrow().clone();
            let l_active = layout.id == active_lid;
            let sel_tab = layout.strip.selected();
            for (t_idx, tab) in layout.tabs.borrow().iter().enumerate() {
                let t_title = tab.title.borrow().clone();
                let has_brain = tab.has_brain.get();
                let focused_idx = tab.focused.get();
                let tab_terms = tab.terms.borrow();
                let brain_pane_id = tab_terms
                    .first()
                    .map(|t| t.id())
                    .unwrap_or_default();
                for (p_idx, term) in tab_terms.iter().enumerate() {
                    let role = if has_brain {
                        if p_idx == 0 {
                            "brain"
                        } else {
                            "subagent"
                        }
                    } else {
                        "terminal"
                    };
                    let (busy, proc_name, cmdline) = term.foreground_process_info();
                    let cwd = term.current_cwd().to_string_lossy().to_string();
                    let status = term.status_caption.borrow().clone();
                    let model = term.model.borrow().clone();
                    entries.push(json!({
                        "id": term.id(),
                        "alias": term.alias(),
                        "spawnId": term.spawn_id,
                        "layoutId": layout.id,
                        "layout": l_name,
                        "layoutActive": l_active,
                        "tabId": tab.id,
                        "tabIndex": t_idx + 1,
                        "tabTitle": t_title,
                        "tabActive": l_active && sel_tab == t_idx,
                        "paneIndex": p_idx + 1,
                        "focused": l_active && sel_tab == t_idx && focused_idx == p_idx,
                        "role": role,
                        "isBrainTab": has_brain,
                        "brainPaneId": brain_pane_id,
                        "creatorPaneId": term.creator_pane.borrow().clone(),
                        "cwd": cwd,
                        "busy": busy,
                        "process": proc_name,
                        "cmdline": cmdline,
                        "status": status,
                        "model": model,
                        "command": term.command.borrow().clone(),
                    }));
                }
            }
        }
        if let Ok(payload) = serde_json::to_string_pretty(&entries) {
            let path = crate::paths::panes_json_path();
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, payload).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    #[allow(dead_code)]
    pub fn list_panes_summary(&self) -> String {
        self.list_panes_summary_for_origin(&PaneOrigin::default(), true)
    }

    pub fn list_panes_summary_for_origin(&self, origin: &PaneOrigin, all_tabs: bool) -> String {
        self.write_panes_metadata();
        let mother = if all_tabs {
            None
        } else {
            self.resolve_mother_tab(origin)
        };
        let mut lines = Vec::new();
        let active_lid = self.active_layout_id.get();
        for layout in self.layouts.borrow().iter() {
            let l_active = if layout.id == active_lid { "*" } else { " " };
            let l_name = layout.name.borrow().clone();
            for (t_idx, tab) in layout.tabs.borrow().iter().enumerate() {
                if let Some((ref m_layout, m_tidx)) = mother {
                    if layout.id != m_layout.id || t_idx != m_tidx {
                        continue;
                    }
                }
                let t_title = tab.title.borrow().clone();
                let has_brain = tab.has_brain.get();
                let focused_idx = tab.focused.get();
                for (p_idx, term) in tab.terms.borrow().iter().enumerate() {
                    let role = if has_brain {
                        if p_idx == 0 {
                            "brain"
                        } else {
                            "subagent"
                        }
                    } else {
                        "terminal"
                    };
                    let (is_busy, proc_name, cmdline) = term.foreground_process_info();
                    let state_str = if is_busy {
                        if cmdline.is_empty() {
                            format!("busy:{proc_name}")
                        } else {
                            let short: String = cmdline.chars().take(28).collect();
                            format!("{proc_name}({short})")
                        }
                    } else if layout.id == active_lid
                        && layout.strip.selected() == t_idx
                        && p_idx == focused_idx
                    {
                        "focused".to_string()
                    } else {
                        "idle".to_string()
                    };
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
                    let alias = term.alias();
                    let id_disp = if alias != term.id() {
                        format!("{}({})", term.id(), alias)
                    } else {
                        term.id()
                    };
                    lines.push(format!(
                        "{l_active} id={:<12} tab={}#{:<2} (tid={}) role={:<8} proc={:<24} status={:<16} cwd={:<22} layout={l_name}/{t_title} steps={steps_str}",
                        id_disp,
                        if layout.strip.selected() == t_idx { "*" } else { " " },
                        t_idx + 1,
                        tab.id,
                        role,
                        state_str,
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

    #[allow(dead_code)]
    pub fn stop_terminal_process(self: &Rc<Self>, id: &str) -> bool {
        self.stop_terminal_process_for_origin(id, &PaneOrigin::default())
    }

    pub fn stop_terminal_process_for_origin(
        self: &Rc<Self>,
        id: &str,
        origin: &PaneOrigin,
    ) -> bool {
        let Some(term) = self.find_terminal_for_origin(id, origin) else {
            return false;
        };
        term.send_interrupt();
        self.write_panes_metadata();
        true
    }

    pub fn close_layout_by_name_or_id(self: &Rc<Self>, target: &str) -> bool {
        let clean = target.trim();
        let found_id = self
            .layouts
            .borrow()
            .iter()
            .find(|l| {
                l.id.to_string() == clean
                    || l.name.borrow().eq_ignore_ascii_case(clean)
                    || l.path
                        .borrow()
                        .as_ref()
                        .and_then(|p| p.file_stem())
                        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(clean))
            })
            .map(|l| l.id);
        if let Some(lid) = found_id {
            self.remove_layout_by_id(lid, true);
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub fn move_terminal_by_spec(
        self: &Rc<Self>,
        pane_id: &str,
        target_tab_spec: &str,
    ) -> bool {
        self.move_terminal_by_spec_for_origin(pane_id, target_tab_spec, &PaneOrigin::default())
    }

    pub fn move_terminal_by_spec_for_origin(
        self: &Rc<Self>,
        pane_id: &str,
        target_tab_spec: &str,
        origin: &PaneOrigin,
    ) -> bool {
        let Some(term) = self.find_terminal_for_origin(pane_id, origin) else {
            return false;
        };
        let actual_id = term.id();
        let Some(layout) = self
            .find_tab_of_term(&term)
            .map(|(l, _)| l)
            .or_else(|| self.active_layout())
        else {
            return false;
        };
        let spec = target_tab_spec.trim();
        if spec.is_empty() || spec.eq_ignore_ascii_case("new") || spec == "+" {
            return self.move_terminal_to_tab(&actual_id, layout.id, None);
        }
        // Check 1-based tab number ("1", "2", "tab 2") or tab title match
        let numeric = spec
            .trim_start_matches("tab")
            .trim_start_matches('#')
            .trim()
            .parse::<usize>()
            .ok();
        if let Some(n) = numeric.filter(|&n| n >= 1 && n <= layout.tab_count()) {
            return self.move_terminal_to_tab(&actual_id, layout.id, Some(n - 1));
        }
        let matched_idx = layout
            .tabs
            .borrow()
            .iter()
            .position(|t| t.title.borrow().to_lowercase().contains(&spec.to_lowercase()));
        if let Some(idx) = matched_idx {
            self.move_terminal_to_tab(&actual_id, layout.id, Some(idx))
        } else {
            self.move_terminal_to_tab(&actual_id, layout.id, None)
        }
    }

    pub fn list_layouts_summary(&self) -> String {
        let mut out = String::new();
        let active_id = self.active_layout_id.get();
        out.push_str("Running layouts:\n");
        for l in self.layouts.borrow().iter() {
            let mark = if l.id == active_id { "*" } else { " " };
            let doc = self.snapshot_running_layout(l);
            let (sub, details) = summarize_layout_document(&doc);
            out.push_str(&format!(
                "  {mark} [id={}] {} — {}\n",
                l.id,
                l.name.borrow(),
                sub
            ));
            for line in details.lines() {
                out.push_str(&format!("      {line}\n"));
            }
        }

        let saved_files = choab_core::layouts::list_layouts();
        out.push_str(&format!(
            "\nSaved layout files ({} in {}):\n",
            saved_files.len(),
            choab_core::layouts::default_dir().display()
        ));
        for path in saved_files {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "layout".into());
            if let Ok(doc) = choab_core::layouts::read_file(&path) {
                let (sub, details) = summarize_layout_document(&doc);
                out.push_str(&format!("  • {} ({}) — {}\n", name, path.display(), sub));
                for line in details.lines() {
                    out.push_str(&format!("      {line}\n"));
                }
            }
        }

        let recents = self.config.borrow().recent_layouts();
        if !recents.is_empty() {
            out.push_str(&format!("\nPrevious / recent layouts ({}):\n", recents.len()));
            for entry in recents {
                let name = entry.get("name").and_then(Value::as_str).unwrap_or("layout");
                let updated = entry.get("updated").and_then(Value::as_str).unwrap_or("");
                if let Some(doc) = entry.get("document") {
                    let (sub, _) = summarize_layout_document(doc);
                    out.push_str(&format!("  • {name} — {sub} ({updated})\n"));
                }
            }
        }

        let ws = self.config.borrow().workspaces().clone();
        if !ws.is_empty() {
            out.push_str(&format!("\nSaved workspaces ({}):\n", ws.len()));
            for (name, entry) in &ws {
                let created = entry.get("created").and_then(Value::as_str).unwrap_or("");
                let tabs_len = entry
                    .get("tabs")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(1);
                out.push_str(&format!(
                    "  • {name} — {tabs_len} tab{} ({created})\n",
                    if tabs_len == 1 { "" } else { "s" }
                ));
            }
        }
        out
    }

    #[allow(dead_code)]
    pub fn type_into(self: &Rc<Self>, id: &str, text: &str, press_enter: bool) -> bool {
        self.type_into_with_step(id, text, press_enter, None, None);
        true
    }

    #[allow(dead_code)]
    pub fn type_into_with_step(
        self: &Rc<Self>,
        id: &str,
        text: &str,
        press_enter: bool,
        explicit_step: Option<&str>,
        caller_cwd: Option<PathBuf>,
    ) -> String {
        self.type_into_with_step_for_origin(
            id,
            text,
            press_enter,
            explicit_step,
            caller_cwd,
            &PaneOrigin::default(),
        )
    }

    pub fn type_into_with_step_for_origin(
        self: &Rc<Self>,
        id: &str,
        text: &str,
        press_enter: bool,
        explicit_step: Option<&str>,
        caller_cwd: Option<PathBuf>,
        origin: &PaneOrigin,
    ) -> String {
        let term = self
            .find_terminal_for_origin(id, origin)
            .unwrap_or_else(|| {
                self.ensure_pane_for_origin(id, caller_cwd, None, None, None, origin)
            });
        let actual_id = term.id();
        let mut stamped_step = String::new();
        if let Some(s) = explicit_step.map(str::trim).filter(|s| !s.is_empty()) {
            let step_id = s.to_string();
            stamped_step = step_id.clone();
            let label: String = format!("{actual_id}: {}", text.trim()).chars().take(28).collect();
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
        // Only focus `term` if it is in the currently active tab — never yank focus
        // away from the user's active tab when a background mother tab runs commands!
        if let Some(layout) = self.active_layout() {
            let cur_tab_idx = layout.strip.selected();
            let in_active_tab = layout
                .tabs
                .borrow()
                .get(cur_tab_idx)
                .is_some_and(|tab| {
                    tab.terms
                        .borrow()
                        .iter()
                        .any(|t| Rc::ptr_eq(t, &term))
                });
            if in_active_tab {
                self.focus_terminal(&actual_id);
            }
        }
        self.write_panes_metadata();
        self.update_workflow_bar();
        stamped_step
    }

    #[allow(dead_code)]
    pub fn set_terminal_title(self: &Rc<Self>, id: &str, title: &str) -> bool {
        self.set_terminal_title_for_origin(id, title, &PaneOrigin::default())
    }

    pub fn set_terminal_title_for_origin(
        self: &Rc<Self>,
        id: &str,
        title: &str,
        origin: &PaneOrigin,
    ) -> bool {
        let term = self
            .find_terminal_for_origin(id, origin)
            .unwrap_or_else(|| {
                self.ensure_pane_for_origin(id, None, None, Some(title.to_string()), None, origin)
            });
        term.set_status_caption(title);
        self.relabel_tab_of(&term);
        for layout in self.layouts.borrow().iter() {
            for idx in 0..layout.tab_count() {
                self.apply_pane_chrome_for_tab(layout, idx);
            }
        }
        self.update_workflow_bar();
        self.write_panes_metadata();
        true
    }

    pub fn edit_terminal_meta(self: &Rc<Self>, term: &Rc<TerminalWidget>) {
        let cur_id = term.id();
        let cur_theme = term.theme_override();
        let cur_status = term.status_caption.borrow().clone();
        let cur_model = term.model.borrow().clone();
        let dialog = adw::AlertDialog::builder()
            .heading(format!(
                "Terminal {}",
                if cur_id.is_empty() { "(no id)" } else { &cur_id }
            ))
            .body(
                "Configure this terminal's ID, caption badge, remembered Pi model override, and per-pane theme.",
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

        let discovered_models = choab_core::config::discover_pi_models();
        let mut model_labels = vec!["Auto (route by task & Pi models)".to_string()];
        let mut model_values = vec![String::new()];
        for m in &discovered_models {
            model_labels.push(format!("{}  ({})", m.label, m.id));
            model_values.push(m.id.clone());
        }
        if !cur_model.is_empty() && !model_values.contains(&cur_model) {
            model_labels.push(cur_model.clone());
            model_values.push(cur_model.clone());
        }
        let model_refs: Vec<&str> = model_labels.iter().map(String::as_str).collect();
        let model_combo = gtk::DropDown::from_strings(&model_refs);
        let selected_model = model_values
            .iter()
            .position(|v| v == &cur_model)
            .unwrap_or(0);
        model_combo.set_selected(selected_model as u32);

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

        let l_m = gtk::Label::new(Some("Remembered Pi model for this pane"));
        l_m.set_xalign(0.0);
        box_.append(&l_m);
        box_.append(&model_combo);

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
            let m_idx = model_combo.selected() as usize;
            let chosen_model = model_values.get(m_idx).cloned().unwrap_or_default();
            *term_c.model.borrow_mut() = chosen_model.clone();
            let final_id = term_c.id();
            if !final_id.is_empty() {
                w.config.borrow_mut().remember_pane(
                    &final_id,
                    if chosen_model.is_empty() {
                        None
                    } else {
                        Some(&chosen_model)
                    },
                    Some(term_c.card_height.get()),
                    None,
                    None,
                );
            }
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
            w.write_panes_metadata();
        });

        dialog.present(Some(&self.root));
    }

    fn prepare_layout_tree_for_tab(
        &self,
        node: &Value,
        tab_id: usize,
        reserved: &mut std::collections::HashSet<String>,
    ) -> Value {
        let mut cloned = node.clone();
        if let Some(obj) = cloned.as_object_mut() {
            if obj.get("type").and_then(Value::as_str) == Some("split") {
                if let Some(a) = obj.get("a").cloned() {
                    obj.insert(
                        "a".into(),
                        self.prepare_layout_tree_for_tab(&a, tab_id, reserved),
                    );
                }
                if let Some(b) = obj.get("b").cloned() {
                    obj.insert(
                        "b".into(),
                        self.prepare_layout_tree_for_tab(&b, tab_id, reserved),
                    );
                }
            } else {
                obj.insert("tab_id".into(), json!(tab_id));
                if let Some(raw_id) = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                {
                    let base = if raw_id == "queen" {
                        "main".to_string()
                    } else {
                        raw_id
                    };
                    obj.entry("alias").or_insert_with(|| json!(base));
                    let terms = self.terminals.borrow();
                    let unique = if !terms.contains_key(&base) && !reserved.contains(&base) {
                        base.clone()
                    } else {
                        let mut n = 2usize;
                        loop {
                            let cand = format!("{base}-{n}");
                            if !terms.contains_key(&cand) && !reserved.contains(&cand) {
                                break cand;
                            }
                            n += 1;
                        }
                    };
                    reserved.insert(unique.clone());
                    obj.insert("id".into(), json!(unique));
                }
            }
        }
        cloned
    }

    // -- layout documents ------------------------------------------------
    pub fn snapshot_running_layout(&self, layout: &Rc<RunningLayout>) -> Value {
        let mut trees = Vec::new();
        let mut titles = Vec::new();
        let mut brains = Vec::new();
        {
            let tabs = layout.tabs.borrow();
            for tab in tabs.iter() {
                let w = tab.main_paned.width();
                let ratio = if w > 20
                    && tab.main_paned.start_child().is_some()
                    && tab.main_paned.end_child().is_some()
                {
                    (tab.main_paned.position() as f64 / w as f64).clamp(0.20, 0.80)
                } else {
                    0.44
                };
                let hb = tab.has_brain.get();
                let tree = tab.to_layout_json(ratio);
                trees.push(tree);
                titles.push(tab.fixed_title.borrow().clone());
                brains.push(hb);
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
                if let Some(entry) = array.get_mut(index) {
                    if let Some(title) = fixed {
                        entry["title"] = Value::String(title);
                    }
                    if let Some(&hb) = brains.get(index) {
                        entry["brain"] = Value::Bool(hb);
                    }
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

        let tab_metas: Vec<(Option<String>, Option<bool>)> = doc
            .get("tabs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|t| {
                        (
                            t.get("title")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            t.get("brain").and_then(Value::as_bool),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        let default_brain = self.config.borrow().get_str("workspace-mode") == "brain";
        let spawner = self.spawner();
        if let Some(tabs) = state.get("tabs").and_then(Value::as_array).cloned() {
            let mut reserved = std::collections::HashSet::new();
            for (index, raw_tree) in tabs.into_iter().enumerate() {
                let upcoming_tab_id = self.next_tab_id.get();
                let tree =
                    self.prepare_layout_tree_for_tab(&raw_tree, upcoming_tab_id, &mut reserved);
                let terms = spawn_tab_terminals(&tree, &spawner);
                for term in &terms {
                    self.register_terminal(term);
                }
                let (title, explicit_brain) = tab_metas
                    .get(index)
                    .cloned()
                    .unwrap_or((None, None));
                let has_brain = infer_tab_has_brain(&tree, explicit_brain, default_brain);
                if !terms.is_empty() {
                    self.add_tab_into(&layout, terms, title, Some(has_brain), index == 0);
                    let tab_idx = layout.tabs.borrow().len().saturating_sub(1);
                    if let Some(tab) = layout.tabs.borrow().get(tab_idx) {
                        tab.init_pane_tree_from_json(&tree);
                    }
                    self.apply_pane_chrome_for_tab(&layout, tab_idx);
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

    pub fn open_folder_in_file_manager(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let uri = gio::File::for_path(dir).uri();
        let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
    }

    pub fn reveal_folder_in_sidebar(self: &Rc<Self>, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        if !self.sidebar_visible.get() {
            self.show_sidebar(true, true);
        }
        self.files_page.load(dir);
        self.view_stack.set_visible_child_name("files");
    }

    pub fn clear_recent_layouts(&self) {
        self.config.borrow_mut().clear_recent_layouts();
        self.refresh_layouts_sidebar();
    }

    pub fn delete_saved_layout_file(self: &Rc<Self>, path: &Path) {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Delete saved layout “{name}”?"))
            .body(format!(
                "This permanently deletes the file from disk:\n{}",
                path.display()
            ))
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("delete", "Delete File");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");

        let weak = WindowWeak::from(self);
        let path_buf = path.to_path_buf();
        dialog.connect_response(None, move |_, resp| {
            if resp != "delete" {
                return;
            }
            let Some(w) = weak.upgrade() else { return };
            match choab_core::layouts::delete_file(&path_buf) {
                Ok(()) => {
                    w.config
                        .borrow_mut()
                        .remove_recent_layout_by_path(&path_buf);
                    w.refresh_layouts_sidebar();
                    let cur_dir = w.files_page.current_folder();
                    if path_buf.parent().is_some_and(|p| p == cur_dir) {
                        w.files_page.load(&cur_dir);
                    }
                }
                Err(err) => {
                    w.error_dialog(
                        "Could not delete layout file",
                        &format!("{}: {err}", path_buf.display()),
                    );
                }
            }
        });
        dialog.present(Some(&self.root));
    }

    pub fn show_layout_info_dialog(
        self: &Rc<Self>,
        name: &str,
        path: Option<PathBuf>,
        document: Value,
        running_id: Option<usize>,
    ) {
        let (sub, details) = summarize_layout_document(&document);
        let body = format!("Summary: {sub}");

        let dialog = adw::AlertDialog::builder()
            .heading(format!("Layout Info — “{name}”"))
            .body(body)
            .build();

        let extra = gtk::Box::new(gtk::Orientation::Vertical, 8);

        if let Some(ref p) = path {
            let path_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            path_row.set_margin_start(4);
            path_row.set_margin_end(4);
            let path_lbl = gtk::Label::new(Some(&p.display().to_string()));
            path_lbl.set_xalign(0.0);
            path_lbl.set_hexpand(true);
            path_lbl.set_selectable(true);
            path_lbl.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            path_lbl.add_css_class("monospace");
            path_lbl.add_css_class("caption");
            path_lbl.set_tooltip_text(Some(&p.display().to_string()));
            path_row.append(&path_lbl);

            let copy_btn = gtk::Button::from_icon_name("edit-copy-symbolic");
            copy_btn.add_css_class("flat");
            copy_btn.set_tooltip_text(Some("Copy file path"));
            {
                let full = p.display().to_string();
                copy_btn.connect_clicked(move |_| {
                    if let Some(d) = gtk::gdk::Display::default() {
                        d.clipboard().set_text(&full);
                    }
                });
            }
            path_row.append(&copy_btn);

            let open_dir_btn = gtk::Button::from_icon_name("folder-open-symbolic");
            open_dir_btn.add_css_class("flat");
            open_dir_btn.set_tooltip_text(Some("Open folder in system file manager"));
            {
                let dir = p
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(choab_core::layouts::default_dir);
                let weak = WindowWeak::from(self);
                open_dir_btn.connect_clicked(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.open_folder_in_file_manager(&dir);
                    }
                });
            }
            path_row.append(&open_dir_btn);
            extra.append(&path_row);
        }

        let text_lbl = gtk::Label::new(Some(&details));
        text_lbl.set_xalign(0.0);
        text_lbl.set_yalign(0.0);
        text_lbl.set_selectable(true);
        text_lbl.add_css_class("monospace");
        text_lbl.add_css_class("caption");
        text_lbl.set_margin_top(6);
        text_lbl.set_margin_bottom(6);
        text_lbl.set_margin_start(8);
        text_lbl.set_margin_end(8);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .min_content_width(420)
            .min_content_height(180)
            .max_content_height(320)
            .child(&text_lbl)
            .build();
        extra.append(&scroller);
        dialog.set_extra_child(Some(&extra));

        dialog.add_response("cancel", "Close");
        dialog.set_close_response("cancel");

        if let Some(rid) = running_id {
            if path.is_some() {
                dialog.add_response("delete-file", "Delete File…");
                dialog.set_response_appearance("delete-file", adw::ResponseAppearance::Destructive);
            }
            dialog.add_response("stop-layout", "Close Layout");
            dialog.set_response_appearance("stop-layout", adw::ResponseAppearance::Destructive);
            dialog.add_response("edit", "Edit Layout…");
            dialog.add_response("activate", "Switch to Layout");
            dialog.set_response_appearance("activate", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("activate"));

            let weak = WindowWeak::from(self);
            let path_c = path.clone();
            dialog.connect_response(None, move |_, resp| {
                let Some(w) = weak.upgrade() else { return };
                match resp {
                    "delete-file" => {
                        if let Some(ref p) = path_c {
                            w.delete_saved_layout_file(p);
                        }
                    }
                    "stop-layout" => w.remove_layout_by_id(rid, true),
                    "edit" => w.edit_layout_by_id(rid),
                    "activate" => w.activate_layout_by_id(rid, true),
                    _ => {}
                }
            });
        } else {
            if path.is_some() {
                dialog.add_response("delete-file", "Delete File…");
                dialog.set_response_appearance("delete-file", adw::ResponseAppearance::Destructive);
            }
            dialog.add_response("edit", "Edit in Builder");
            dialog.add_response("window", "New Window");
            dialog.add_response("replace", "Replace Current");
            dialog.add_response("add", "Open (Add)");
            dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("add"));

            let weak = WindowWeak::from(self);
            let name_s = name.to_string();
            dialog.connect_response(None, move |_, resp| {
                let Some(w) = weak.upgrade() else { return };
                match resp {
                    "delete-file" => {
                        if let Some(ref p) = path {
                            w.delete_saved_layout_file(p);
                        }
                    }
                    "edit" => w.edit_document(Some(document.clone())),
                    "window" => {
                        let nw = w.open_new_window(None, true);
                        nw.load_document_with(&document, None, Some(&name_s), path.clone());
                    }
                    "replace" => {
                        let prev_id = w.active_layout().map(|l| l.id);
                        w.load_document_with(&document, None, Some(&name_s), path.clone());
                        if let Some(pid) = prev_id {
                            if w.layouts.borrow().len() > 1 {
                                w.remove_layout_by_id(pid, true);
                            }
                        }
                    }
                    "add" => {
                        w.load_document_with(&document, None, Some(&name_s), path.clone());
                    }
                    _ => {}
                }
            });
        }

        dialog.present(Some(&self.root));
    }

    fn ask_layout_mode(self: &Rc<Self>, document: Value, path: Option<PathBuf>) {
        let name = document
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("layout");
        let (sub, details) = summarize_layout_document(&document);
        let commands = choab_core::layouts::has_commands(&document);
        let body = format!(
            "{sub}\n\n{details}\n\nOpen alongside existing running layouts, replace the current layout, or open in a new window. {}",
            if commands {
                "Commands will be confirmed on open."
            } else {
                ""
            }
        );
        let dialog = adw::AlertDialog::builder()
            .heading(format!("Open “{name}”?"))
            .body(body)
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("window", "New Window");
        dialog.add_response("edit", "Edit First");
        dialog.add_response("replace", "Replace Current");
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
                "replace" => {
                    let prev_id = w.active_layout().map(|l| l.id);
                    w.load_document_with(&document, None, None, path.clone());
                    if let Some(pid) = prev_id {
                        if w.layouts.borrow().len() > 1 {
                            w.remove_layout_by_id(pid, true);
                        }
                    }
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
        if matches!(changed, "workspace-mode" | "subagent-height") {
            let brain_on = self.config.borrow().get_str("workspace-mode") == "brain";
            let sub_h =
                (self.config.borrow().get_i64("subagent-height").max(140) as i32).clamp(140, 1200);
            for layout in self.layouts.borrow().iter() {
                for (idx, tab) in layout.tabs.borrow().iter().enumerate() {
                    tab.subagent_card_height.set(sub_h);
                    if changed == "workspace-mode" {
                        tab.set_has_brain(brain_on);
                    } else {
                        tab.rearrange_panes();
                    }
                    self.apply_pane_chrome_for_tab(layout, idx);
                }
            }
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
        add(
            "toggle-brain",
            Box::new(|w| w.toggle_active_tab_brain()),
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
            ("win.toggle-brain", &["<Control><Shift>b"]),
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
            .application_icon("choab-terminal")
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
    menu.append(
        Some("Split Right (Horizontal — Ctrl+Shift+D)"),
        Some("win.split-right"),
    );
    menu.append(
        Some("Split Below (Vertical — Ctrl+Shift+E)"),
        Some("win.split-down"),
    );
    menu.append(
        Some("Toggle Brain Panel (Terminals Only Mode)"),
        Some("win.toggle-brain"),
    );
    menu.append(Some("Close Focused Pane"), Some("win.close-tab"));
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

fn quit_dialog_body(running: &[(String, String)]) -> String {
    let saved = "Your tabs and panes are saved and reopen next time.";
    if running.is_empty() {
        return saved.to_string();
    }
    let mut body = if running.len() == 1 {
        "1 program is still running and will be stopped:".to_string()
    } else {
        format!(
            "{} programs are still running and will be stopped:",
            running.len()
        )
    };
    for (id, cmd) in running.iter().take(8) {
        body.push_str(&format!("\n\n• {id} — {cmd}"));
    }
    if running.len() > 8 {
        body.push_str(&format!("\n\n… and {} more.", running.len() - 8));
    }
    body.push_str("\n\n");
    body.push_str(saved);
    body
}

/// Quit the application through the close-request path so every window asks
/// first, listing programs that are still running in any of them.
pub fn request_quit_all() {
    let windows = live_windows();
    if windows.is_empty() {
        return;
    }
    let running: Vec<(String, String)> = windows
        .iter()
        .flat_map(|w| w.running_programs())
        .collect();
    let ask = !running.is_empty()
        || windows
            .iter()
            .any(|w| w.config.borrow().get_bool("confirm-exit"));
    if !ask {
        for w in &windows {
            w.quit_confirmed.set(true);
            w.root.close();
        }
        return;
    }
    let body = quit_dialog_body(&running);
    let anchor = windows
        .iter()
        .find(|w| w.root.is_active())
        .cloned()
        .unwrap_or_else(|| windows[0].clone());
    anchor.show_quit_dialog(body, || {
        for w in live_windows() {
            w.quit_confirmed.set(true);
            w.root.close();
        }
    });
}

#[cfg(test)]
mod quit_tests {
    use super::quit_dialog_body;

    #[test]
    fn quit_body_lists_running_programs() {
        let running = vec![
            ("t2".to_string(), "npm run dev".to_string()),
            ("api".to_string(), "mvn spring-boot:run".to_string()),
        ];
        let body = quit_dialog_body(&running);
        assert!(body.starts_with("2 programs are still running"));
        assert!(body.contains("• t2 — npm run dev"));
        assert!(body.contains("• api — mvn spring-boot:run"));
        assert!(body.contains("saved and reopen next time"));
    }

    #[test]
    fn quit_body_without_programs_just_mentions_the_saved_session() {
        let body = quit_dialog_body(&[]);
        assert_eq!(body, "Your tabs and panes are saved and reopen next time.");
    }

    #[test]
    fn quit_body_caps_long_lists() {
        let running: Vec<(String, String)> = (0..12)
            .map(|i| (format!("t{i}"), format!("cmd {i}")))
            .collect();
        let body = quit_dialog_body(&running);
        assert!(body.contains("12 programs are still running"));
        assert!(body.contains("… and 4 more."));
    }
}
