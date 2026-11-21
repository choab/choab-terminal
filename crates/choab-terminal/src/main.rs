//! Choab Terminal — terminals, layouts, workspaces and subagent panes with
//! synchronized scrollback workflows.

mod browser;
mod editor;
mod panes;
mod paths;
mod prefs;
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

#[derive(Default, Debug, Clone)]
struct PaneSpec {
    id: Option<String>,
    cwd: Option<String>,
    cmd: Option<String>,
    title: Option<String>,
    split: Option<String>,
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
    terminal: Option<String>,
    type_into: Option<(String, String, bool, Option<String>)>,
    read: Option<(String, usize)>,
    title: Option<(String, String)>,
    send: Option<(String, String, Option<String>)>,
    pane: Option<PaneSpec>,
    mark: Option<(String, String, Option<String>)>,
    jump: Option<String>,
}

fn main() -> glib::ExitCode {
    let (request, early) = parse_args();
    if let Some(early) = early {
        print!("{early}");
        return glib::ExitCode::SUCCESS;
    }

    // Fast path for `read`: read the on-disk mirror directly on the client side
    // (stripping trailing blank screen rows) so `choab-terminal read <id> --tail N`
    // always returns the actual last N lines of output in <1ms.
    if let Some((ref id, tail)) = request.read {
        if let Ok(text) = std::fs::read_to_string(paths::mirror_path(id)) {
            let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            while lines.last().is_some_and(|l| l.is_empty()) {
                lines.pop();
            }
            let start = lines.len().saturating_sub(tail);
            println!("{}", lines[start..].join("\n"));
            return glib::ExitCode::SUCCESS;
        }
    }

    let app = adw::Application::builder()
        .application_id(choab_core::config::APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    app.connect_startup(|app| {
        paths::clean_runtime_dir();
        choab_core::themes::reload_user_themes();
        load_css();
        apply_theme();
        watch_user_themes();

        let quit_action = gio::SimpleAction::new("quit", None);
        {
            let app_weak = app.downgrade();
            quit_action.connect_activate(move |_, _| {
                for w in window::live_windows() {
                    w.save_session();
                }
                if let Some(a) = app_weak.upgrade() {
                    a.quit();
                }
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

    // 1. list / panes / status
    if request.list_panes {
        if windows.is_empty() {
            cmd_line.print_literal("No running Choab Terminal window.\n");
        } else {
            for w in &windows {
                cmd_line.print_literal(&w.list_panes_summary());
            }
        }
        return glib::ExitCode::SUCCESS;
    }

    // 2. read <id> [--tail N]
    if let Some((ref id, tail)) = request.read {
        for window in &windows {
            if let Some(term) = window.find_terminal(id) {
                let text = term.read_tail(tail);
                cmd_line.print_literal(&format!("{text}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        // Fallback to mirror file on disk
        match std::fs::read_to_string(paths::mirror_path(id)) {
            Ok(text) => {
                let lines: Vec<&str> = text.lines().collect();
                let start = lines.len().saturating_sub(tail);
                cmd_line.print_literal(&format!("{}\n", lines[start..].join("\n")));
                return glib::ExitCode::SUCCESS;
            }
            Err(_) => {
                cmd_line.printerr_literal(&format!(
                    "choab-terminal: no terminal with id {id:?}\n"
                ));
                return glib::ExitCode::FAILURE;
            }
        }
    }

    // 3. focus a pane (--terminal <id>)
    if let Some(ref id) = request.terminal {
        for window in &windows {
            if window.focus_terminal(id) {
                cmd_line.print_literal(&format!("ok: focused pane {id:?}\n"));
                return glib::ExitCode::SUCCESS;
            }
        }
        // Auto-spawn if a window exists so agents never hit a dead end
        let win = ensure_primary_window(app, &config);
        win.ensure_pane(id, caller_cwd, None, None, None);
        cmd_line.print_literal(&format!("ok: created and focused pane {id:?}\n"));
        return glib::ExitCode::SUCCESS;
    }

    // 4. type_into (--type <id> "text")
    if let Some((ref id, ref text, press_enter, ref step_opt)) = request.type_into {
        let win = ensure_primary_window(app, &config);
        let step = win.type_into_with_step(
            id,
            text,
            press_enter,
            step_opt.as_deref(),
            caller_cwd,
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
        let step = win.type_into_with_step(id, text, true, step_opt.as_deref(), caller_cwd);
        cmd_line.print_literal(&format!(
            "ok: sent to pane {id:?} (checkpoint {step})\n"
        ));
        return glib::ExitCode::SUCCESS;
    }

    // 6. title <id> "status"
    if let Some((ref id, ref title)) = request.title {
        let path = paths::runtime_dir().join(format!("title-{id}"));
        std::fs::write(path, title).ok();
        let win = ensure_primary_window(app, &config);
        win.set_terminal_title(id, title);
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
        win.mark_workflow_step_all(step_id, label, kind);
        cmd_line.print_literal(&format!(
            "ok: stamped workflow checkpoint {step_id:?} ({})\n",
            kind.tag()
        ));
        return glib::ExitCode::SUCCESS;
    }

    // 8. jump <step|live>
    if let Some(ref step_id) = request.jump {
        if let Some(window) = windows.first() {
            window.jump_to_workflow_step(step_id);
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

    // 10. pane [ID] [--id ID] [--cwd DIR] [--cmd CMD] [--title TEXT] [--split right|down|h|v]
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
        let term = win.ensure_pane(
            pane_id,
            resolved_cwd,
            spec.cmd.clone(),
            spec.title.clone(),
            orient,
        );
        win.root.present();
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
  choab-terminal --workspace NAME    open a saved workspace\n\n\
subagent & workflow commands:\n\
  choab-terminal list                list all active panes, statuses, cwds & workflow steps\n\
  choab-terminal pane [ID] [--id ID] [--cwd DIR] [--cmd CMD] [--title TEXT] [--split right|down]\n\
                                     split a new visible subagent pane into the active tab\n\
  choab-terminal send ID \"text\" [--step STEP]\n\
                                     send command/prompt to pane ID (auto-spawns ID if missing)\n\
  choab-terminal read ID [--tail N]  print pane ID's recent terminal output (default 80 lines)\n\
  choab-terminal title ID \"text\"     set pane ID's status caption & colored status dot\n\
  choab-terminal mark STEP \"label\" [--state task|working|question|done]\n\
                                     stamp a synchronized workflow checkpoint across panes\n\
  choab-terminal jump STEP|live      scroll all subagent panes in the tab to STEP or live\n\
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
            "list" | "ls" | "panes" | "--list" | "--panes" => {
                request.list_panes = true;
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
                        _ if tok.starts_with("--id=") => {
                            id = Some(tok.trim_start_matches("--id=").to_string());
                        }
                        _ if tok.starts_with("--step=") => {
                            step = Some(tok.trim_start_matches("--step=").to_string());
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
                        "--split" | "--direction" | "-d" => spec.split = args.next(),
                        "-v" | "--vertical" | "--down" => spec.split = Some("v".into()),
                        "-h" | "--horizontal" | "--right" => spec.split = Some("h".into()),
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
