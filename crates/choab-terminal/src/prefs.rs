//! Preferences dialog: every knob lives in the dialog *and* in `config.json`,
//! plus the built-in Theme Editor for `~/.config/grove/themes.json`.
//! A full port of `python-ref/grove/prefs.py`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::pango;
use serde_json::{json, Value};

use choab_core::config::Config;
use choab_core::themes;

pub fn show_preferences(
    parent: &impl IsA<gtk::Widget>,
    config: Rc<RefCell<Config>>,
    on_apply: Rc<dyn Fn(&str)>,
) {
    let dialog = adw::PreferencesDialog::builder()
        .title("Preferences")
        .build();

    let state = Rc::new(PrefsState {
        dialog: dialog.clone(),
        config,
        on_apply,
        theme_row: RefCell::new(None),
        theme_values: RefCell::new(themes::order()),
        theme_loading: Cell::new(false),
        edit_row: RefCell::new(None),
        editor_values: RefCell::new(Vec::new()),
        edit_target_id: RefCell::new(None),
        editor_loading: Cell::new(false),
        delete_button: RefCell::new(None),
        pickers: RefCell::new(HashMap::new()),
        kind_row: RefCell::new(None),
        palette_buttons: RefCell::new(Vec::new()),
        override_switches: RefCell::new(HashMap::new()),
        override_pickers: RefCell::new(HashMap::new()),
        name_row: RefCell::new(None),
    });

    dialog.add(&state.build_appearance_page());
    dialog.add(&state.build_shell_page());
    dialog.add(&state.build_layout_page());
    dialog.add(&state.build_agents_page());
    dialog.add(&state.build_editor_page());
    dialog.add(&state.build_advanced_page());

    state.refresh_editor_combo();
    state.seed_from_current();

    dialog.present(Some(parent));
}

struct PrefsState {
    dialog: adw::PreferencesDialog,
    config: Rc<RefCell<Config>>,
    on_apply: Rc<dyn Fn(&str)>,
    theme_row: RefCell<Option<adw::ComboRow>>,
    theme_values: RefCell<Vec<String>>,
    theme_loading: Cell<bool>,
    edit_row: RefCell<Option<adw::ComboRow>>,
    editor_values: RefCell<Vec<String>>,
    edit_target_id: RefCell<Option<String>>,
    editor_loading: Cell<bool>,
    delete_button: RefCell<Option<gtk::Button>>,
    pickers: RefCell<HashMap<String, gtk::ColorDialogButton>>,
    kind_row: RefCell<Option<adw::ComboRow>>,
    palette_buttons: RefCell<Vec<gtk::ColorDialogButton>>,
    override_switches: RefCell<HashMap<String, gtk::Switch>>,
    override_pickers: RefCell<HashMap<String, gtk::ColorDialogButton>>,
    name_row: RefCell<Option<adw::EntryRow>>,
}

impl PrefsState {
    fn set_val(&self, key: &str, value: Value) {
        {
            let mut cfg = self.config.borrow_mut();
            if key == "theme" {
                cfg.set("theme-chosen", Value::Bool(true));
            }
            cfg.set(key, value);
        }
        (self.on_apply)(key);
    }

    fn combo_row(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        labels: &[String],
        values: Vec<String>,
        key: &'static str,
    ) -> adw::ComboRow {
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let row = adw::ComboRow::builder()
            .title(title)
            .subtitle(subtitle)
            .model(&gtk::StringList::new(&label_refs))
            .build();
        let current = self.config.borrow().get_str(key);
        let selected = values.iter().position(|v| v == &current).unwrap_or(0);
        row.set_selected(selected as u32);

        let state = self.clone();
        row.connect_selected_notify(move |r| {
            if key == "theme" && state.theme_loading.get() {
                return;
            }
            let idx = r.selected() as usize;
            let val = if key == "theme" {
                state.theme_values.borrow().get(idx).cloned()
            } else {
                values.get(idx).cloned()
            };
            if let Some(val) = val {
                state.set_val(key, Value::String(val));
            }
        });
        row
    }

    fn switch_row(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        key: &'static str,
    ) -> adw::SwitchRow {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(subtitle)
            .active(self.config.borrow().get_bool(key))
            .build();
        let state = self.clone();
        row.connect_active_notify(move |r| {
            state.set_val(key, Value::Bool(r.is_active()));
        });
        row
    }

    #[allow(clippy::too_many_arguments)]
    fn spin_row(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        key: &'static str,
        low: f64,
        high: f64,
        step: f64,
        digits: u32,
    ) -> adw::SpinRow {
        let current = self.config.borrow().get_f64(key);
        let adj = gtk::Adjustment::new(current, low, high, step, step * 10.0, 0.0);
        let row = adw::SpinRow::builder()
            .title(title)
            .subtitle(subtitle)
            .adjustment(&adj)
            .climb_rate(0.25)
            .digits(digits)
            .build();
        let state = self.clone();
        row.connect_value_notify(move |r| {
            if digits == 0 {
                state.set_val(key, json!(r.value().round() as i64));
            } else {
                let factor = 10_f64.powi(digits as i32);
                let rounded = (r.value() * factor).round() / factor;
                state.set_val(key, json!(rounded));
            }
        });
        row
    }

    /// One switch that owns several config keys, for settings that used to be
    /// split across near-duplicate toggles (close a pane / quit the app).
    fn switch_row_multi(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        keys: &'static [&'static str],
    ) -> adw::SwitchRow {
        let active = keys
            .iter()
            .all(|key| self.config.borrow().get_bool(key));
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(subtitle)
            .active(active)
            .build();
        let state = self.clone();
        row.connect_active_notify(move |r| {
            for key in keys {
                state.set_val(key, Value::Bool(r.is_active()));
            }
        });
        row
    }

    fn entry_row(self: &Rc<Self>, title: &str, subtitle: &str, key: &'static str) -> adw::EntryRow {
        let row = adw::EntryRow::builder()
            .title(title)
            .text(self.config.borrow().get_str(key))
            .show_apply_button(false)
            .build();
        row.set_tooltip_text(Some(subtitle));
        let state = self.clone();
        row.connect_changed(move |r| {
            state.set_val(key, Value::String(r.text().to_string()));
        });
        row
    }

    // -- pages -----------------------------------------------------------
    fn build_appearance_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Appearance")
            .icon_name("applications-graphics-symbolic")
            .build();

        let group = adw::PreferencesGroup::builder().title("Theme").build();
        page.add(&group);

        let theme_row = self.combo_row(
            "Theme",
            "Built-in and your own themes; colours the window, tabs and terminal",
            &themes::names(),
            themes::order(),
            "theme",
        );
        group.add(&theme_row);
        *self.theme_row.borrow_mut() = Some(theme_row);

        let themes_path = themes::user_themes_path();
        let themes_row = adw::ActionRow::builder()
            .title("Your themes")
            .subtitle(format!(
                "{} — picked up live as you edit it",
                themes_path.display()
            ))
            .subtitle_selectable(true)
            .build();
        let open_button = gtk::Button::from_icon_name("folder-open-symbolic");
        open_button.set_valign(gtk::Align::Center);
        open_button.add_css_class("flat");
        open_button.set_tooltip_text(Some("Open the themes folder"));
        {
            let dir = themes_path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(themes::config_dir);
            open_button.connect_clicked(move |_| {
                let _ = std::fs::create_dir_all(&dir);
                let uri = gio::File::for_path(&dir).uri();
                let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
            });
        }
        themes_row.add_suffix(&open_button);
        group.add(&themes_row);

        let window_group = adw::PreferencesGroup::builder()
            .title("Chrome")
            .description("Customise the tab strip, header bar, split pane cards and status bar.")
            .build();
        page.add(&window_group);
        window_group.add(&self.combo_row(
            "Tab style",
            "Chrome: attached · Underline: accent bar · Pill: floating · Segmented: capsule track",
            &[
                "Chrome".into(),
                "Underline".into(),
                "Pill".into(),
                "Segmented".into(),
            ],
            vec![
                "chrome".into(),
                "underline".into(),
                "pill".into(),
                "segmented".into(),
            ],
            "tab-style",
        ));
        window_group.add(&self.combo_row(
            "Header style",
            "Tinted: subtle contrast · Flat: seamless · Accent: theme-tinted · Glass: elevated",
            &[
                "Tinted".into(),
                "Flat".into(),
                "Accent".into(),
                "Glass".into(),
            ],
            vec![
                "tinted".into(),
                "flat".into(),
                "accent".into(),
                "glass".into(),
            ],
            "header-style",
        ));
        window_group.add(&self.combo_row(
            "Pane caption bars",
            "Show each pane's ID, folder, status badge and quick split/close buttons",
            &[
                "When split or named".into(),
                "Always".into(),
                "Never".into(),
            ],
            vec!["split".into(), "always".into(), "never".into()],
            "pane-headers",
        ));
        window_group.add(&self.switch_row(
            "Dim unfocused panes",
            "Fade the terminals that do not have the keyboard focus",
            "dim-unfocused",
        ));
        window_group.add(&self.switch_row(
            "Clean terminal mode",
            "Keep single terminals free of headers and hide the workflow bar until checkpoints exist",
            "clean-mode",
        ));
        window_group.add(&self.switch_row(
            "Show bottom status bar",
            "Live layout, pane count, working directory, model router, theme switcher and zoom",
            "show-statusbar",
        ));
        window_group.add(&self.switch_row(
            "Show subagent workflow bar",
            "Timeline of subagent tasks, questions and results above multi-pane tabs",
            "show-workflow-bar",
        ));

        let text_group = adw::PreferencesGroup::builder()
            .title("Terminal text")
            .description("Font, cursor and spacing of the terminal grid itself.")
            .build();
        page.add(&text_group);

        let font_row = adw::ActionRow::builder()
            .title("Font")
            .subtitle("Monospace font and size used by every terminal")
            .build();
        let font_dialog = gtk::FontDialog::builder().title("Terminal font").build();
        let font_btn = gtk::FontDialogButton::builder()
            .dialog(&font_dialog)
            .valign(gtk::Align::Center)
            .use_font(true)
            .font_desc(&pango::FontDescription::from_string(
                &self.config.borrow().get_str("font"),
            ))
            .build();
        {
            let state = self.clone();
            font_btn.connect_font_desc_notify(move |btn| {
                if let Some(desc) = btn.font_desc() {
                    state.set_val("font", Value::String(desc.to_str().to_string()));
                }
            });
        }
        font_row.add_suffix(&font_btn);
        text_group.add(&font_row);

        text_group.add(&self.spin_row(
            "Font scale",
            "Zoom kept across restarts",
            "font-scale",
            0.5,
            3.0,
            0.05,
            2,
        ));
        text_group.add(&self.combo_row(
            "Cursor",
            "Shape of the text cursor",
            &["Block".into(), "Beam".into(), "Underline".into()],
            vec!["block".into(), "ibeam".into(), "underline".into()],
            "cursor-shape",
        ));
        text_group.add(&self.switch_row(
            "Cursor in the accent colour",
            "Draw the cursor with the theme's accent instead of the foreground colour",
            "cursor-accent",
        ));
        text_group.add(&self.switch_row(
            "Blinking cursor",
            "Blink the cursor when idle",
            "cursor-blink",
        ));
        text_group.add(&self.combo_row(
            "Bell",
            "Flash the pane on a bell, or nothing",
            &["Visual".into(), "None".into()],
            vec!["visual".into(), "none".into()],
            "bell",
        ));

        page
    }

    /// Nerd knobs: real options, but nothing a first run should have to read.
    fn build_advanced_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Advanced")
            .icon_name("choab-settings-symbolic")
            .build();

        let geometry = adw::PreferencesGroup::builder()
            .title("Geometry")
            .description("Fine-tuning for dense or spacious setups.")
            .build();
        page.add(&geometry);
        geometry.add(&self.spin_row(
            "Line height",
            "Vertical spacing multiplier for terminal rows (0.95 – 1.50)",
            "line-height",
            0.95,
            1.50,
            0.05,
            2,
        ));
        geometry.add(&self.spin_row(
            "Text padding",
            "Space around the text inside a pane, in pixels",
            "padding",
            0.0,
            40.0,
            2.0,
            0,
        ));
        geometry.add(&self.spin_row(
            "Split pane gap",
            "Space around split pane cards in pixels (0 for hairline dividers)",
            "pane-gap",
            0.0,
            12.0,
            1.0,
            0,
        ));
        geometry.add(&self.spin_row(
            "Window opacity",
            "0.5 – 1.0, needs a compositor",
            "opacity",
            0.5,
            1.0,
            0.02,
            2,
        ));

        let scrollback = adw::PreferencesGroup::builder()
            .title("Scrollback")
            .description("History kept per pane; large values cost memory in every terminal.")
            .build();
        page.add(&scrollback);
        scrollback.add(&self.spin_row(
            "Scrollback lines",
            "Lines kept in each terminal's history",
            "scrollback",
            1000.0,
            500000.0,
            1000.0,
            0,
        ));
        scrollback.add(&self.switch_row(
            "Inline checkpoint row highlights",
            "Tint historical checkpoint lines in scrollback (never drawn over the cursor line)",
            "show-inline-checkpoints",
        ));

        page
    }

    fn build_agents_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Agents & Models")
            .icon_name("system-run-symbolic")
            .build();

        let layout_group = adw::PreferencesGroup::builder()
            .title("Workspace & Sub-Agent Layout")
            .description(
                "Open pure terminals with no Brain panel, or use the two-zone Brain + Scrollable Sub-Agents layout. Drag the bottom border of any card to resize its height freely.",
            )
            .build();
        page.add(&layout_group);

        layout_group.add(&self.combo_row(
            "Default multi-pane mode",
            "Terminals Only: full-width scrollable terminals with no Brain · Brain + Sub-Agents: left coordinator + right sub-agents",
            &[
                "Terminals Only (No Brain)".into(),
                "Brain + Sub-Agents".into(),
            ],
            vec!["terminals".into(), "brain".into()],
            "workspace-mode",
        ));
        layout_group.add(&self.spin_row(
            "Default scrollable card height",
            "Initial height in pixels for scrollable terminal / sub-agent cards (drag any card's bottom edge to resize)",
            "subagent-height",
            140.0,
            1200.0,
            20.0,
            0,
        ));

        let models_group = adw::PreferencesGroup::builder()
            .title("Pi Model Routing & Auto-Mode")
            .description(
                "Discovered from ~/.pi/agent/ and persisted in ~/.config/choab-terminal/config.json. Auto-Mode routes tasks to the right model automatically.",
            )
            .build();
        page.add(&models_group);

        models_group.add(&self.combo_row(
            "Model selection mode",
            "Auto: route by task category & Pi models · Pi Default: use ~/.pi/agent/settings.json defaultModel · Manual: use role overrides",
            &[
                "Auto (Task Category + Pi Models)".into(),
                "Pi Default Model".into(),
                "Manual Role Overrides".into(),
            ],
            vec!["auto".into(), "pi-default".into(), "manual".into()],
            "agent-model-mode",
        ));

        let discovered = self.config.borrow().discover_pi_models_scored();
        let build_model_choices = |include_auto: bool, current: &str| -> (Vec<String>, Vec<String>) {
            let mut labels = Vec::new();
            let mut values = Vec::new();
            if include_auto {
                labels.push("Auto (smart fallback / Pi default)".to_string());
                values.push("auto".to_string());
            }
            for m in &discovered {
                let tag = if m.is_default { " ★" } else { "" };
                let est = if m.cost_estimated { "~" } else { "" };
                labels.push(format!(
                    "{}{}  ·  Eff {}% / Val {}% ({}${:.2}/${:.2})  ·  {}",
                    m.label, tag, m.efficacy, m.value_score, est, m.input_cost, m.output_cost, m.id
                ));
                values.push(m.id.clone());
            }
            if !current.is_empty() && !values.iter().any(|v| v == current) {
                labels.push(format!("{current} (custom)"));
                values.push(current.to_string());
            }
            (labels, values)
        };

        for (title, subtitle, key, include_auto) in [
            (
                "Fast & mechanical tasks",
                "Boilerplate, docs, build scripts, quick fixes (role: fast)",
                "model-fast",
                true,
            ),
            (
                "UI, frontend & product polish",
                "GTK4, CSS, web components, visual design and UX (role: ui)",
                "model-ui",
                true,
            ),
            (
                "Hard reasoning & architecture",
                "Rust core, parsers, concurrency, algorithms and complex debugging (role: reasoning)",
                "model-reasoning",
                true,
            ),
            (
                "Testing, QA & review",
                "Test suites, verification, audits and diff review (role: review)",
                "model-review",
                true,
            ),
            (
                "Default fallback model",
                "Used when a task does not match a specialized category (role: default)",
                "model-default",
                true,
            ),
        ] {
            let cur = self.config.borrow().get_str(key);
            let (labels, values) = build_model_choices(include_auto, &cur);
            models_group.add(&self.combo_row(title, subtitle, &labels, values, key));
        }

        page
    }

    fn build_shell_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Shell & closing")
            .icon_name("choab-terminal-symbolic")
            .build();

        let group = adw::PreferencesGroup::builder()
            .title("What runs in a new terminal")
            .description(format!(
                "Empty fields fall back to $SHELL and your home folder. Settings file: {}",
                choab_core::config::config_file().display()
            ))
            .build();
        page.add(&group);
        group.add(&self.entry_row(
            "Shell",
            "Absolute path, e.g. /bin/bash or /usr/bin/fish",
            "shell",
        ));
        group.add(&self.entry_row(
            "Starting folder",
            "~ and $VARS are expanded",
            "start-dir",
        ));

        let behaviour = adw::PreferencesGroup::builder()
            .title("Closing panels and windows")
            .build();
        page.add(&behaviour);
        behaviour.add(&self.switch_row(
            "Keep the pane after a command ends",
            "Saved workspace commands leave you at a shell instead of closing the pane",
            "keep-open",
        ));
        behaviour.add(&self.switch_row(
            "Close the pane when its shell exits",
            "Typing exit closes that pane, the tab when it was the last one, and the window when it was the last tab",
            "close-on-exit",
        ));
        behaviour.add(&self.switch_row_multi(
            "Ask before closing running programs",
            "Confirm when a pane, tab or the window would end a command that is still running",
            &["confirm-close", "confirm-exit"],
        ));

        page
    }

    fn build_layout_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Workspace")
            .icon_name("choab-layouts-symbolic")
            .build();

        let group = adw::PreferencesGroup::builder().title("Sidebar").build();
        page.add(&group);
        group.add(&self.switch_row(
            "Show the sidebar",
            "Folder browser and workspaces",
            "show-sidebar",
        ));
        group.add(&self.spin_row(
            "Sidebar width",
            "In pixels; drag the divider to change it",
            "sidebar-width",
            120.0,
            520.0,
            10.0,
            0,
        ));
        group.add(&self.switch_row(
            "Show hidden folders",
            "Dotfolders in the browser",
            "show-hidden",
        ));

        let session = adw::PreferencesGroup::builder()
            .title("Workspaces and session")
            .description("Workspaces are saved with their tabs, panes, folders and commands.")
            .build();
        page.add(&session);
        session.add(&self.switch_row(
            "Restore the last session on start",
            "Reopen the tabs and panes you had when Choab Terminal closed",
            "restore-session",
        ));

        let storage = adw::PreferencesGroup::builder()
            .title("App files and storage")
            .description("Every layout, workspace, setting, theme and sub-agent relay file lives on your disk here.")
            .build();
        page.add(&storage);

        let add_path_row = |title: &str, path: std::path::PathBuf, open_dir: std::path::PathBuf| {
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(path.display().to_string())
                .subtitle_selectable(true)
                .build();

            let copy_btn = gtk::Button::from_icon_name("edit-copy-symbolic");
            copy_btn.set_valign(gtk::Align::Center);
            copy_btn.add_css_class("flat");
            copy_btn.set_tooltip_text(Some("Copy full path"));
            {
                let full = path.display().to_string();
                copy_btn.connect_clicked(move |_| {
                    if let Some(d) = gtk::gdk::Display::default() {
                        d.clipboard().set_text(&full);
                    }
                });
            }
            row.add_suffix(&copy_btn);

            let open_btn = gtk::Button::from_icon_name("folder-open-symbolic");
            open_btn.set_valign(gtk::Align::Center);
            open_btn.add_css_class("flat");
            open_btn.set_tooltip_text(Some("Open folder in file manager"));
            open_btn.connect_clicked(move |_| {
                let _ = std::fs::create_dir_all(&open_dir);
                let uri = gio::File::for_path(&open_dir).uri();
                let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
            });
            row.add_suffix(&open_btn);
            storage.add(&row);
        };

        let layouts_dir = choab_core::layouts::default_dir();
        add_path_row("Saved layout files", layouts_dir.clone(), layouts_dir);
        let cfg_file = choab_core::config::config_file();
        add_path_row(
            "Config, workspaces & history",
            cfg_file,
            choab_core::config::config_dir(),
        );
        let themes_file = choab_core::themes::user_themes_path();
        add_path_row("User themes", themes_file, choab_core::config::config_dir());
        let rt_dir = crate::paths::runtime_dir();
        add_path_row("Runtime & sub-agent relay", rt_dir.clone(), rt_dir);

        page
    }

    // -- theme editor ----------------------------------------------------
    fn build_editor_page(self: &Rc<Self>) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::builder()
            .title("Theme editor")
            .icon_name("choab-settings-symbolic")
            .build();

        let manage = adw::PreferencesGroup::builder()
            .title("Your themes")
            .description(
                "Saved to themes.json next to config.json and applied live; hand-edit the file and it is picked up too.",
            )
            .build();
        page.add(&manage);

        let edit_row = adw::ComboRow::builder()
            .title("Editing")
            .subtitle("A draft becomes a theme when you save it with a name")
            .build();
        manage.add(&edit_row);
        {
            let state = self.clone();
            edit_row.connect_selected_notify(move |r| {
                if state.editor_loading.get() {
                    return;
                }
                let idx = r.selected() as usize;
                let target = state
                    .editor_values
                    .borrow()
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| "__draft__".into());
                if target == "__draft__" {
                    *state.edit_target_id.borrow_mut() = None;
                    if let Some(btn) = state.delete_button.borrow().as_ref() {
                        btn.set_sensitive(false);
                    }
                    return;
                }
                *state.edit_target_id.borrow_mut() = Some(target.clone());
                let theme = themes::get(Some(&target));
                if theme.custom() {
                    state.seed_editor(&theme, &theme.name);
                }
                if let Some(btn) = state.delete_button.borrow().as_ref() {
                    btn.set_sensitive(true);
                }
            });
        }
        *self.edit_row.borrow_mut() = Some(edit_row);

        let seed_row = adw::ActionRow::builder()
            .title("Start from the current theme")
            .subtitle("Copy the window's colours into the draft as a base")
            .build();
        let seed_button = gtk::Button::from_icon_name("edit-copy-symbolic");
        seed_button.add_css_class("flat");
        seed_button.set_valign(gtk::Align::Center);
        seed_button.set_tooltip_text(Some("Copy the current theme into the draft"));
        {
            let state = self.clone();
            seed_button.connect_clicked(move |_| {
                state.seed_from_current();
            });
        }
        seed_row.add_suffix(&seed_button);
        manage.add(&seed_row);

        let delete_row = adw::ActionRow::builder()
            .title("Delete this theme")
            .subtitle("Removes the selected theme from themes.json")
            .build();
        let delete_button = gtk::Button::from_icon_name("user-trash-symbolic");
        delete_button.add_css_class("flat");
        delete_button.set_valign(gtk::Align::Center);
        delete_button.set_sensitive(false);
        {
            let state = self.clone();
            delete_button.connect_clicked(move |_| {
                state.delete_current_theme();
            });
        }
        delete_row.add_suffix(&delete_button);
        manage.add(&delete_row);
        *self.delete_button.borrow_mut() = Some(delete_button);

        let colours = adw::PreferencesGroup::builder()
            .title("Colours")
            .description(
                "Header, sidebar and borders derive from background and foreground; override them below if you want.",
            )
            .build();
        page.add(&colours);

        for (key, title, subtitle) in [
            ("bg", "Background", "Window, header, tab strip and terminal"),
            ("fg", "Foreground", "Default text and icons"),
            ("accent", "Accent", "Focus rings, underline tabs, highlights"),
            ("cursor", "Cursor", "Leave it to the accent unless you change it"),
        ] {
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(subtitle)
                .build();
            let picker = make_picker(None);
            row.add_suffix(&picker);
            colours.add(&row);
            self.pickers.borrow_mut().insert(key.into(), picker);
        }

        let kind_row = adw::ComboRow::builder()
            .title("Variant")
            .subtitle("Dark or light affects how derived colours are mixed")
            .model(&gtk::StringList::new(&["Dark", "Light"]))
            .build();
        colours.add(&kind_row);
        *self.kind_row.borrow_mut() = Some(kind_row);

        // 16-colour ANSI palette
        let palette_expander = adw::ExpanderRow::builder()
            .title("Terminal palette")
            .subtitle("The 16 ANSI colours programs print with")
            .build();
        let palette_group = adw::PreferencesGroup::new();
        palette_group.add(&palette_expander);
        page.add(&palette_group);

        let holder = gtk::Box::new(gtk::Orientation::Vertical, 6);
        holder.set_margin_top(6);
        holder.set_margin_bottom(6);
        holder.set_margin_start(12);
        holder.set_margin_end(12);
        let grid = gtk::Grid::builder()
            .column_spacing(6)
            .row_spacing(6)
            .column_homogeneous(true)
            .build();
        for index in 0..16 {
            let btn = make_picker(Some(index));
            grid.attach(&btn, (index % 8) as i32, (index / 8) as i32, 1, 1);
            self.palette_buttons.borrow_mut().push(btn);
        }
        holder.append(&grid);
        palette_expander.add_row(&holder);

        // Chrome overrides
        let overrides_expander = adw::ExpanderRow::builder()
            .title("Colour overrides")
            .subtitle("Pin specific chrome colours instead of the derived ones")
            .build();
        let overrides_group = adw::PreferencesGroup::new();
        overrides_group.add(&overrides_expander);
        page.add(&overrides_group);

        for (key, title) in [
            ("header", "Header and tab strip"),
            ("sidebar", "Sidebar"),
            ("term-bg", "Terminal background"),
            ("term-fg", "Terminal foreground"),
        ] {
            let row = adw::ActionRow::builder().title(title).build();
            let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
            let picker = make_picker(None);
            picker.set_sensitive(false);
            {
                let p = picker.clone();
                switch.connect_state_set(move |_sw, state| {
                    p.set_sensitive(state);
                    glib::Propagation::Proceed
                });
            }
            row.add_suffix(&switch);
            row.add_suffix(&picker);
            self.override_switches.borrow_mut().insert(key.into(), switch);
            self.override_pickers.borrow_mut().insert(key.into(), picker);
            overrides_expander.add_row(&row);
        }

        let save_group = adw::PreferencesGroup::builder().title("Save").build();
        page.add(&save_group);
        let name_row = adw::EntryRow::builder()
            .title("Theme name")
            .show_apply_button(false)
            .build();
        save_group.add(&name_row);
        *self.name_row.borrow_mut() = Some(name_row);

        let save_button = gtk::Button::with_label("Save theme");
        save_button.add_css_class("suggested-action");
        save_button.add_css_class("pill");
        save_button.set_halign(gtk::Align::Center);
        save_button.set_margin_top(6);
        save_button.set_margin_bottom(6);
        {
            let state = self.clone();
            save_button.connect_clicked(move |_| {
                state.save_theme();
            });
        }
        save_group.add(&save_button);

        page
    }

    fn refresh_theme_rows(&self) {
        let Some(theme_row) = self.theme_row.borrow().clone() else {
            return;
        };
        self.theme_loading.set(true);
        let order = themes::order();
        let names = themes::names();
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        *self.theme_values.borrow_mut() = order.clone();
        theme_row.set_model(Some(&gtk::StringList::new(&name_refs)));
        let current = self.config.borrow().get_str("theme");
        let idx = order.iter().position(|v| v == &current).unwrap_or(0);
        theme_row.set_selected(idx as u32);
        self.theme_loading.set(false);
        self.refresh_editor_combo();
    }

    fn refresh_editor_combo(&self) {
        let Some(edit_row) = self.edit_row.borrow().clone() else {
            return;
        };
        let ids = themes::user_theme_ids();
        let mut values = vec!["__draft__".to_string()];
        values.extend(ids.clone());
        let mut labels = vec!["New draft…".to_string()];
        for id in &ids {
            labels.push(themes::get(Some(id)).name);
        }
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        *self.editor_values.borrow_mut() = values;
        self.editor_loading.set(true);
        edit_row.set_model(Some(&gtk::StringList::new(&label_refs)));
        let target = self.edit_target_id.borrow().clone();
        if let Some(target) = target.filter(|t| ids.contains(t)) {
            let pos = ids.iter().position(|x| x == &target).unwrap_or(0) + 1;
            edit_row.set_selected(pos as u32);
        } else {
            *self.edit_target_id.borrow_mut() = None;
            if let Some(btn) = self.delete_button.borrow().as_ref() {
                btn.set_sensitive(false);
            }
            edit_row.set_selected(0);
        }
        self.editor_loading.set(false);
    }

    fn seed_from_current(&self) {
        let current_id = self.config.borrow().get_str("theme");
        let mut base = themes::get(Some(&current_id));
        if !base.custom() {
            base = themes::get(Some("dracula"));
        }
        self.select_editor_target(None);
        self.seed_editor(&base, &format!("{} copy", base.name));
    }

    fn select_editor_target(&self, target_id: Option<String>) {
        self.editor_loading.set(true);
        *self.edit_target_id.borrow_mut() = target_id.clone();
        let mut index = 0;
        if let Some(ref tid) = target_id {
            if let Some(pos) = self.editor_values.borrow().iter().position(|x| x == tid) {
                index = pos;
            }
        }
        if let Some(row) = self.edit_row.borrow().as_ref() {
            row.set_selected(index as u32);
        }
        if let Some(btn) = self.delete_button.borrow().as_ref() {
            btn.set_sensitive(
                target_id
                    .as_deref()
                    .is_some_and(themes::is_user),
            );
        }
        self.editor_loading.set(false);
    }

    fn seed_editor(&self, theme: &themes::Theme, name: &str) {
        self.editor_loading.set(true);
        let pickers = self.pickers.borrow();
        if let Some(p) = pickers.get("bg") {
            p.set_rgba(&rgba_of(&theme.bg));
        }
        if let Some(p) = pickers.get("fg") {
            p.set_rgba(&rgba_of(&theme.fg));
        }
        if let Some(p) = pickers.get("accent") {
            let c = if !theme.accent.is_empty() {
                &theme.accent
            } else {
                &theme.fg
            };
            p.set_rgba(&rgba_of(c));
        }
        if let Some(p) = pickers.get("cursor") {
            let c = if !theme.cursor.is_empty() {
                &theme.cursor
            } else if !theme.accent.is_empty() {
                &theme.accent
            } else {
                &theme.fg
            };
            p.set_rgba(&rgba_of(c));
        }
        if let Some(kind_row) = self.kind_row.borrow().as_ref() {
            kind_row.set_selected(if theme.kind == "light" { 1 } else { 0 });
        }
        for (index, button) in self.palette_buttons.borrow().iter().enumerate() {
            let colour = theme
                .palette
                .get(index)
                .map(String::as_str)
                .unwrap_or(&theme.fg);
            button.set_rgba(&rgba_of(colour));
        }
        let dark = theme.kind == "dark";
        let derived = [
            (
                "header",
                &theme.header,
                themes::mix(&theme.bg, &theme.fg, if dark { 0.06 } else { 0.05 }),
            ),
            (
                "sidebar",
                &theme.sidebar,
                themes::mix(&theme.bg, &theme.fg, if dark { 0.035 } else { 0.025 }),
            ),
            ("term-bg", &theme.term_bg, theme.bg.clone()),
            ("term-fg", &theme.term_fg, theme.fg.clone()),
        ];
        let switches = self.override_switches.borrow();
        let ov_pickers = self.override_pickers.borrow();
        for (key, current, default) in derived {
            let pinned = !current.is_empty() && current != &default;
            if let Some(sw) = switches.get(key) {
                sw.set_active(pinned);
            }
            if let Some(p) = ov_pickers.get(key) {
                p.set_sensitive(pinned);
                p.set_rgba(&rgba_of(if current.is_empty() {
                    &default
                } else {
                    current
                }));
            }
        }
        if !name.is_empty() {
            if let Some(name_row) = self.name_row.borrow().as_ref() {
                name_row.set_text(name);
            }
        }
        self.editor_loading.set(false);
    }

    fn save_theme(&self) {
        let name = self
            .name_row
            .borrow()
            .as_ref()
            .map(|r| r.text().trim().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            self.toast("Give the theme a name first");
            return;
        }
        let slug: String = name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let slug = if slug.is_empty() {
            "theme".to_string()
        } else {
            slug
        };

        let pickers = self.pickers.borrow();
        let bg = pickers.get("bg").map(hex_of).unwrap_or_else(|| "#282a36".into());
        let fg = pickers.get("fg").map(hex_of).unwrap_or_else(|| "#f8f8f2".into());
        let accent = pickers.get("accent").map(hex_of).unwrap_or_else(|| fg.clone());
        let cursor = pickers.get("cursor").map(hex_of).unwrap_or_default();
        let kind = if self
            .kind_row
            .borrow()
            .as_ref()
            .is_some_and(|r| r.selected() == 1)
        {
            "light"
        } else {
            "dark"
        };
        let palette: Vec<String> = self.palette_buttons.borrow().iter().map(hex_of).collect();

        let mut entry = json!({
            "name": name,
            "kind": kind,
            "bg": bg,
            "fg": fg,
            "accent": accent,
            "palette": palette,
        });
        if !cursor.is_empty() && cursor != accent {
            entry["cursor"] = Value::String(cursor);
        }
        let switches = self.override_switches.borrow();
        let ov_pickers = self.override_pickers.borrow();
        for (key, sw) in switches.iter() {
            if sw.is_active() {
                if let Some(p) = ov_pickers.get(key) {
                    entry[key] = Value::String(hex_of(p));
                }
            }
        }

        let target_id = self
            .edit_target_id
            .borrow()
            .clone()
            .unwrap_or_else(|| format!("{}{slug}", themes::USER_PREFIX));
        let Some(theme) = themes::from_dict(&target_id, &entry) else {
            self.toast("Could not build a theme from those colours");
            return;
        };
        if let Err(err) = themes::upsert_user_theme(&theme) {
            self.toast(&format!("Could not write themes.json: {err}"));
            return;
        }
        themes::reload_user_themes();
        self.refresh_theme_rows();
        self.select_editor_target(Some(theme.id.clone()));
        self.set_val("theme", Value::String(theme.id));
        self.toast(&format!("Saved “{}” to themes.json", theme.name));
    }

    fn delete_current_theme(&self) {
        let Some(target) = self.edit_target_id.borrow().clone() else {
            return;
        };
        if !themes::is_user(&target) {
            return;
        }
        let _ = themes::delete_user_theme(&target);
        themes::reload_user_themes();
        if self.config.borrow().get_str("theme") == target {
            self.set_val("theme", Value::String("dracula".into()));
        }
        self.select_editor_target(None);
        self.refresh_theme_rows();
        self.toast("Deleted from themes.json");
    }

    fn toast(&self, title: &str) {
        self.dialog.add_toast(adw::Toast::new(title));
    }
}

fn make_picker(index: Option<usize>) -> gtk::ColorDialogButton {
    let dialog = gtk::ColorDialog::new();
    let button = gtk::ColorDialogButton::builder()
        .dialog(&dialog)
        .valign(gtk::Align::Center)
        .build();
    if let Some(index) = index {
        button.set_tooltip_text(Some(&format!("ANSI colour {index}")));
    }
    button
}

fn rgba_of(hex: &str) -> gdk::RGBA {
    gdk::RGBA::parse(hex).unwrap_or_else(|_| gdk::RGBA::new(0.0, 0.0, 0.0, 1.0))
}

fn hex_of(button: &gtk::ColorDialogButton) -> String {
    let rgba = button.rgba();
    format!(
        "#{:02x}{:02x}{:02x}",
        (rgba.red() * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgba.green() * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgba.blue() * 255.0).round().clamp(0.0, 255.0) as u8
    )
}
