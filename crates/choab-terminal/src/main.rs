//! Choab Terminal — terminals, layouts, workspaces and subagent panes with
//! synchronized scrollback workflows.

mod browser;
mod editor;
mod icons;
mod panes;
mod paths;
mod prefs;
mod segmented;
mod style;
mod tabstrip;
mod terminal;
mod window;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use serde_json::Value;

thread_local! {
    static THEME_PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static THEME_MONITOR: RefCell<Option<gio::FileMonitor>> = const { RefCell::new(None) };
}

pub const APP_ICON_SVG: &str = include_str!("../assets/choab-terminal.svg");

#[derive(Default, Debug, Clone)]
struct PaneSpec {
    id: Option<String>,
    cwd: Option<String>,
    cmd: Option<String>,
    title: Option<String>,
    split: Option<String>,
    height: Option<i32>,
    model: Option<String>,
}

/// What the command line asked for.
#[derive(Default, Debug, Clone)]
struct Request {
    cwd: Option<PathBuf>,
    layout: Option<PathBuf>,
    workspace: Option<String>,
    mode: Option<String>,
    edit: bool,
    demo_workflow: bool,
    list_panes: bool,
    all_tabs: bool,
    from_pane: Option<String>,
    tab_id: Option<usize>,
    brain_mode: Option<bool>,
    terminal: Option<String>,
    type_into: Option<(String, String, bool, Option<String>)>,
    read: Option<(String, usize)>,
    title: Option<(String, String)>,
    send: Option<(String, String, Option<String>)>,
    pane: Option<PaneSpec>,
    mark: Option<(String, String, Option<String>)>,
    jump: Option<String>,
    stop_pane: Option<String>,
    close_pane: Option<String>,
    move_pane: Option<(String, String)>,
    layouts_cmd: Option<(String, Option<String>)>,
}

/// Resolve a pane id for client-side fast-path `read` using `panes.json`,
/// strictly scoping to the caller's mother tab when `origin_pane` or `origin_tab_id` is known.
/// Returns `Some(Ok(resolved_id))` when resolved, `Some(Err(()))` when mother tab is known
/// and `id` does NOT exist in that mother tab (must not leak another tab's mirror), or `None`
/// if `panes.json` has no matching context.
fn resolve_read_id_in_entries(
    arr: &[Value],
    id: &str,
    origin_pane: Option<&str>,
    origin_tab_id: Option<usize>,
) -> Option<Result<String, ()>> {
    let mother_loc: Option<(Option<u64>, u64)> = if let Some(pid) = origin_pane.filter(|s| !s.is_empty()) {
        arr.iter()
            .find(|e| {
                e.get("id").and_then(Value::as_str) == Some(pid)
                    || e.get("spawnId").and_then(Value::as_str) == Some(pid)
            })
            .and_then(|e| {
                let tid = e.get("tabId").and_then(Value::as_u64)?;
                let lid = e.get("layoutId").and_then(Value::as_u64);
                Some((lid, tid))
            })
            .or_else(|| origin_tab_id.map(|t| (None, t as u64)))
    } else {
        origin_tab_id.map(|t| (None, t as u64))
    };

    if let Some((m_lid, m_tid)) = mother_loc {
        let in_mother = |e: &&Value| -> bool {
            let tid_ok = e.get("tabId").and_then(Value::as_u64) == Some(m_tid);
            let lid_ok = m_lid.is_none() || e.get("layoutId").and_then(Value::as_u64) == m_lid;
            tid_ok && lid_ok
        };
        if let Some(found) = arr
            .iter()
            .filter(in_mother)
            .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
            .or_else(|| {
                arr.iter().filter(in_mother).find(|e| {
                    e.get("alias").and_then(Value::as_str) == Some(id)
                        || e.get("spawnId").and_then(Value::as_str) == Some(id)
                })
            })
        {
            if let Some(resolved) = found.get("id").and_then(Value::as_str) {
                return Some(Ok(resolved.to_string()));
            }
        }
        return Some(Err(()));
    }

    // External CLI call (no mother tab context): prefer active tab, then any tab.
    if let Some(found) = arr
        .iter()
        .filter(|e| e.get("tabActive").and_then(Value::as_bool) == Some(true))
        .find(|e| {
            e.get("id").and_then(Value::as_str) == Some(id)
                || e.get("alias").and_then(Value::as_str) == Some(id)
        })
        .or_else(|| arr.iter().find(|e| e.get("id").and_then(Value::as_str) == Some(id)))
    {
        if let Some(resolved) = found.get("id").and_then(Value::as_str) {
            return Some(Ok(resolved.to_string()));
        }
    }
    None
}

fn resolve_read_id_from_panes_json(
    id: &str,
    origin_pane: Option<&str>,
    origin_tab_id: Option<usize>,
) -> Option<Result<String, ()>> {
    let raw = std::fs::read_to_string(paths::panes_json_path()).ok()?;
    let arr: Vec<Value> = serde_json::from_str(&raw).ok()?;
    resolve_read_id_in_entries(&arr, id, origin_pane, origin_tab_id)
}

fn main() -> glib::ExitCode {
    let (request, early) = parse_args();
    if let Some(early) = early {
        print!("{early}");
        return glib::ExitCode::SUCCESS;
    }

    // Fast path for `read`: read the on-disk mirror directly on the client side
    // (stripping trailing blank screen rows) so `choab-terminal read <id> --tail N`
    // always returns the actual last N lines of output in <1ms, while respecting
    // mother-tab containment via `panes.json`.
    if let Some((ref id, tail)) = request.read {
        let origin_pane = request.from_pane.clone().or_else(|| {
            std::env::var("CHOAB_PANE_ID")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
        let origin_tab_id = request.tab_id.or_else(|| {
            std::env::var("CHOAB_TAB_ID")
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
        });
        let target_id = match resolve_read_id_from_panes_json(
            id,
            origin_pane.as_deref(),
            origin_tab_id,
        ) {
            Some(Ok(resolved)) => Some(resolved),
            Some(Err(())) => None, // Not in mother tab; defer to server so we never leak another tab
            None => Some(id.clone()),
        };
        if let Some(ref resolved) = target_id {
            if let Ok(text) = std::fs::read_to_string(paths::mirror_path(resolved)) {
                let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
                while lines.last().is_some_and(|l| l.is_empty()) {
                    lines.pop();
                }
                let start = lines.len().saturating_sub(tail);
                println!("{}", lines[start..].join("\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
    }

    let app = adw::Application::builder()
        .application_id(choab_core::config::APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE | gio::ApplicationFlags::SEND_ENVIRONMENT)
        .build();

    app.connect_startup(|app| {
        paths::clean_runtime_dir();
        install_app_icon();
        icons::install();
        choab_core::themes::reload_user_themes();
        load_css();
        apply_theme();
        watch_user_themes();

        let quit_action = gio::SimpleAction::new("quit", None);
        {
            let app_weak = app.downgrade();
            quit_action.connect_activate(move |_, _| {
                if window::live_windows().is_empty() {
                    if let Some(a) = app_weak.upgrade() {
                        a.quit();
                    }
                    return;
                }
                window::request_quit_all();
            });
        }
        app.add_action(&quit_action);
        app.set_accels_for_action("app.quit", &["<Control>q"]);

        let prefs_action = gio::SimpleAction::new("preferences", None);
        prefs_action.connect_activate(move |_, _| {
            if let Some(w) = window::live_windows().first() {
                w.open_preferences();
            }
        });
        app.add_action(&prefs_action);
    });

    app.connect_command_line(move |app, command_line| {
        let mut argv: Vec<String> = command_line
            .arguments()
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        if !argv.is_empty() {
            argv.remove(0);
        }
        let (request, early) = parse_args_from(argv);
        if let Some(text) = early {
            command_line.print_literal(&text);
            return glib::ExitCode::SUCCESS;
        }
        serve_request(app, command_line, request)
    });

    app.run()
}

fn ensure_primary_window(
    app: &adw::Application,
    config: &Rc<RefCell<choab_core::config::Config>>,
) -> Rc<window::Window> {
    if let Some(w) = window::live_windows().first() {
        return w.clone();
    }
    let w = create_and_register_window(app, config.clone());
    w.new_tab(None);
    w
}

fn serve_request(
    app: &adw::Application,
    cmd_line: &gio::ApplicationCommandLine,
    request: Request,
) -> glib::ExitCode {
    let windows = window::live_windows();
    let config = windows
        .first()
        .map(|w| w.config.clone())
        .unwrap_or_else(|| Rc::new(RefCell::new(choab_core::config::Config::open())));
    let caller_cwd = cmd_line.cwd();
    let origin = window::PaneOrigin {
        pane_id: request.from_pane.clone().or_else(|| {
            cmd_line
                .getenv("CHOAB_PANE_ID")
                .map(|v| v.trim().to_string())
                .filter(|s| !s.is_empty())
        }),
        tab_id: request.tab_id.or_else(|| {
            cmd_line
                .getenv("CHOAB_TAB_ID")
                .and_then(|v| v.trim().parse::<usize>().ok())
        }),
    };

    // 1. list / panes / status
    if request.list_panes {
        if windows.is_empty() {
            cmd_line.print_literal("No running Choab Terminal window.\n");
        } else {
            for w in &windows {
                cmd_line.print_literal(&w.list_panes_summary_for_origin(&origin, request.all_tabs));
            }
        }
        return glib::ExitCode::SUCCESS;
    }

    // 1.5. layouts [list|path|open|close|delete|clear-recent] [name_or_id]
    if let Some((ref action, ref target_opt)) = request.layouts_cmd {
        match action.as_str() {
            "path" | "dir" => {
                cmd_line.print_literal(&format!(
                    "{}\n",
                    choab_core::layouts::default_dir().display()
                ));
                return glib::ExitCode::SUCCESS;
            }
            "clear-recent" => {
                config.borrow_mut().clear_recent_layouts();
                for w in &windows {
                    w.refresh_layouts_sidebar();
                }
                cmd_line.print_literal("ok: cleared previous layouts history\n");
                return glib::ExitCode::SUCCESS;
            }
            "delete" | "delete-file" | "del" => {
                if let Some(ref target) = target_opt {
                    let mut candidate = PathBuf::from(expand(target));
                    if !candidate.exists() {
                        let in_dir = choab_core::layouts::default_dir()
                            .join(format!("{}.json", target.trim_end_matches(".json")));
                        if in_dir.exists() {
                            candidate = in_dir;
                        }
                    }
                    if candidate.is_file() {
                        match choab_core::layouts::delete_file(&candidate) {
                            Ok(()) => {
                                config.borrow_mut().remove_recent_layout_by_path(&candidate);
                                for w in &windows {
                                    w.refresh_layouts_sidebar();
                                }
                                cmd_line.print_literal(&format!(
                                    "ok: deleted layout file {}\n",
                                    candidate.display()
                                ));
                                return glib::ExitCode::SUCCESS;
                            }
                            Err(err) => {
                                cmd_line.printerr_literal(&format!(
                                    "choab-terminal: could not delete {}: {err}\n",
                                    candidate.display()
                                ));
                                return glib::ExitCode::FAILURE;
                            }
                        }
                    }
                    cmd_line.printerr_literal(&format!(
                        "choab-terminal: no saved layout file matching {target:?} (dir: {})\n",
                        choab_core::layouts::default_dir().display()
                    ));
                    return glib::ExitCode::FAILURE;
                }
            }
            "close" | "rm" | "stop" => {
                if let Some(ref target) = target_opt {
                    for w in &windows {
                        if w.close_layout_by_name_or_id(target) {
                            cmd_line.print_literal(&format!("ok: closed layout {target:?}\n"));
                            return glib::ExitCode::SUCCESS;
                        }
                    }
                    cmd_line.printerr_literal(&format!(
                        "choab-terminal: no running layout matching {target:?}\n"
                    ));
                    return glib::ExitCode::FAILURE;
                }
            }
            "open" | "load" => {
                if let Some(ref target) = target_opt {
                    let win = ensure_primary_window(app, &config);
                    let mut candidate = PathBuf::from(expand(target));
                    if !candidate.exists() {
                        let in_dir = choab_core::layouts::default_dir()
                            .join(format!("{}.json", target.trim_end_matches(".json")));
                        if in_dir.exists() {
                            candidate = in_dir;
                        }
                    }
                    if candidate.exists() {
                        if let Ok(doc) = choab_core::layouts::read_file(&candidate) {
                            win.load_document_with(
                                &doc,
                                request.mode.as_deref(),
                                None,
                                Some(candidate),
                            );
                            cmd_line.print_literal(&format!("ok: opened layout {target:?}\n"));
                            return glib::ExitCode::SUCCESS;
                        }
                    }
                    // Also check recent layouts and saved workspaces
                    let recents = win.config.borrow().recent_layouts();
                    if let Some(entry) = recents.into_iter().find(|e| {
                        e.get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|n| n.eq_ignore_ascii_case(target))
                    }) {
                        if let Some(doc) = entry.get("document") {
                            let path = entry
                                .get("path")
                                .and_then(Value::as_str)
                                .map(PathBuf::from);
                            win.load_document_with(doc, request.mode.as_deref(), Some(target), path);
                            cmd_line.print_literal(&format!(
                                "ok: reopened layout {target:?}\n"
                            ));
                            return glib::ExitCode::SUCCESS;
                        }
                    }
                    if win.config.borrow().workspaces().contains_key(target) {
                        win.open_workspace(target);
                        cmd_line.print_literal(&format!("ok: opened workspace {target:?}\n"));
                        return glib::ExitCode::SUCCESS;
                    }
                    cmd_line.printerr_literal(&format!(
                        "choab-terminal: no saved layout or workspace matching {target:?}\n"
                    ));
                    return glib::ExitCode::FAILURE;
                }
            }
            _ => {
                if let Some(w) = windows.first() {
                    cmd_line.print_literal(&w.list_layouts_summary());
                } else {
                    cmd_line.print_literal(&list_layouts_offline());
                }
                return glib::ExitCode::SUCCESS;
            }
        }
    }

    // 1.6. stop / interrupt <pane_id>
    if let Some(ref id) = request.stop_pane {
        for w in &windows {
            if w.stop_terminal_process_for_origin(id, &origin) {
                cmd_line.print_literal(&format!("ok: sent Ctrl+C interrupt to pane {id:?}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        cmd_line.printerr_literal(&format!("choab-terminal: no terminal with id {id:?}\n"));
        return glib::ExitCode::FAILURE;
    }

    // 1.7. close <pane_id>
    if let Some(ref id) = request.close_pane {
        for w in &windows {
            if let Some(term) = w.find_terminal_for_origin(id, &origin) {
                w.force_close_specific_terminal(&term);
                cmd_line.print_literal(&format!("ok: closed pane {id:?}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        cmd_line.printerr_literal(&format!("choab-terminal: no terminal with id {id:?}\n"));
        return glib::ExitCode::FAILURE;
    }

    // 1.8. move <pane_id> <tab_spec|new>
    if let Some((ref id, ref tab_spec)) = request.move_pane {
        for w in &windows {
            if w.move_terminal_by_spec_for_origin(id, tab_spec, &origin) {
                cmd_line.print_literal(&format!(
                    "ok: moved pane {id:?} to tab {tab_spec:?}\n"
                ));
                return glib::ExitCode::SUCCESS;
            }
        }
        cmd_line.printerr_literal(&format!("choab-terminal: could not move pane {id:?}\n"));
        return glib::ExitCode::FAILURE;
    }

    // 2. read <id> [--tail N]
    if let Some((ref id, tail)) = request.read {
        for window in &windows {
            if let Some(term) = window.find_terminal_for_origin(id, &origin) {
                let text = term.read_tail(tail);
                cmd_line.print_literal(&format!("{text}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        // Only fall back to arbitrary mirror file on disk when caller has no mother-tab scope
        if origin.is_empty() {
            if let Ok(text) = std::fs::read_to_string(paths::mirror_path(id)) {
                let lines: Vec<&str> = text.lines().collect();
                let start = lines.len().saturating_sub(tail);
                cmd_line.print_literal(&format!("{}\n", lines[start..].join("\n")));
                return glib::ExitCode::SUCCESS;
            }
        }
        cmd_line.printerr_literal(&format!(
            "choab-terminal: no terminal with id {id:?}\n"
        ));
        return glib::ExitCode::FAILURE;
    }

    // 3. focus a pane (--terminal <id>)
    if let Some(ref id) = request.terminal {
        for window in &windows {
            if window.focus_terminal_for_origin(id, &origin) {
                cmd_line.print_literal(&format!("ok: focused pane {id:?}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        // Auto-spawn in the caller's mother tab (or active tab if external)
        let win = ensure_primary_window(app, &config);
        let term = win.ensure_pane_for_origin(id, caller_cwd, None, None, None, &origin);
        cmd_line.print_literal(&format!("ok: created and focused pane {:?}\n", term.id()));
        return glib::ExitCode::SUCCESS;
    }

    // 4. type_into (--type <id> "text")
    if let Some((ref id, ref text, press_enter, ref step_opt)) = request.type_into {
        let win = ensure_primary_window(app, &config);
        let step = win.type_into_with_step_for_origin(
            id,
            text,
            press_enter,
            step_opt.as_deref(),
            caller_cwd,
            &origin,
        );
        if step.is_empty() {
            cmd_line.print_literal(&format!("ok: typed into pane {id:?}\n"));
        } else {
            cmd_line.print_literal(&format!(
                "ok: sent to pane {id:?} (checkpoint {step})\n"
            ));
        }
        return glib::ExitCode::SUCCESS;
    }

    // 5. send <id> "text" [--step STEP]
    if let Some((ref id, ref text, ref step_opt)) = request.send {
        let win = ensure_primary_window(app, &config);
        let step = win.type_into_with_step_for_origin(
            id,
            text,
            true,
            step_opt.as_deref(),
            caller_cwd,
            &origin,
        );
        cmd_line.print_literal(&format!(
            "ok: sent to pane {id:?} (checkpoint {step})\n"
        ));
        return glib::ExitCode::SUCCESS;
    }

    // 6. title <id> "status"
    if let Some((ref id, ref title)) = request.title {
        let win = ensure_primary_window(app, &config);
        win.set_terminal_title_for_origin(id, title, &origin);
        cmd_line.print_literal(&format!("ok: pane {id:?} status set to {title:?}\n"));
        return glib::ExitCode::SUCCESS;
    }

    // 7. mark <step> "label" [--state task|working|question|done]
    if let Some((ref step_id, ref label, ref state_opt)) = request.mark {
        let kind = state_opt
            .as_deref()
            .map(terminal::MarkerKind::from_str)
            .unwrap_or_else(|| terminal::MarkerKind::from_str(label));
        let win = ensure_primary_window(app, &config);
        win.mark_workflow_step_for_origin(step_id, label, kind, &origin);
        cmd_line.print_literal(&format!(
            "ok: stamped workflow checkpoint {step_id:?} ({})\n",
            kind.tag()
        ));
        return glib::ExitCode::SUCCESS;
    }

    // 8. jump <step|live>
    if let Some(ref step_id) = request.jump {
        if let Some(window) = windows.first() {
            window.jump_to_workflow_step_for_origin(step_id, &origin);
            cmd_line.print_literal(&format!(
                "ok: scrolled all subagent panes to {step_id:?}\n"
            ));
        }
        return glib::ExitCode::SUCCESS;
    }

    // 9. demo workflow
    if request.demo_workflow {
        let win = match windows.first() {
            Some(w) => {
                w.root.present();
                w.clone()
            }
            None => create_and_register_window(app, config),
        };
        win.launch_demo_subagent_workflow();
        cmd_line.print_literal("ok: launched 4-pane subagent workflow demo\n");
        return glib::ExitCode::SUCCESS;
    }

    // 9.5. --no-brain / --brain mode toggle
    if let Some(brain_on) = request.brain_mode {
        config.borrow_mut().set(
            "workspace-mode",
            Value::String(if brain_on { "brain" } else { "terminals" }.into()),
        );
        let has_more = request.layout.is_some()
            || request.workspace.is_some()
            || request.cwd.is_some()
            || request.pane.is_some();
        if !has_more {
            let win = ensure_primary_window(app, &config);
            win.set_tab_brain_for_origin(brain_on, &origin);
            if origin.is_empty() {
                win.root.present();
            }
            cmd_line.print_literal(&format!(
                "ok: workspace mode set to {:?}\n",
                if brain_on {
                    "brain (Brain + Sub-Agents)"
                } else {
                    "terminals (Terminals Only, No Brain)"
                }
            ));
            return glib::ExitCode::SUCCESS;
        }
        for w in &windows {
            w.set_tab_brain_for_origin(brain_on, &origin);
        }
    }

    // 10. pane [ID] [--id ID] [--cwd DIR] [--cmd CMD] [--title TEXT] [--height PX] [--model MODEL] [--split right|down|h|v]
    if let Some(ref spec) = request.pane {
        let win = ensure_primary_window(app, &config);
        let resolved_cwd = spec
            .cwd
            .as_deref()
            .map(|c| PathBuf::from(expand(c)))
            .or(caller_cwd);
        let orient = spec.split.as_deref().map(|s| match s {
            "v" | "down" | "vertical" | "bottom" => gtk::Orientation::Vertical,
            _ => gtk::Orientation::Horizontal,
        });
        let pane_id = spec.id.as_deref().unwrap_or("");
        let term = win.ensure_pane_for_origin(
            pane_id,
            resolved_cwd,
            spec.cmd.clone(),
            spec.title.clone(),
            orient,
            &origin,
        );
        if let Some(h) = spec.height.filter(|&h| h >= 110) {
            term.set_card_height(h, true);
        }
        if let Some(ref m) = spec.model {
            *term.model.borrow_mut() = m.clone();
            term.refresh_header_labels();
        }
        if spec.height.is_some() || spec.model.is_some() {
            let tid = term.id();
            win.config.borrow_mut().remember_pane(
                &tid,
                spec.model.as_deref(),
                spec.height,
                None,
                None,
            );
            win.save_session();
            win.write_panes_metadata();
        }
        if origin.is_empty() {
            win.root.present();
        }
        cmd_line.print_literal(&format!(
            "ok: pane {:?} ready (cwd: {})\n",
            term.id(),
            term.current_cwd().display()
        ));
        return glib::ExitCode::SUCCESS;
    }

    // 11. nothing specific requested: raise existing window or restore session
    let blank = request.layout.is_none()
        && request.workspace.is_none()
        && request.cwd.is_none()
        && !request.edit;
    if blank {
        if let Some(window) = windows.first() {
            window.root.present();
            return glib::ExitCode::SUCCESS;
        }
        restore_session_if_configured(app, config);
        return glib::ExitCode::SUCCESS;
    }

    // 12. open a layout, workspace, or folder in a window
    let window = match windows.first() {
        Some(window) => {
            window.root.present();
            window.clone()
        }
        None => create_and_register_window(app, config),
    };

    if let Some(ref workspace) = request.workspace {
        window.open_workspace(workspace);
        return glib::ExitCode::SUCCESS;
    }
    if let Some(ref layout) = request.layout {
        let resolved_layout = if layout.is_relative() {
            if let Some(ref base) = caller_cwd {
                let candidate = base.join(layout);
                if candidate.exists() {
                    candidate
                } else {
                    layout.clone()
                }
            } else {
                layout.clone()
            }
        } else {
            layout.clone()
        };
        match choab_core::layouts::read_file(&resolved_layout) {
            Ok(document) => {
                if request.edit {
                    if window.layouts.borrow().is_empty() {
                        window.new_tab(None);
                    }
                    window.edit_document(Some(document));
                } else {
                    window.load_document_with(
                        &document,
                        request.mode.as_deref(),
                        None,
                        Some(resolved_layout),
                    );
                }
            }
            Err(err) => {
                cmd_line.printerr_literal(&format!("choab-terminal: {err}\n"));
                if window.layouts.borrow().is_empty() {
                    window.new_tab(None);
                }
                window.error_dialog("Layout problem", &err.to_string());
                return glib::ExitCode::FAILURE;
            }
        }
        return glib::ExitCode::SUCCESS;
    }
    if request.edit {
        if window.layouts.borrow().is_empty() {
            window.new_tab(None);
        }
        window.edit_current_layout();
        return glib::ExitCode::SUCCESS;
    }
    if let Some(ref cwd) = request.cwd {
        window.new_tab(Some(cwd.clone()));
    }
    glib::ExitCode::SUCCESS
}

fn create_and_register_window(
    app: &adw::Application,
    config: Rc<RefCell<choab_core::config::Config>>,
) -> Rc<window::Window> {
    let window = window::Window::new(app, config);
    window::register_window(&window);
    connect_close(&window);
    window.root.present();
    maybe_schedule_screenshot(&window);
    window
}

pub fn connect_close(window: &Rc<window::Window>) {
    let weak = Rc::downgrade(window);
    window.root.connect_close_request(move |_| {
        if let Some(window) = weak.upgrade() {
            // First pass: stop the close and ask, listing running programs.
            if !window.quit_confirmed.get() && window.needs_quit_confirmation() {
                window.request_quit();
                return glib::Propagation::Stop;
            }
            window.save_session();
            window::unregister_window(&window);
            if window::live_windows().is_empty() {
                paths::clean_runtime_dir();
            }
        }
        glib::Propagation::Proceed
    });
}

fn parse_args() -> (Request, Option<String>) {
    parse_args_from(std::env::args().skip(1).collect())
}

fn parse_args_from(argv: Vec<String>) -> (Request, Option<String>) {
    let mut request = Request::default();
    let mut args = argv.into_iter().peekable();
    let mut help = String::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                return (
                    request,
                    Some(format!(
                        "{} {}\n",
                        choab_core::config::APP_NAME,
                        choab_core::config::VERSION
                    )),
                )
            }
            "--help" | "-h" => {
                help.push_str(&format!(
                    "{} {} — terminals, layouts, workspaces and subagent panes with synced scrollback\n\n\
usage: choab-terminal [options] [folder | layout.json]\n\n\
  choab-terminal                     open a window (or raise the running one)\n\
  choab-terminal ~/src/proj          open a terminal in that folder\n\
  choab-terminal layout.json         add a layout file to this window\n\
  choab-terminal --layout FILE       same, explicit\n\
  choab-terminal --layout FILE --mode run|type|skip\n\
  choab-terminal --layout FILE --edit\n\
                                     open the layout editor instead of applying it\n\
  choab-terminal --workspace NAME    open a saved workspace\n\
  choab-terminal --no-brain          open or switch to Terminals Only (No Brain) mode\n\
  choab-terminal --brain             open or switch to Brain + Sub-Agents mode\n\n\
subagent & workflow commands (tab-contained via CHOAB_PANE_ID / --from-pane / --tab-id):\n\
  choab-terminal list [--all-tabs]   list panes in your mother tab (or all tabs with --all-tabs)\n\
  choab-terminal pane [ID] [--id ID] [--cwd DIR] [--cmd CMD] [--title TEXT] [--height PX] [--model MODEL]\n\
                                     add a new terminal/subagent pane into your mother tab\n\
  choab-terminal send ID \"text\" [--step STEP]\n\
                                     send command/prompt to pane ID in your mother tab (auto-spawns if missing)\n\
  choab-terminal stop ID             send Ctrl+C interrupt to stop Node.js/Java/command in pane ID\n\
  choab-terminal move ID [TAB|new]   move pane ID into another tab (by number/title) or a new tab\n\
  choab-terminal close ID            close pane ID (or its tab if it is the only pane)\n\
  choab-terminal layouts [list|path|open|close|delete|clear-recent] [NAME]\n\
                                     list/locate/open/close/delete saved layout files & history\n\
  choab-terminal read ID [--tail N]  print pane ID's recent terminal output (default 80 lines)\n\
  choab-terminal title ID \"text\"     set pane ID's status caption & colored status dot\n\
  choab-terminal mark STEP \"label\" [--state task|working|question|done]\n\
                                     stamp a synchronized workflow checkpoint across panes\n\
  choab-terminal jump STEP|live      scroll all subagent panes in the tab to STEP or live\n\
  choab-terminal models              list discovered Pi models & current task routing rules\n\
  choab-terminal model <fast|ui|reasoning|review|default|mode> <value>\n\
                                     configure & persist task-to-model routing or auto-mode\n\
  choab-terminal model rule <pattern> <model>\n\
                                     add a persistent custom keyword-to-model rule\n\
  choab-terminal model resolve [model|auto] [--task \"desc\"] [--pane ID]\n\
                                     resolve which Pi model will be used for a task\n\
  choab-terminal memory [list|get|set|rm] [key] [value]\n\
                                     inspect or update persistent settings & agent memory\n\
  choab-terminal --demo-workflow     launch a 4-pane subagent team with synced scrollback\n\n\
Layouts are JSON: see README.md or choab-terminal --layout-help.\n",
                    choab_core::config::APP_NAME,
                    choab_core::config::VERSION
                ));
                return (request, Some(help));
            }
            "--layout-help" => return (request, Some(choab_core::layouts::HELP.to_string())),
            "--demo-workflow" | "demo" => {
                request.demo_workflow = true;
            }
            "--no-brain" | "--terminals-only" | "no-brain" | "terminals-only" => {
                request.brain_mode = Some(false);
            }
            "--brain" | "--with-brain" | "brain-mode" => {
                request.brain_mode = Some(true);
            }
            "models" | "--models" | "model" | "--model-config" => {
                let rest: Vec<String> = args.collect();
                return (request, Some(handle_model_cli(&rest)));
            }
            "memory" | "--memory" => {
                let rest: Vec<String> = args.collect();
                return (request, Some(handle_memory_cli(&rest)));
            }
            "--from-pane" | "--mother" | "--origin" => {
                request.from_pane = args.next();
            }
            _ if arg.starts_with("--from-pane=") => {
                request.from_pane = Some(arg.trim_start_matches("--from-pane=").to_string());
            }
            _ if arg.starts_with("--mother=") => {
                request.from_pane = Some(arg.trim_start_matches("--mother=").to_string());
            }
            "--tab-id" => {
                request.tab_id = args.next().and_then(|v| v.parse::<usize>().ok());
            }
            _ if arg.starts_with("--tab-id=") => {
                request.tab_id = arg.trim_start_matches("--tab-id=").parse::<usize>().ok();
            }
            "--all-tabs" | "--all" => {
                request.all_tabs = true;
            }
            "list" | "ls" | "panes" | "--list" | "--panes" => {
                request.list_panes = true;
            }
            "layouts" | "--layouts" => {
                let first = args.next();
                let second = args.next();
                match first.as_deref() {
                    Some("path" | "dir") => {
                        return (
                            request,
                            Some(format!(
                                "{}\n",
                                choab_core::layouts::default_dir().display()
                            )),
                        );
                    }
                    Some("open" | "load" | "close" | "rm" | "stop" | "delete" | "delete-file" | "del" | "clear-recent") => {
                        request.layouts_cmd = Some((first.unwrap(), second));
                    }
                    _ => {
                        return (request, Some(list_layouts_offline()));
                    }
                }
            }
            "stop" | "interrupt" | "--stop" | "--interrupt" => {
                request.stop_pane = args.next();
            }
            "close" | "--close-pane" => {
                request.close_pane = args.next();
            }
            "move" | "mv" | "--move" => {
                if let Some(id) = args.next() {
                    let mut dst = "new".to_string();
                    while let Some(tok) = args.next() {
                        if matches!(tok.as_str(), "--to-tab" | "--tab" | "-t") {
                            if let Some(v) = args.next() {
                                dst = v;
                            }
                        } else if !tok.starts_with('-') {
                            dst = tok;
                        }
                    }
                    request.move_pane = Some((id, dst));
                }
            }
            "--edit" | "-e" => {
                request.edit = true;
            }
            "--mode" => {
                if let Some(mode) = args.next() {
                    request.mode = Some(mode);
                }
            }
            "--layout" | "-l" => {
                if let Some(path) = args.next() {
                    request.layout = Some(PathBuf::from(expand(&path)));
                }
            }
            "--workspace" | "-w" => request.workspace = args.next(),
            "--terminal" | "-t" | "focus" => request.terminal = args.next(),
            "--type" | "type" => {
                if let (Some(id), Some(text)) = (args.next(), args.next()) {
                    let mut step = None;
                    while let Some(flag) = args.next() {
                        if matches!(flag.as_str(), "--step" | "--mark" | "-s") {
                            step = args.next();
                        }
                    }
                    request.type_into = Some((id, text, false, step));
                }
            }
            "--send" | "send" => {
                let mut id = None;
                let mut text_parts = Vec::new();
                let mut step = None;
                while let Some(tok) = args.next() {
                    match tok.as_str() {
                        "--id" | "-i" => id = args.next(),
                        "--step" | "--mark" | "-s" => step = args.next(),
                        "--from-pane" | "--mother" | "--origin" => request.from_pane = args.next(),
                        "--tab-id" => {
                            request.tab_id = args.next().and_then(|v| v.parse::<usize>().ok());
                        }
                        _ if tok.starts_with("--id=") => {
                            id = Some(tok.trim_start_matches("--id=").to_string());
                        }
                        _ if tok.starts_with("--step=") => {
                            step = Some(tok.trim_start_matches("--step=").to_string());
                        }
                        _ if tok.starts_with("--from-pane=") => {
                            request.from_pane =
                                Some(tok.trim_start_matches("--from-pane=").to_string());
                        }
                        _ if tok.starts_with("--tab-id=") => {
                            request.tab_id =
                                tok.trim_start_matches("--tab-id=").parse::<usize>().ok();
                        }
                        _ => {
                            if id.is_none() {
                                id = Some(tok);
                            } else {
                                text_parts.push(tok);
                            }
                        }
                    }
                }
                if let Some(id) = id {
                    request.send = Some((id, text_parts.join(" "), step));
                }
            }
            "--tail" => {
                let _ = args.next();
            }
            "read" | "--read" | "capture" => {
                let mut id = None;
                let mut tail = 80usize;
                while let Some(tok) = args.next() {
                    match tok.as_str() {
                        "--id" | "-i" => id = args.next(),
                        "--tail" | "-n" | "--lines" => {
                            if let Some(val) = args.next() {
                                tail = val.parse().unwrap_or(80);
                            }
                        }
                        "--from-pane" | "--mother" | "--origin" => request.from_pane = args.next(),
                        "--tab-id" => {
                            request.tab_id = args.next().and_then(|v| v.parse::<usize>().ok());
                        }
                        _ if tok.starts_with("--from-pane=") => {
                            request.from_pane =
                                Some(tok.trim_start_matches("--from-pane=").to_string());
                        }
                        _ if tok.starts_with("--tab-id=") => {
                            request.tab_id =
                                tok.trim_start_matches("--tab-id=").parse::<usize>().ok();
                        }
                        _ if tok.starts_with("--tail=") => {
                            tail = tok
                                .trim_start_matches("--tail=")
                                .parse()
                                .unwrap_or(80);
                        }
                        _ if tok.starts_with("--id=") => {
                            id = Some(tok.trim_start_matches("--id=").to_string());
                        }
                        _ if !tok.starts_with('-') && id.is_none() => {
                            id = Some(tok);
                        }
                        _ => {}
                    }
                }
                if let Some(id) = id {
                    request.read = Some((id, tail));
                }
            }
            "title" | "--title" | "status" => {
                if args.peek().is_none() {
                    request.list_panes = true;
                } else if let Some(id) = args.next() {
                    let rest: Vec<String> = args.collect();
                    let text = if rest.is_empty() {
                        id.clone()
                    } else {
                        rest.join(" ")
                    };
                    request.title = Some((id, text));
                    break;
                }
            }
            "mark" | "--mark" => {
                if let Some(step_id) = args.next() {
                    let mut label_parts = Vec::new();
                    let mut state = None;
                    while let Some(tok) = args.next() {
                        if matches!(tok.as_str(), "--state" | "-s" | "--kind") {
                            state = args.next();
                        } else if tok.starts_with("--state=") {
                            state = Some(tok.trim_start_matches("--state=").to_string());
                        } else if matches!(tok.as_str(), "--from-pane" | "--mother" | "--origin") {
                            request.from_pane = args.next();
                        } else if tok.starts_with("--from-pane=") {
                            request.from_pane =
                                Some(tok.trim_start_matches("--from-pane=").to_string());
                        } else if tok == "--tab-id" {
                            request.tab_id = args.next().and_then(|v| v.parse::<usize>().ok());
                        } else if tok.starts_with("--tab-id=") {
                            request.tab_id =
                                tok.trim_start_matches("--tab-id=").parse::<usize>().ok();
                        } else {
                            label_parts.push(tok);
                        }
                    }
                    let label = if label_parts.is_empty() {
                        step_id.clone()
                    } else {
                        label_parts.join(" ")
                    };
                    request.mark = Some((step_id, label, state));
                }
            }
            "jump" | "--jump" => {
                if let Some(step_id) = args.next() {
                    request.jump = Some(step_id);
                }
            }
            "pane" | "--pane" | "split" => {
                let mut spec = PaneSpec::default();
                while let Some(tok) = args.next() {
                    match tok.as_str() {
                        "--id" | "-i" | "--name" => spec.id = args.next(),
                        "--cwd" | "-C" | "--dir" => spec.cwd = args.next(),
                        "--cmd" | "-c" | "--command" => spec.cmd = args.next(),
                        "--title" | "-t" | "--status" => spec.title = args.next(),
                        "--height" | "-H" => {
                            spec.height = args.next().and_then(|v| v.parse::<i32>().ok());
                        }
                        "--model" | "-m" => spec.model = args.next(),
                        "--from-pane" | "--mother" | "--origin" => request.from_pane = args.next(),
                        "--tab-id" => {
                            request.tab_id = args.next().and_then(|v| v.parse::<usize>().ok());
                        }
                        "--split" | "--direction" | "-d" => spec.split = args.next(),
                        "-v" | "--vertical" | "--down" => spec.split = Some("v".into()),
                        "-h" | "--horizontal" | "--right" => spec.split = Some("h".into()),
                        _ if tok.starts_with("--from-pane=") => {
                            request.from_pane =
                                Some(tok.trim_start_matches("--from-pane=").to_string());
                        }
                        _ if tok.starts_with("--tab-id=") => {
                            request.tab_id =
                                tok.trim_start_matches("--tab-id=").parse::<usize>().ok();
                        }
                        _ if tok.starts_with("--id=") => {
                            spec.id = Some(tok.trim_start_matches("--id=").to_string());
                        }
                        _ if tok.starts_with("--cwd=") => {
                            spec.cwd = Some(tok.trim_start_matches("--cwd=").to_string());
                        }
                        _ if tok.starts_with("--cmd=") => {
                            spec.cmd = Some(tok.trim_start_matches("--cmd=").to_string());
                        }
                        _ if tok.starts_with("--title=") => {
                            spec.title = Some(tok.trim_start_matches("--title=").to_string());
                        }
                        _ if tok.starts_with("--height=") => {
                            spec.height = tok
                                .trim_start_matches("--height=")
                                .parse::<i32>()
                                .ok();
                        }
                        _ if tok.starts_with("--model=") => {
                            spec.model = Some(tok.trim_start_matches("--model=").to_string());
                        }
                        _ if tok.starts_with("--split=") => {
                            spec.split = Some(tok.trim_start_matches("--split=").to_string());
                        }
                        _ if !tok.starts_with('-') => {
                            if spec.id.is_none() {
                                spec.id = Some(tok);
                            } else if spec.cmd.is_none() {
                                spec.cmd = Some(tok);
                            }
                        }
                        _ => {}
                    }
                }
                request.pane = Some(spec);
            }
            other => {
                if !other.starts_with('-') {
                    let path = PathBuf::from(expand(other));
                    if path.is_dir() {
                        request.cwd = Some(path);
                    } else if path.is_file() && other.ends_with(".json") {
                        request.layout = Some(path);
                    } else {
                        eprintln!("choab-terminal: not a folder: {other}");
                    }
                } else {
                    eprintln!("choab-terminal: unknown option {other:?}");
                }
            }
        }
    }
    (request, None)
}

fn expand(path: &str) -> String {
    choab_core::config::expand_path(path)
}

fn list_layouts_offline() -> String {
    let mut out = String::new();
    let saved_files = choab_core::layouts::list_layouts();
    out.push_str(&format!(
        "Saved layout files ({} in {}):\n",
        saved_files.len(),
        choab_core::layouts::default_dir().display()
    ));
    for path in saved_files {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "layout".into());
        if let Ok(doc) = choab_core::layouts::read_file(&path) {
            let (sub, details) = browser::summarize_layout_document(&doc);
            out.push_str(&format!("  • {} ({}) — {}\n", name, path.display(), sub));
            for line in details.lines() {
                out.push_str(&format!("      {line}\n"));
            }
        }
    }
    let cfg = choab_core::config::Config::open();
    let recents = cfg.recent_layouts();
    if !recents.is_empty() {
        out.push_str(&format!("\nPrevious / recent layouts ({}):\n", recents.len()));
        for entry in recents {
            let name = entry.get("name").and_then(Value::as_str).unwrap_or("layout");
            let updated = entry.get("updated").and_then(Value::as_str).unwrap_or("");
            if let Some(doc) = entry.get("document") {
                let (sub, _) = browser::summarize_layout_document(doc);
                out.push_str(&format!("  • {name} — {sub} ({updated})\n"));
            }
        }
    }
    out
}

fn handle_model_cli(args: &[String]) -> String {
    let mut cfg = choab_core::config::Config::open();
    let first = args.first().map(String::as_str).unwrap_or("list");
    let sub = if first.starts_with('-') { "list" } else { first };
    match sub {
        "list" | "ls" | "status" | "scores" | "catalog" => {
            let show_all = args.iter().any(|a| a == "--all" || a == "-a");
            let json_out = args.iter().any(|a| a == "--json");
            let catalog = cfg.discover_pi_models_scored();

            if json_out {
                let roles: Vec<Value> = [
                    ("fast", "model-fast"),
                    ("ui", "model-ui"),
                    ("reasoning", "model-reasoning"),
                    ("review", "model-review"),
                    ("default", "model-default"),
                ]
                .into_iter()
                .map(|(role, key)| {
                    let resolved = cfg.resolve_model_for_task(role, "", "");
                    serde_json::json!({
                        "role": role,
                        "configured": cfg.get_str(key),
                        "resolvedId": resolved.id,
                        "resolvedLabel": resolved.label,
                    })
                })
                .collect();
                let models_json: Vec<Value> = catalog
                    .iter()
                    .map(|m| {
                        serde_json::json!({
                            "id": m.id,
                            "label": m.label,
                            "provider": m.provider,
                            "reasoning": m.reasoning,
                            "enabled": m.enabled,
                            "isDefault": m.is_default,
                            "inputCost": m.input_cost,
                            "outputCost": m.output_cost,
                            "costEstimated": m.cost_estimated,
                            "priceTier": m.price_tier,
                            "efficacy": m.efficacy,
                            "valueScore": m.value_score,
                            "bestFor": m.best_for,
                            "contextWindow": m.context_window,
                        })
                    })
                    .collect();
                let payload = serde_json::json!({
                    "mode": cfg.get_str("agent-model-mode"),
                    "workspaceMode": cfg.get_str("workspace-mode"),
                    "roles": roles,
                    "models": models_json,
                });
                return format!(
                    "{}\n",
                    serde_json::to_string_pretty(&payload).unwrap_or_default()
                );
            }

            let mut out = String::new();
            out.push_str(&format!(
                "Model routing mode: {}\n",
                cfg.get_str("agent-model-mode")
            ));
            out.push_str(&format!(
                "Workspace mode:     {}\n\n",
                cfg.get_str("workspace-mode")
            ));
            out.push_str("Task category models (persisted in ~/.config/choab-terminal/config.json):\n");
            for (role, key) in [
                ("fast", "model-fast"),
                ("ui", "model-ui"),
                ("reasoning", "model-reasoning"),
                ("review", "model-review"),
                ("default", "model-default"),
            ] {
                let raw = cfg.get_str(key);
                let resolved = cfg.resolve_model_for_task(role, "", "");
                out.push_str(&format!(
                    "  {:<11} {:<42} -> {} ({})\n",
                    role, raw, resolved.id, resolved.label
                ));
            }
            let rules = cfg.task_rules();
            if !rules.is_empty() {
                out.push_str("\nCustom task routing rules:\n");
                for (pat, m) in &rules {
                    out.push_str(&format!(
                        "  {:<15} -> {}\n",
                        pat,
                        m.as_str().unwrap_or("")
                    ));
                }
            }
            let limit = if show_all { catalog.len() } else { 24 };
            out.push_str(&format!(
                "\nAvailable Pi models — Price vs. Efficacy ({} total, showing {}; use --all for full list):\n",
                catalog.len(),
                catalog.len().min(limit)
            ));
            out.push_str(&format!(
                "  {:<42} {:>4} {:>4} {:<5} {:<15} {}\n",
                "model id", "eff", "val", "tier", "$in/$out (1M)", "best for"
            ));
            for m in catalog.iter().take(limit) {
                let est = if m.cost_estimated { "~" } else { "" };
                let price = format!("{}${:.2}/${:.2}", est, m.input_cost, m.output_cost);
                let tag = if m.is_default {
                    " ★"
                } else if m.enabled {
                    " ✓"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "  {:<42} {:>3}% {:>3}% {:<5} {:<15} {}{}\n",
                    m.id, m.efficacy, m.value_score, m.price_tier, price, m.best_for, tag
                ));
            }
            out.push_str(
                "\nTip: eff = coding capability (1-100), val = price-vs-efficacy score (higher = better value), ~ = estimated price.\n\
                 Override any model's score: choab-terminal model score <model_id> <efficacy> [input_cost] [output_cost] [best_for...]\n",
            );
            out
        }
        "score" => {
            let Some(model_id) = args.get(1) else {
                return "usage: choab-terminal model score <model_id> <efficacy 1-100> [input_cost] [output_cost] [best_for...]\n".into();
            };
            let efficacy = args.get(2).and_then(|v| v.parse::<u8>().ok());
            let input_cost = args.get(3).and_then(|v| v.parse::<f64>().ok());
            let output_cost = args.get(4).and_then(|v| v.parse::<f64>().ok());
            let best_for = if args.len() > 5 {
                Some(args[5..].join(" "))
            } else {
                None
            };
            cfg.set_model_score_override(
                model_id,
                efficacy,
                input_cost,
                output_cost,
                best_for.as_deref(),
            );
            format!(
                "ok: saved score override for {:?} (efficacy={:?}, input_cost={:?}, output_cost={:?})\n",
                model_id, efficacy, input_cost, output_cost
            )
        }
        "unscore" | "rm-score" => {
            if let Some(model_id) = args.get(1) {
                cfg.remove_model_score_override(model_id);
                format!("ok: removed score override for {:?}\n", model_id)
            } else {
                "usage: choab-terminal model unscore <model_id>\n".into()
            }
        }
        "resolve" => {
            let mut requested = "auto".to_string();
            let mut task_hint = String::new();
            let mut pane_id = String::new();
            let mut json_out = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--task" | "-t" => {
                        if let Some(v) = args.get(i + 1) {
                            task_hint = v.clone();
                            i += 1;
                        }
                    }
                    "--pane" | "-p" | "--id" => {
                        if let Some(v) = args.get(i + 1) {
                            pane_id = v.clone();
                            i += 1;
                        }
                    }
                    "--json" => json_out = true,
                    other if !other.starts_with('-') && requested == "auto" => {
                        requested = other.to_string();
                    }
                    _ => {}
                }
                i += 1;
            }
            let res = cfg.resolve_model_for_task(&requested, &task_hint, &pane_id);
            if json_out {
                format!(
                    "{}\n",
                    serde_json::json!({
                        "id": res.id,
                        "label": res.label,
                        "category": res.category,
                        "reason": res.reason,
                    })
                )
            } else {
                format!(
                    "id:       {}\nlabel:    {}\ncategory: {}\nreason:   {}\n",
                    res.id, res.label, res.category, res.reason
                )
            }
        }
        "rule" => {
            if let (Some(pat), Some(model)) = (args.get(1), args.get(2)) {
                cfg.set_task_rule(pat, model);
                format!("ok: task rule {:?} -> {:?} saved\n", pat, model)
            } else {
                "usage: choab-terminal model rule <pattern> <model>\n".into()
            }
        }
        "unrule" | "rm-rule" => {
            if let Some(pat) = args.get(1) {
                cfg.remove_task_rule(pat);
                format!("ok: removed task rule {:?}\n", pat)
            } else {
                "usage: choab-terminal model unrule <pattern>\n".into()
            }
        }
        "set" => {
            let role = args.get(1).map(String::as_str).unwrap_or("");
            let val = args.get(2).map(String::as_str).unwrap_or("");
            set_model_role(&mut cfg, role, val)
        }
        other => {
            if let Some(val) = args.get(1) {
                set_model_role(&mut cfg, other, val)
            } else {
                let res = cfg.resolve_model_for_task(other, "", "");
                format!(
                    "id:       {}\nlabel:    {}\ncategory: {}\nreason:   {}\n",
                    res.id, res.label, res.category, res.reason
                )
            }
        }
    }
}

fn set_model_role(cfg: &mut choab_core::config::Config, role: &str, val: &str) -> String {
    let key = match role {
        "mode" | "agent-model-mode" => "agent-model-mode",
        "fast" | "model-fast" => "model-fast",
        "ui" | "model-ui" => "model-ui",
        "reasoning" | "hard" | "model-reasoning" => "model-reasoning",
        "review" | "test" | "qa" | "model-review" => "model-review",
        "default" | "model-default" => "model-default",
        _ => {
            cfg.set_task_rule(role, val);
            return format!("ok: saved custom task rule {:?} -> {:?}\n", role, val);
        }
    };
    cfg.set(key, Value::String(val.trim().to_string()));
    format!("ok: {} set to {:?}\n", key, val.trim())
}

fn handle_memory_cli(args: &[String]) -> String {
    let mut cfg = choab_core::config::Config::open();
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" | "ls" => {
            let payload = serde_json::to_string_pretty(cfg.memory()).unwrap_or_default();
            format!("{payload}\n")
        }
        "get" => {
            if let Some(key) = args.get(1) {
                if let Some(val) = cfg.get_memory_note(key) {
                    format!("{val}\n")
                } else if let Some(pane) = cfg.pane_memory(key) {
                    format!("{}\n", serde_json::to_string_pretty(&pane).unwrap_or_default())
                } else {
                    format!("(no memory entry for {key:?})\n")
                }
            } else {
                "usage: choab-terminal memory get <key>\n".into()
            }
        }
        "set" => {
            if let Some(key) = args.get(1) {
                let val = if args.len() > 2 {
                    args[2..].join(" ")
                } else {
                    String::new()
                };
                cfg.set_memory_note(key, &val);
                format!("ok: remembered {key:?} = {val:?}\n")
            } else {
                "usage: choab-terminal memory set <key> <value>\n".into()
            }
        }
        "rm" | "delete" => {
            if let Some(key) = args.get(1) {
                cfg.remove_memory_note(key);
                format!("ok: removed memory note {key:?}\n")
            } else {
                "usage: choab-terminal memory rm <key>\n".into()
            }
        }
        _ => "usage: choab-terminal memory [list|get|set|rm] [key] [value]\n".into(),
    }
}

fn load_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(style::STYLE_CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn install_app_icon() {
    let rt_icons = paths::runtime_dir().join("icons");
    let rt_apps = rt_icons.join("hicolor").join("scalable").join("apps");
    if std::fs::create_dir_all(&rt_apps).is_ok() {
        let _ = std::fs::write(rt_apps.join("choab-terminal.svg"), APP_ICON_SVG);
        let _ = std::fs::write(
            rt_apps.join(format!("{}.svg", choab_core::config::APP_ID)),
            APP_ICON_SVG,
        );
    }

    let user_icons = choab_core::config::home_dir()
        .join(".local")
        .join("share")
        .join("icons");
    let user_apps = user_icons.join("hicolor").join("scalable").join("apps");
    if std::fs::create_dir_all(&user_apps).is_ok() {
        let _ = std::fs::write(user_apps.join("choab-terminal.svg"), APP_ICON_SVG);
        let _ = std::fs::write(
            user_apps.join(format!("{}.svg", choab_core::config::APP_ID)),
            APP_ICON_SVG,
        );
    }

    if let Some(display) = gdk::Display::default() {
        let icon_theme = gtk::IconTheme::for_display(&display);
        icon_theme.add_search_path(&rt_icons);
        icon_theme.add_search_path(&user_icons);
    }
    gtk::Window::set_default_icon_name("choab-terminal");
}

pub fn apply_theme() {
    let config = choab_core::config::Config::open();
    apply_theme_with_config(&config);
}

pub fn apply_theme_with_config(config: &choab_core::config::Config) {
    let theme = choab_core::themes::get(Some(&config.get_str("theme")));
    let header_style = config.get_str("header-style");

    let scheme = match theme.kind.as_str() {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);

    let Some(display) = gdk::Display::default() else {
        return;
    };
    THEME_PROVIDER.with(|slot| {
        if let Some(old) = slot.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        let css = style::theme_css(&theme, &header_style);
        if !css.is_empty() {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&css);
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10,
            );
            *slot.borrow_mut() = Some(provider);
        }
    });
}

fn watch_user_themes() {
    let path = choab_core::themes::user_themes_path();
    let file = gio::File::for_path(&path);
    if let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>) {
        monitor.connect_changed(|_mon, _file, _other, event| {
            if matches!(
                event,
                gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::Deleted
                    | gio::FileMonitorEvent::Renamed
            ) {
                glib::timeout_add_local_once(std::time::Duration::from_millis(300), || {
                    choab_core::themes::reload_user_themes();
                    for w in window::live_windows() {
                        w.apply_settings("theme");
                    }
                });
            }
        });
        THEME_MONITOR.with(|slot| {
            *slot.borrow_mut() = Some(monitor);
        });
    }
}

pub fn restore_session_if_configured(
    app: &adw::Application,
    config: Rc<RefCell<choab_core::config::Config>>,
) {
    let restore = config.borrow().get_bool("restore-session");
    let sessions: Vec<Value> = if restore {
        config.borrow().session().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };

    if sessions.is_empty() {
        let window = create_and_register_window(app, config);
        window.new_tab(None);
        return;
    }

    for state in sessions {
        let window = create_and_register_window(app, config.clone());
        window.restore_session(&state);
    }
}

pub fn maybe_schedule_screenshot(window: &Rc<window::Window>) {
    // Design/debug hook: open the preferences dialog so it can be captured too.
    if std::env::var_os("GROVE_OPEN_PREFS").is_some() {
        let win = window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
            win.open_preferences();
        });
    }

    let Ok(path) = std::env::var("GROVE_SCREENSHOT") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let win = window.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(1600), move || {
        if let Ok(step) = std::env::var("GROVE_SCREENSHOT_JUMP") {
            if !step.is_empty() {
                win.jump_to_workflow_step(&step);
            }
        }
        let win2 = win.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
            use gtk4::gdk::prelude::TextureExt as _;
            use gtk4::prelude::PaintableExt as _;
            let paintable = gtk::WidgetPaintable::new(Some(&win2.root));
            let width = win2.root.width().max(800);
            let height = win2.root.height().max(500);
            let snapshot = gtk::Snapshot::new();
            paintable.snapshot(&snapshot, width as f64, height as f64);
            if let Some(node) = snapshot.to_node() {
                if let Some(native) = win2.root.native() {
                    if let Some(renderer) = native.renderer() {
                        let rect =
                            gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                        let texture = renderer.render_texture(&node, Some(&rect));
                        let _ = texture.save_to_png(&path);
                    }
                }
            }
            if let Some(app) = win2.root.application() {
                app.quit();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_mother_tab_origin_flags_before_and_after_subcommands() {
        let (req1, _) = parse_args_from(vec![
            "--from-pane".into(),
            "t2".into(),
            "pane".into(),
            "--id".into(),
            "api".into(),
        ]);
        assert_eq!(req1.from_pane.as_deref(), Some("t2"));
        assert_eq!(req1.pane.as_ref().and_then(|p| p.id.as_deref()), Some("api"));

        let (req2, _) = parse_args_from(vec![
            "pane".into(),
            "--id".into(),
            "api".into(),
            "--from-pane=main".into(),
            "--tab-id=3".into(),
        ]);
        assert_eq!(req2.from_pane.as_deref(), Some("main"));
        assert_eq!(req2.tab_id, Some(3));
        assert_eq!(req2.pane.as_ref().and_then(|p| p.id.as_deref()), Some("api"));

        let (req3, _) = parse_args_from(vec!["list".into(), "--all-tabs".into()]);
        assert!(req3.list_panes);
        assert!(req3.all_tabs);
    }

    #[test]
    fn resolve_read_id_strictly_contains_to_mother_tab() {
        let entries = vec![
            json!({"id": "main", "alias": "main", "spawnId": "main", "layoutId": 1, "tabId": 0, "tabActive": true}),
            json!({"id": "api", "alias": "api", "spawnId": "api", "layoutId": 1, "tabId": 0, "tabActive": true}),
            json!({"id": "web", "alias": "web", "spawnId": "web", "layoutId": 1, "tabId": 0, "tabActive": true}),
            json!({"id": "t4", "alias": "t4", "spawnId": "t4", "layoutId": 1, "tabId": 1, "tabActive": false}),
            json!({"id": "api-2", "alias": "api", "spawnId": "api-2", "layoutId": 1, "tabId": 1, "tabActive": false}),
        ];

        // Caller in Tab 1 (background mother tab) asking for "api" gets Tab 1's "api-2", NOT active Tab 0's "api"
        assert_eq!(
            resolve_read_id_in_entries(&entries, "api", Some("t4"), None),
            Some(Ok("api-2".to_string()))
        );
        // Caller in Tab 1 asking for "web" (which only exists in Tab 0) is rejected (Err), never leaked
        assert_eq!(
            resolve_read_id_in_entries(&entries, "web", Some("t4"), None),
            Some(Err(()))
        );
        // Caller in Tab 0 asking for "api" gets Tab 0's "api"
        assert_eq!(
            resolve_read_id_in_entries(&entries, "api", Some("main"), None),
            Some(Ok("api".to_string()))
        );
        // External CLI (no origin) resolves to active tab's "api"
        assert_eq!(
            resolve_read_id_in_entries(&entries, "api", None, None),
            Some(Ok("api".to_string()))
        );
    }
}
