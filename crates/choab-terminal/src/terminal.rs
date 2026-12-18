//! The terminal widget: PTY + VT emulation + subpixel-accurate GTK rendering +
//! optional per-pane caption bar.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{viewport_to_point, Config as TermConfig, Term, TermMode};
use alacritty_terminal::tty::{self, Options as TtyOptions, Shell};
use glib::subclass::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::graphene;
use gtk4::pango;
use gtk4::subclass::prelude::*;
use vte::ansi::{Color, CursorShape, NamedColor, Rgb};

use choab_core::themes::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropEdge {
    Left,
    Right,
    Top,
    Bottom,
    Center,
    OuterLeft,
    OuterRight,
    OuterTop,
    OuterBottom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermAction {
    AddSubagent,
    PromoteToBrain,
    MoveUp,
    MoveDown,
    MoveToNewTab,
    MoveToTabChooser,
    DropPaneOnPane {
        source_id: String,
        target_id: String,
        edge: DropEdge,
    },
    StopProcess,
    SplitRight,
    SplitDown,
    ClosePane,
    EditMeta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    Task,
    Working,
    Question,
    Resolved,
}

impl MarkerKind {
    pub fn color_hex(self) -> &'static str {
        match self {
            MarkerKind::Task => "#bd93f9",
            MarkerKind::Working => "#8be9fd",
            MarkerKind::Question => "#ffb86c",
            MarkerKind::Resolved => "#50fa7b",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            MarkerKind::Task => "TASK",
            MarkerKind::Working => "WORK",
            MarkerKind::Question => "WAIT",
            MarkerKind::Resolved => "DONE",
        }
    }

    pub fn from_str(s: &str) -> MarkerKind {
        let lower = s.trim().to_lowercase();
        if lower.starts_with("result")
            || lower.starts_with("done")
            || lower.starts_with('✔')
            || lower.contains(" green")
            || lower.contains("· done")
        {
            MarkerKind::Resolved
        } else if lower.starts_with("question")
            || lower.starts_with("wait")
            || lower.starts_with("block")
            || lower.starts_with('⚑')
            || lower.contains("· blocked")
        {
            MarkerKind::Question
        } else if lower.starts_with("work") || lower.contains("· working") {
            MarkerKind::Working
        } else {
            MarkerKind::Task
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorkflowMarker {
    pub step_id: String,
    pub label: String,
    pub kind: MarkerKind,
    pub abs_line: i32,
    pub timestamp_ms: u64,
}

pub fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

// ---------------------------------------------------------------- colours

pub fn rgba(hex: &str) -> gdk::RGBA {
    gdk::RGBA::parse(hex).unwrap_or_else(|_| gdk::RGBA::new(1.0, 0.0, 1.0, 1.0))
}

pub fn rgba_alpha(hex: &str, alpha: f32) -> gdk::RGBA {
    let mut c = rgba(hex);
    c.set_alpha(alpha);
    c
}

/// Adwaita-flavoured palettes, used when the theme follows the desktop.
const DEFAULT_PALETTE_DARK: [&str; 16] = [
    "#171421", "#c01c28", "#26a269", "#a2734c", "#12488b", "#a347ba",
    "#2aa1b3", "#d0cfcc", "#5e5c64", "#f66151", "#33d17a", "#e9ad0c",
    "#2a7bde", "#c061cb", "#33c7de", "#ffffff",
];
const DEFAULT_PALETTE_LIGHT: [&str; 16] = [
    "#241f31", "#c01c28", "#1b8553", "#9c6d33", "#1c71d8", "#813d9c",
    "#218fa8", "#8b8b8b", "#5e5c64", "#f66151", "#2ec27e", "#f5e050",
    "#3584e4", "#c061cb", "#33c7de", "#ffffff",
];

/// The colours one terminal renders with.
#[derive(Clone, Debug)]
pub struct Palette {
    pub bg: gdk::RGBA,
    pub fg: gdk::RGBA,
    pub cursor: gdk::RGBA,
    pub selection_bg: gdk::RGBA,
    pub colors: [gdk::RGBA; 16],
}

impl Palette {
    pub fn from_theme_with(theme: &Theme, cursor_accent: bool) -> Palette {
        if !theme.custom() {
            return Palette::follow_desktop_with(cursor_accent);
        }
        let pick = |i: usize, def: &str| -> gdk::RGBA {
            let hex = theme
                .palette
                .get(i)
                .cloned()
                .filter(|c| choab_core::themes::hex_ok(c))
                .unwrap_or_else(|| def.to_string());
            rgba(&hex)
        };
        let colors = [
            pick(0, DEFAULT_PALETTE_DARK[0]),
            pick(1, DEFAULT_PALETTE_DARK[1]),
            pick(2, DEFAULT_PALETTE_DARK[2]),
            pick(3, DEFAULT_PALETTE_DARK[3]),
            pick(4, DEFAULT_PALETTE_DARK[4]),
            pick(5, DEFAULT_PALETTE_DARK[5]),
            pick(6, DEFAULT_PALETTE_DARK[6]),
            pick(7, DEFAULT_PALETTE_DARK[7]),
            pick(8, DEFAULT_PALETTE_DARK[8]),
            pick(9, DEFAULT_PALETTE_DARK[9]),
            pick(10, DEFAULT_PALETTE_DARK[10]),
            pick(11, DEFAULT_PALETTE_DARK[11]),
            pick(12, DEFAULT_PALETTE_DARK[12]),
            pick(13, DEFAULT_PALETTE_DARK[13]),
            pick(14, DEFAULT_PALETTE_DARK[14]),
            pick(15, DEFAULT_PALETTE_DARK[15]),
        ];
        let bg = if choab_core::themes::hex_ok(&theme.term_bg) {
            theme.term_bg.clone()
        } else {
            "#1c1c1e".to_string()
        };
        let fg = if choab_core::themes::hex_ok(&theme.term_fg) {
            theme.term_fg.clone()
        } else {
            "#ffffff".to_string()
        };
        let cursor = if choab_core::themes::hex_ok(&theme.cursor) {
            theme.cursor.clone()
        } else if cursor_accent && choab_core::themes::hex_ok(&theme.accent) {
            theme.accent.clone()
        } else {
            fg.clone()
        };
        let sel_hex = if choab_core::themes::hex_ok(&theme.accent) {
            &theme.accent
        } else {
            &fg
        };
        Palette {
            bg: rgba(&bg),
            fg: rgba(&fg),
            cursor: rgba(&cursor),
            selection_bg: rgba_alpha(sel_hex, 0.30),
            colors,
        }
    }

    #[allow(dead_code)]
    pub fn from_theme(theme: &Theme) -> Palette {
        Self::from_theme_with(theme, true)
    }

    pub fn follow_desktop_with(cursor_accent: bool) -> Palette {
        let dark = adw::StyleManager::default().is_dark();
        let (bg, fg, accent) = if dark {
            ("#1c1c1e", "#ffffff", "#3584e4")
        } else {
            ("#ffffff", "#1c1c1e", "#1c71d8")
        };
        let table = if dark {
            DEFAULT_PALETTE_DARK
        } else {
            DEFAULT_PALETTE_LIGHT
        };
        let colors: [gdk::RGBA; 16] = table.map(rgba);
        let cursor = if cursor_accent { accent } else { fg };
        Palette {
            bg: rgba(bg),
            fg: rgba(fg),
            cursor: rgba(cursor),
            selection_bg: rgba_alpha(accent, 0.28),
            colors,
        }
    }

    #[allow(dead_code)]
    pub fn follow_desktop() -> Palette {
        Self::follow_desktop_with(true)
    }
}

// ---------------------------------------------------------------- proxy

#[derive(Clone)]
struct Proxy {
    tx: std::sync::mpsc::Sender<Event>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let _ = self.tx.send(event);
    }
}

// ---------------------------------------------------------------- state

pub(crate) struct TermState {
    term: Arc<FairMutex<Term<Proxy>>>,
    palette: RefCell<Palette>,
    font_family: RefCell<String>,
    font_size: Cell<f64>,
    font_scale: Cell<f64>,
    line_height: Cell<f64>,
    cursor_shape: Cell<CursorShape>,
    cursor_blink: Cell<bool>,
    cursor_visible: Cell<bool>,
    bell_mode: RefCell<String>,
    cell_w: Cell<f64>,
    cell_h: Cell<f64>,
    glyph_h: Cell<f64>,
    id: RefCell<String>,
    channel: Cell<Option<EventLoopSender>>,
    on_title: RefCell<Option<Rc<dyn Fn(String)>>>,
    on_exit: RefCell<Option<Rc<dyn Fn()>>>,
    on_bell: RefCell<Option<Rc<dyn Fn()>>>,
    on_focus: RefCell<Option<Rc<dyn Fn()>>>,
    on_action: RefCell<Option<Rc<dyn Fn(TermAction)>>>,
    on_marker_added: RefCell<Option<Rc<dyn Fn(WorkflowMarker)>>>,
    markers: RefCell<Vec<WorkflowMarker>>,
    time_anchors: RefCell<Vec<(i32, u64)>>,
    last_scanned_abs: Cell<i32>,
    active_sync_step: RefCell<Option<String>>,
    last_title: RefCell<String>,
    last_size: Cell<(usize, usize)>,
    created_at: std::time::Instant,
    drag_origin: Cell<(f64, f64)>,
    drag_last_pos: Cell<(f64, f64)>,
    drag_moved: Cell<bool>,
    dragging_selection: Cell<bool>,
    drag_autoscroll_active: Cell<bool>,
    /// Last copy/paste/OSC 52 text, used to answer OSC 52 clipboard queries
    /// synchronously (GTK clipboard reads are async).
    clipboard_cache: RefCell<String>,
    /// Cell under the pointer, in (row, col) order like `pixel_to_cell`.
    pointer_cell: Cell<(usize, usize)>,
    /// A left button press was forwarded to a mouse-reporting application.
    mouse_down: Cell<bool>,
    scroll_acc: Cell<f64>,
    scrubbing_minimap: Cell<bool>,
    updating_scrollbar: Cell<bool>,
    scroll_adj: gtk::Adjustment,
    vscrollbar: gtk::Scrollbar,
    is_subagent: Cell<bool>,
    show_inline_checkpoints: Cell<bool>,
    clean_mode: Cell<bool>,
    exited_fired: Cell<bool>,
    hover_drop_edge: Cell<Option<DropEdge>>,
}

impl TermState {
    fn read_lines_inner(&self, max_lines: usize, blocking: bool) -> Option<String> {
        let term = if blocking {
            self.term.lock_unfair()
        } else {
            self.term.try_lock_unfair()?
        };
        let hist = term.grid().history_size() as i32;
        let screen_lines = term.screen_lines() as i32;
        let cols = term.columns();
        let start_grid = (-hist).max((screen_lines - (max_lines as i32 * 2) - 40).min(0));
        let mut lines: Vec<String> = Vec::new();
        for grid_line in start_grid..screen_lines {
            let mut row = String::with_capacity(cols);
            for col in 0..cols {
                let ch = term.grid()[Point::new(Line(grid_line), Column(col))].c;
                row.push(if ch == '\0' { ' ' } else { ch });
            }
            lines.push(row.trim_end().to_string());
        }
        // Drop trailing blank lines at the bottom of the screen
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        let start = lines.len().saturating_sub(max_lines);
        Some(lines[start..].join("\n"))
    }

    fn try_read_tail_inner(&self, max_lines: usize) -> Option<String> {
        self.read_lines_inner(max_lines, false)
    }

    fn selected_text(&self) -> Option<String> {
        let term = self.term.lock_unfair();
        term.selection_to_string().filter(|s| !s.is_empty())
    }

    fn pixel_to_cell_and_side(&self, x: f64, y: f64) -> (usize, usize, Side) {
        let cw = self.cell_w.get().max(1.0);
        let ch = self.cell_h.get().max(1.0);
        let (cols, rows) = self.last_size.get();
        let row = if y < 0.0 {
            0
        } else {
            ((y / ch).floor() as usize).min(rows.saturating_sub(1))
        };
        let (col, side) = if x < 0.0 || cols == 0 {
            (0, Side::Left)
        } else {
            let raw_col = (x / cw).floor() as usize;
            if raw_col >= cols {
                (cols - 1, Side::Right)
            } else {
                let side = if x - (raw_col as f64) * cw < cw * 0.5 {
                    Side::Left
                } else {
                    Side::Right
                };
                (raw_col, side)
            }
        };
        (row, col, side)
    }

    fn pixel_to_cell(&self, x: f64, y: f64) -> (usize, usize) {
        let (row, col, _) = self.pixel_to_cell_and_side(x, y);
        (row, col)
    }

    fn start_selection_at_pixel(&self, x: f64, y: f64) {
        let (row, col, side) = self.pixel_to_cell_and_side(x, y);
        let mut term = self.term.lock_unfair();
        let pt = viewport_to_point(term.grid().display_offset(), Point::new(row, Column(col)));
        term.selection = Some(Selection::new(SelectionType::Simple, pt, side));
    }

    fn update_selection_at_pixel(&self, x: f64, y: f64) {
        let (row, col, side) = self.pixel_to_cell_and_side(x, y);
        let mut term = self.term.lock_unfair();
        let pt = viewport_to_point(term.grid().display_offset(), Point::new(row, Column(col)));
        if let Some(sel) = term.selection.as_mut() {
            sel.update(pt, side);
        }
    }

    fn resize_terminal(&self, width: i32, height: i32) {
        let cw = self.cell_w.get().max(2.0);
        let ch = self.cell_h.get().max(4.0);
        // Never resize the PTY before GTK has allocated a real widget size!
        if (width as f64) < cw * 6.0 || (height as f64) < ch * 2.0 {
            return;
        }
        let cols = ((width as f64) / cw).floor().max(6.0) as usize;
        let rows = ((height as f64) / ch).floor().max(2.0) as usize;
        if (cols, rows) == self.last_size.get() {
            return;
        }
        self.last_size.set((cols, rows));
        self.term.lock_unfair().resize(Dims {
            columns: cols,
            screen_lines: rows,
        });
        if let Some(channel) = self.channel.take() {
            let _ = channel.send(Msg::Resize(WindowSize {
                num_lines: rows as u16,
                num_cols: cols as u16,
                cell_width: cw.round() as u16,
                cell_height: ch.round() as u16,
            }));
            self.channel.set(Some(channel));
        }
    }

    /// Paste text into the PTY, honouring bracketed-paste mode (DECSET 2004).
    ///
    /// Without the `ESC [ 200 ~ … ESC [ 201 ~` bracket, every newline reaches the
    /// application as a plain Enter: TUIs such as pi then submit each pasted row
    /// instead of showing one `[paste #1 +N lines]` marker.
    fn paste(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let bracketed = self
            .term
            .lock_unfair()
            .mode()
            .contains(TermMode::BRACKETED_PASTE);
        self.write(paste_payload(text, bracketed).into_bytes());
    }

    /// The application's mouse-tracking mode, when it wants pointer events.
    fn mouse_mode(&self) -> Option<TermMode> {
        let mode = *self.term.lock_unfair().mode();
        mode.intersects(TermMode::MOUSE_MODE).then_some(mode)
    }

    /// Encode one xterm mouse report (SGR 1006 when negotiated, legacy X10 otherwise).
    fn write_mouse(
        &self,
        mode: TermMode,
        button: u16,
        mods: gdk::ModifierType,
        cell: (usize, usize),
        release: bool,
    ) {
        let (row, col) = cell;
        let (cols, rows) = self.last_size.get();
        let x = col.saturating_add(1).min(cols.max(1));
        let y = row.saturating_add(1).min(rows.max(1));
        let mut code = button;
        if mods.contains(gdk::ModifierType::SHIFT_MASK) {
            code += 4;
        }
        if mods.contains(gdk::ModifierType::ALT_MASK) {
            code += 8;
        }
        if mods.contains(gdk::ModifierType::CONTROL_MASK) {
            code += 16;
        }
        let bytes = if mode.contains(TermMode::SGR_MOUSE) {
            let terminator = if release { 'm' } else { 'M' };
            format!("\x1b[<{code};{x};{y}{terminator}").into_bytes()
        } else {
            let b = if release { 3 } else { code };
            vec![
                0x1b,
                b'[',
                b'M',
                (32 + b).min(255) as u8,
                ((32 + x) as u16).min(255) as u8,
                ((32 + y) as u16).min(255) as u8,
            ]
        };
        self.write(bytes);
    }

    fn write(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.cursor_visible.set(true);
        if let Some(channel) = self.channel.take() {
            let _ = channel.send(Msg::Input(bytes.into()));
            self.channel.set(Some(channel));
        }
    }

    fn current_abs_cursor_line(&self) -> i32 {
        let Some(term) = self.term.try_lock_unfair() else {
            return self.last_scanned_abs.get();
        };
        let hist = term.grid().history_size() as i32;
        let cur = term.grid().cursor.point.line.0;
        hist + cur
    }

    fn record_output_activity(&self) -> Vec<WorkflowMarker> {
        let mut newly_added = Vec::new();
        let Some(term) = self.term.try_lock_unfair() else {
            return newly_added;
        };
        let hist = term.grid().history_size() as i32;
        let cur_line = term.grid().cursor.point.line.0;
        let cur_abs = hist + cur_line;
        let ts = now_ms();

        {
            let mut anchors = self.time_anchors.borrow_mut();
            let should_push = match anchors.last() {
                None => true,
                Some((last_abs, last_ts)) => cur_abs > *last_abs || ts.saturating_sub(*last_ts) > 150,
            };
            if should_push {
                anchors.push((cur_abs, ts));
                if anchors.len() > 4000 {
                    anchors.drain(0..1000);
                }
            }
        }

        // Scan all grid lines from `last_scanned_abs` through the bottom of the screen
        // (including lines that already scrolled into history during a fast burst!)
        let cols = term.columns();
        let screen_lines = term.screen_lines() as i32;
        let start_abs = (self.last_scanned_abs.get() - 1).max(0);
        let end_abs = hist + screen_lines - 1;
        let mut row_texts: Vec<(i32, String)> = Vec::new();
        for abs_l in start_abs..=end_abs {
            let grid_line = abs_l - hist;
            if grid_line < -hist || grid_line >= screen_lines {
                continue;
            }
            let mut s = String::with_capacity(cols);
            for col in 0..cols {
                let ch = term.grid()[Point::new(Line(grid_line), Column(col))].c;
                s.push(if ch == '\0' { ' ' } else { ch });
            }
            let trimmed = s.trim().to_string();
            if !trimmed.is_empty() {
                row_texts.push((abs_l, trimmed));
            }
        }
        drop(term);

        for (abs_l, trimmed) in row_texts {
            if let Some((step_id, label, kind)) = detect_workflow_line(&trimmed) {
                let mut markers = self.markers.borrow_mut();
                if let Some(existing) = markers
                    .iter_mut()
                    .find(|m| m.step_id.eq_ignore_ascii_case(&step_id))
                {
                    existing.abs_line = abs_l;
                    existing.label = label;
                    existing.kind = kind;
                } else {
                    let marker = WorkflowMarker {
                        step_id,
                        label,
                        kind,
                        abs_line: abs_l,
                        timestamp_ms: ts,
                    };
                    markers.push(marker.clone());
                    newly_added.push(marker);
                }
            }
        }
        self.last_scanned_abs.set(cur_abs);
        newly_added
    }

    /// Refresh the scrollbar after the user scrolled. Panes no longer mirror each
    /// other's scrollback: every terminal in a tab scrolls on its own.
    fn emit_user_scroll(&self) {
        self.sync_scrollbar();
    }

    fn sync_scrollbar(&self) {
        if self.updating_scrollbar.get() {
            return;
        }
        let Some(term) = self.term.try_lock_unfair() else {
            return;
        };
        let hist = term.grid().history_size() as f64;
        let offset = term.grid().display_offset() as f64;
        let rows = (self.last_size.get().1.max(1)) as f64;
        drop(term);

        self.updating_scrollbar.set(true);
        let upper = (hist + rows).max(rows);
        let val = (hist - offset).clamp(0.0, hist);
        self.scroll_adj.configure(
            val,
            0.0,
            upper,
            1.0,
            (rows * 0.5).max(1.0),
            rows,
        );
        self.vscrollbar.set_visible(hist > 0.0);
        self.updating_scrollbar.set(false);
    }

    fn scrub_to_y(&self, y: f64, height: f64) {
        if height <= 1.0 {
            return;
        }
        let frac = (y / height).clamp(0.0, 1.0);
        {
            let mut term = self.term.lock_unfair();
            let hist = term.grid().history_size() as i32;
            if hist <= 0 {
                return;
            }
            let cur_offset = term.grid().display_offset() as i32;
            let desired_top = ((hist as f64) * frac).round() as i32;
            let desired_offset = (hist - desired_top).clamp(0, hist);
            let delta = desired_offset - cur_offset;
            if delta != 0 {
                term.scroll_display(Scroll::Delta(delta));
            }
        }
        self.emit_user_scroll();
    }
}

fn detect_workflow_line(line: &str) -> Option<(String, String, MarkerKind)> {
    // Strip common prompt prefix before matching
    let clean = if let Some((_, after)) = line.rsplit_once("$ ") {
        after.trim()
    } else if let Some((_, after)) = line.rsplit_once("# ") {
        after.trim()
    } else {
        line
    };
    if clean.is_empty() {
        return None;
    }

    // Ignore shell command lines that contain printf/echo commands
    if clean.starts_with("echo ")
        || clean.starts_with("printf ")
        || clean.contains("printf '")
        || clean.contains("for i in ")
    {
        return None;
    }

    if let Some(rest) = clean.strip_prefix("[STEP ") {
        if let Some((id, tail)) = rest.split_once(']') {
            let step_id = id.trim().to_string();
            let label = tail.trim().trim_start_matches(':').trim().to_string();
            let kind = MarkerKind::from_str(&label);
            return Some((
                step_id.clone(),
                if label.is_empty() { step_id } else { label },
                kind,
            ));
        }
    }

    for (prefix, kind) in [
        ("TASK ", MarkerKind::Task),
        ("● TASK ", MarkerKind::Task),
        ("REQ ", MarkerKind::Task),
        ("▶ ", MarkerKind::Task),
        ("RESULT ", MarkerKind::Resolved),
        ("✔ ", MarkerKind::Resolved),
        ("DONE ", MarkerKind::Resolved),
        ("QUESTION ", MarkerKind::Question),
        ("⚑ ", MarkerKind::Question),
    ] {
        if let Some(rest) = clean.strip_prefix(prefix) {
            let rest = rest.trim();
            let first_token = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
            let step_id = if !first_token.is_empty() && first_token.len() <= 12 {
                first_token.to_string()
            } else {
                kind.tag().to_string()
            };
            let label: String = clean.chars().take(36).collect();
            return Some((step_id, label, kind));
        }
    }
    None
}

/// Compute visible `(viewport_row, start_col, end_col)` spans for a grid
/// `SelectionRange` at the given `display_offset` and viewport dimensions.
fn visible_selection_spans(
    selection: SelectionRange,
    display_offset: usize,
    total_rows: usize,
    total_cols: usize,
) -> Vec<(usize, usize, usize)> {
    if total_rows == 0 || total_cols == 0 {
        return Vec::new();
    }
    let offset = display_offset as i32;
    let last_col = total_cols - 1;
    let vis_start = selection.start.line.0.max(-offset);
    let vis_end = selection.end.line.0.min(total_rows as i32 - 1 - offset);
    if vis_start > vis_end {
        return Vec::new();
    }
    let mut spans = Vec::with_capacity((vis_end - vis_start + 1) as usize);
    for grid_line in vis_start..=vis_end {
        let vline = (grid_line + offset) as usize;
        let (c0, c1) = if selection.is_block {
            (
                selection.start.column.0.min(last_col),
                selection.end.column.0.min(last_col),
            )
        } else {
            let c0 = if grid_line == selection.start.line.0 {
                selection.start.column.0.min(last_col)
            } else {
                0
            };
            let c1 = if grid_line == selection.end.line.0 {
                selection.end.column.0.min(last_col)
            } else {
                last_col
            };
            (c0, c1)
        };
        if c1 >= c0 {
            spans.push((vline, c0, c1));
        }
    }
    spans
}

struct Dims {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }
    fn screen_lines(&self) -> usize {
        self.screen_lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

// ---------------------------------------------------------------- widget

pub mod imp {
    use super::*;
    #[allow(unused_imports)]
    use glib::subclass::prelude::*;
    #[allow(unused_imports)]
    use gtk4::subclass::prelude::WidgetImplExt as _;

    #[derive(Default)]
    pub struct TerminalArea {
        pub(crate) state: RefCell<Option<Rc<TermState>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TerminalArea {
        const NAME: &'static str = "GroveTerminalArea";
        type Type = super::TerminalArea;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TerminalArea {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            obj.set_can_focus(true);
            obj.set_hexpand(true);
            obj.set_vexpand(true);
        }
    }

    impl WidgetImpl for TerminalArea {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (80, 480, -1, -1),
                gtk::Orientation::Vertical => (48, 260, -1, -1),
                _ => (60, 300, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let state = self.state.borrow().clone();
            if let Some(state) = state {
                render(&state, &obj, snapshot, obj.width(), obj.height());
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            if width > 40 && height > 24 {
                if let Some(state) = self.state.borrow().as_ref() {
                    state.resize_terminal(width, height);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct TerminalArea(ObjectSubclass<imp::TerminalArea>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TerminalArea {
    pub fn new() -> Self {
        glib::Object::builder().build()
    }

    fn set_state(&self, state: Rc<TermState>) {
        self.imp().state.replace(Some(state));
        self.queue_draw();
    }
}

pub struct TerminalWidget {
    pub area: TerminalArea,
    pub pane_box: gtk::Box,
    pub pane_header: gtk::Box,
    pub term_body: gtk::Box,
    pub resize_bar: gtk::Box,
    collapse_btn: gtk::Button,
    height_btn: gtk::Button,
    promote_btn: gtk::Button,
    pane_dot: gtk::Box,
    pane_id_label: gtk::Label,
    pane_cwd_label: gtk::Label,
    pane_status_label: gtk::Label,
    pub id: RefCell<String>,
    pub alias: RefCell<String>,
    pub spawn_id: String,
    pub creator_pane: RefCell<String>,
    pub cwd: RefCell<PathBuf>,
    pub command: RefCell<String>,
    pub mode: RefCell<String>,
    pub theme: RefCell<String>,
    pub model: RefCell<String>,
    pub status_caption: RefCell<String>,
    pub child_pid: Cell<Option<u32>>,
    pub is_subagent: Cell<bool>,
    pub is_brain_pane: Cell<bool>,
    pub collapsed: Cell<bool>,
    pub card_height: Cell<i32>,
    pub custom_height: Cell<bool>,
    on_height_changed: RefCell<Option<Rc<dyn Fn(i32)>>>,
    state: Rc<TermState>,
}

impl TerminalWidget {
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn new(
        cwd: &Path,
        font: &str,
        shell: Option<&str>,
        palette: Palette,
        id: &str,
        scrollback: usize,
        on_zoom: Rc<dyn Fn(i32)>,
    ) -> Rc<TerminalWidget> {
        Self::new_with_command(
            cwd, font, shell, palette, id, None, None, scrollback, "", "skip", true, on_zoom,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_command(
        cwd: &Path,
        font: &str,
        shell: Option<&str>,
        palette: Palette,
        id: &str,
        tab_id: Option<usize>,
        creator_pane: Option<&str>,
        scrollback: usize,
        command: &str,
        mode: &str,
        keep_open: bool,
        on_zoom: Rc<dyn Fn(i32)>,
    ) -> Rc<TerminalWidget> {
        let area = TerminalArea::new();
        area.add_css_class("grove-terminal");

        let pane_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        pane_box.add_css_class("grove-pane");
        pane_box.set_hexpand(true);
        pane_box.set_vexpand(true);
        pane_box.set_widget_name(id);

        // -- optional pane header bar -------------------------------------
        let pane_header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        pane_header.add_css_class("grove-pane-header");
        pane_header.set_visible(false);

        let pane_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        pane_dot.add_css_class("grove-pane-dot");
        pane_dot.set_valign(gtk::Align::Center);
        pane_header.append(&pane_dot);

        let pane_id_label = gtk::Label::new(Some(id));
        pane_id_label.add_css_class("grove-pane-id");
        pane_id_label.set_valign(gtk::Align::Center);
        pane_header.append(&pane_id_label);

        let pane_cwd_label = gtk::Label::new(Some(&pretty_path(cwd)));
        pane_cwd_label.add_css_class("grove-pane-cwd");
        pane_cwd_label.set_xalign(0.0);
        pane_cwd_label.set_ellipsize(pango::EllipsizeMode::Middle);
        pane_cwd_label.set_hexpand(true);
        pane_header.append(&pane_cwd_label);

        let pane_status_label = gtk::Label::new(None);
        pane_status_label.add_css_class("grove-pane-status");
        pane_status_label.set_valign(gtk::Align::Center);
        pane_status_label.set_visible(false);
        pane_header.append(&pane_status_label);

        let scroll_adj = gtk::Adjustment::new(0.0, 0.0, 24.0, 1.0, 12.0, 24.0);
        let vscrollbar = gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&scroll_adj));
        vscrollbar.add_css_class("grove-term-scrollbar");
        vscrollbar.set_visible(false);

        let term_body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        term_body.set_hexpand(true);
        term_body.set_vexpand(true);
        term_body.append(&area);
        term_body.append(&vscrollbar);

        let resize_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        resize_bar.add_css_class("grove-pane-resize-handle");
        resize_bar.set_hexpand(true);
        resize_bar.set_halign(gtk::Align::Fill);
        resize_bar.set_cursor_from_name(Some("ns-resize"));
        resize_bar.set_tooltip_text(Some(
            "Drag to extend or shrink height (double-click to toggle tall/normal)",
        ));
        resize_bar.set_visible(false);
        let resize_grip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        resize_grip.add_css_class("grove-pane-resize-grip");
        resize_grip.set_halign(gtk::Align::Center);
        resize_grip.set_valign(gtk::Align::Center);
        resize_grip.set_hexpand(true);
        resize_bar.append(&resize_grip);

        pane_box.append(&pane_header);
        pane_box.append(&term_body);
        pane_box.append(&resize_bar);

        let ctx = area.pango_context();
        let (family, size) = split_font(font);
        let desc = pango::FontDescription::from_string(&format!("{family} {size}"));
        ctx.set_font_description(Some(&desc));
        let (cell_w, cell_h, glyph_h) = measure_cell(&ctx, &desc, 1.05);

        let (tx, rx) = std::sync::mpsc::channel::<Event>();

        let term = Arc::new(FairMutex::new(Term::new(
            TermConfig {
                scrolling_history: scrollback,
                ..TermConfig::default()
            },
            &Dims {
                columns: 80,
                screen_lines: 24,
            },
            Proxy { tx: tx.clone() },
        )));

        let state = Rc::new(TermState {
            term,
            palette: RefCell::new(palette),
            font_family: RefCell::new(family),
            font_size: Cell::new(size),
            font_scale: Cell::new(1.0),
            line_height: Cell::new(1.05),
            cursor_shape: Cell::new(CursorShape::Block),
            cursor_blink: Cell::new(true),
            cursor_visible: Cell::new(true),
            bell_mode: RefCell::new("visual".into()),
            cell_w: Cell::new(cell_w),
            cell_h: Cell::new(cell_h),
            glyph_h: Cell::new(glyph_h),
            id: RefCell::new(id.to_string()),
            channel: Cell::new(None),
            on_title: RefCell::new(None),
            on_exit: RefCell::new(None),
            on_bell: RefCell::new(None),
            on_focus: RefCell::new(None),
            on_action: RefCell::new(None),
            on_marker_added: RefCell::new(None),
            markers: RefCell::new(Vec::new()),
            time_anchors: RefCell::new(Vec::new()),
            last_scanned_abs: Cell::new(0),
            active_sync_step: RefCell::new(None),
            last_title: RefCell::new(String::new()),
            last_size: Cell::new((80, 24)),
            created_at: std::time::Instant::now(),
            drag_origin: Cell::new((0.0, 0.0)),
            drag_last_pos: Cell::new((0.0, 0.0)),
            drag_moved: Cell::new(false),
            dragging_selection: Cell::new(false),
            drag_autoscroll_active: Cell::new(false),
            clipboard_cache: RefCell::new(String::new()),
            pointer_cell: Cell::new((0, 0)),
            mouse_down: Cell::new(false),
            scroll_acc: Cell::new(0.0),
            scrubbing_minimap: Cell::new(false),
            updating_scrollbar: Cell::new(false),
            scroll_adj: scroll_adj.clone(),
            vscrollbar: vscrollbar.clone(),
            is_subagent: Cell::new(false),
            show_inline_checkpoints: Cell::new(false),
            clean_mode: Cell::new(true),
            exited_fired: Cell::new(false),
            hover_drop_edge: Cell::new(None),
        });
        area.set_state(state.clone());

        // Wire scrollbar drag -> terminal scrollback offset
        {
            let st = state.clone();
            let weak_a = area.downgrade();
            scroll_adj.connect_value_changed(move |adj| {
                if st.updating_scrollbar.get() {
                    return;
                }
                {
                    let mut term = st.term.lock_unfair();
                    let hist = term.grid().history_size() as i32;
                    let cur_offset = term.grid().display_offset() as i32;
                    let desired_offset = (hist - (adj.value().round() as i32)).clamp(0, hist);
                    let delta = desired_offset - cur_offset;
                    if delta != 0 {
                        term.scroll_display(Scroll::Delta(delta));
                    }
                }
                if let Some(a) = weak_a.upgrade() {
                    a.queue_draw();
                }
                st.emit_user_scroll();
            });
        }

        // Sub-agent specific header controls: Collapse, Height cycle, Promote to Brain
        let collapse_btn = gtk::Button::from_icon_name("pan-down-symbolic");
        collapse_btn.add_css_class("flat");
        collapse_btn.add_css_class("grove-pane-action");
        collapse_btn.set_valign(gtk::Align::Center);
        collapse_btn.set_tooltip_text(Some("Collapse / Expand this sub-agent card"));
        collapse_btn.set_visible(false);
        pane_header.append(&collapse_btn);

        let height_btn = gtk::Button::from_icon_name("view-fullscreen-symbolic");
        height_btn.add_css_class("flat");
        height_btn.add_css_class("grove-pane-action");
        height_btn.set_valign(gtk::Align::Center);
        height_btn.set_tooltip_text(Some("Cycle sub-agent card height (Compact / Normal / Tall)"));
        height_btn.set_visible(false);
        pane_header.append(&height_btn);

        let promote_btn = gtk::Button::from_icon_name("go-first-symbolic");
        promote_btn.add_css_class("flat");
        promote_btn.add_css_class("grove-pane-action");
        promote_btn.set_valign(gtk::Align::Center);
        promote_btn.set_tooltip_text(Some("Swap this sub-agent into the main Brain panel"));
        promote_btn.set_visible(false);
        {
            let st = state.clone();
            promote_btn.connect_clicked(move |_| {
                let cb = st.on_action.borrow().clone();
                if let Some(cb) = cb {
                    cb(TermAction::PromoteToBrain);
                }
            });
        }
        pane_header.append(&promote_btn);

        // Wire pane header action buttons
        for (icon, tooltip, action) in [
            (
                "view-dual-symbolic",
                "Split Right (Horizontal — Ctrl+Shift+D)",
                TermAction::SplitRight,
            ),
            (
                "view-paged-symbolic",
                "Split Below (Vertical — Ctrl+Shift+E)",
                TermAction::SplitDown,
            ),
            (
                "tab-new-symbolic",
                "Move this pane to another tab or a new tab… (or drag header onto a tab or pane edge)",
                TermAction::MoveToTabChooser,
            ),
            (
                "document-edit-symbolic",
                "Edit Terminal ID / Model / Theme…",
                TermAction::EditMeta,
            ),
            (
                "window-close-symbolic",
                "Close Pane (Ctrl+Shift+W)",
                TermAction::ClosePane,
            ),
        ] {
            let btn = gtk::Button::from_icon_name(icon);
            btn.add_css_class("flat");
            btn.add_css_class("grove-pane-action");
            btn.set_valign(gtk::Align::Center);
            btn.set_tooltip_text(Some(tooltip));
            let st = state.clone();
            btn.connect_clicked(move |_| {
                let cb = st.on_action.borrow().clone();
                if let Some(cb) = cb {
                    cb(action.clone());
                }
            });
            pane_header.append(&btn);
        }

        // -- spawn --------------------------------------------------------
        let mut tty_options = TtyOptions::default();
        tty_options.working_directory = Some(cwd.to_path_buf());
        let resolved_shell = shell
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "/bin/sh".into());

        if let Some(test) = std::env::var_os("GROVE_SHELL_TEST") {
            tty_options.shell = Some(Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), test.to_string_lossy().into_owned()],
            ));
        } else if mode == "run" && !command.trim().is_empty() && !keep_open {
            tty_options.shell = Some(Shell::new(
                resolved_shell,
                vec!["-c".into(), command.to_string()],
            ));
        } else if let Some(shell) = shell.filter(|s| !s.trim().is_empty()) {
            tty_options.shell = Some(Shell::new(shell.to_string(), Vec::new()));
        }

        tty_options.env.insert("TERM".into(), "xterm-256color".into());
        tty_options.env.insert("COLORTERM".into(), "truecolor".into());
        tty_options.env.insert("CHOAB_TERMINAL".into(), "1".into());
        tty_options.env.insert("CHOAB_PANE_ID".into(), id.to_string());
        if let Some(tid) = tab_id {
            tty_options.env.insert("CHOAB_TAB_ID".into(), tid.to_string());
        }
        let clean_creator = creator_pane.map(str::trim).filter(|s| !s.is_empty());
        if let Some(cp) = clean_creator {
            tty_options
                .env
                .insert("CHOAB_CREATOR_PANE".into(), cp.to_string());
            tty_options
                .env
                .insert("CHOAB_BRAIN_PANE".into(), cp.to_string());
        }
        tty_options.env.insert("GROVE".into(), "1".into());
        if let Ok(exe) = std::env::current_exe() {
            let exe_str = exe.to_string_lossy().to_string();
            tty_options.env.insert("CHOAB_BIN".into(), exe_str);
            if let Some(dir) = exe.parent() {
                let old_path = std::env::var("PATH").unwrap_or_default();
                let new_path = format!("{}:{}", dir.display(), old_path);
                tty_options.env.insert("PATH".into(), new_path);
            }
        }

        let mut child_pid = None;
        match tty::new(
            &tty_options,
            WindowSize {
                num_lines: 24,
                num_cols: 80,
                cell_width: cell_w.round() as u16,
                cell_height: cell_h.round() as u16,
            },
            0,
        ) {
            Ok(pty) => {
                #[cfg(unix)]
                {
                    child_pid = Some(pty.child().id());
                }
                let event_loop = EventLoop::new(
                    state.term.clone(),
                    Proxy { tx: tx.clone() },
                    pty,
                    false,
                    false,
                )
                .expect("event loop creation");
                let channel = event_loop.channel();
                state.channel.set(Some(channel));
                let join = event_loop.spawn();
                std::thread::spawn(move || {
                    let _ = join.join();
                    let _ = tx.send(Event::ChildExit(0));
                });
            }
            Err(err) => {
                eprintln!("grove: could not start a shell: {err}");
                paint_placeholder(
                    &state,
                    &format!("Grove could not start a shell:\r\n{err}\r\n"),
                );
            }
        }

        area.set_widget_name(id);
        let widget = Rc::new(TerminalWidget {
            area: area.clone(),
            pane_box,
            pane_header,
            term_body,
            resize_bar: resize_bar.clone(),
            collapse_btn: collapse_btn.clone(),
            height_btn: height_btn.clone(),
            promote_btn,
            pane_dot,
            pane_id_label,
            pane_cwd_label,
            pane_status_label,
            id: RefCell::new(id.into()),
            alias: RefCell::new(id.into()),
            spawn_id: id.into(),
            creator_pane: RefCell::new(clean_creator.unwrap_or("").into()),
            cwd: RefCell::new(cwd.to_path_buf()),
            command: RefCell::new(command.to_string()),
            mode: RefCell::new(mode.into()),
            theme: RefCell::new(String::new()),
            model: RefCell::new(String::new()),
            status_caption: RefCell::new(String::new()),
            child_pid: Cell::new(child_pid),
            is_subagent: Cell::new(false),
            is_brain_pane: Cell::new(false),
            collapsed: Cell::new(false),
            card_height: Cell::new(280),
            custom_height: Cell::new(false),
            on_height_changed: RefCell::new(None),
            state: state.clone(),
        });

        // Wire sub-agent card collapse/expand, height cycle, and smooth drag-to-resize handle
        {
            let weak_w = Rc::downgrade(&widget);
            collapse_btn.connect_clicked(move |btn| {
                let Some(w) = weak_w.upgrade() else { return };
                let next = !w.collapsed.get();
                w.collapsed.set(next);
                w.term_body.set_visible(!next);
                w.resize_bar.set_visible(!next && w.is_subagent.get());
                btn.set_icon_name(if next {
                    "pan-end-symbolic"
                } else {
                    "pan-down-symbolic"
                });
                w.pane_box
                    .set_height_request(if next { 32 } else { w.card_height.get() });
            });
        }
        {
            let weak_w = Rc::downgrade(&widget);
            height_btn.connect_clicked(move |_| {
                let Some(w) = weak_w.upgrade() else { return };
                let cur = w.card_height.get();
                let next = if cur < 230 {
                    280
                } else if cur < 350 {
                    440
                } else if cur < 520 {
                    640
                } else {
                    200
                };
                w.set_card_height(next, true);
                let cb = w.on_height_changed.borrow().clone();
                if let Some(cb) = cb {
                    cb(next);
                }
            });
        }
        {
            let weak_w = Rc::downgrade(&widget);
            let drag = gtk::GestureDrag::new();
            drag.set_button(1);
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            let origin_xy = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
            let height_offset = Rc::new(Cell::new(0.0_f64));
            {
                let weak_w = weak_w.clone();
                let origin_xy = origin_xy.clone();
                let height_offset = height_offset.clone();
                drag.connect_drag_begin(move |gesture, x, y| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    origin_xy.set((x, y));
                    let Some(w) = weak_w.upgrade() else { return };
                    w.pane_box.add_css_class("resizing");
                    let cur_h = w.pane_box.height().max(w.card_height.get()).max(120) as f64;
                    if let Some(pt) = w
                        .resize_bar
                        .compute_point(&w.pane_box, &graphene::Point::new(x as f32, y as f32))
                    {
                        height_offset.set(cur_h - (pt.y() as f64));
                    } else {
                        height_offset.set(0.0);
                    }
                });
            }
            {
                let weak_w = weak_w.clone();
                let origin_xy = origin_xy.clone();
                let height_offset = height_offset.clone();
                drag.connect_drag_update(move |_gesture, dx, dy| {
                    let Some(w) = weak_w.upgrade() else { return };
                    let (ox, oy) = origin_xy.get();
                    if let Some(pt) = w.resize_bar.compute_point(
                        &w.pane_box,
                        &graphene::Point::new((ox + dx) as f32, (oy + dy) as f32),
                    ) {
                        let desired = ((pt.y() as f64) + height_offset.get()).round() as i32;
                        let clamped = desired.clamp(110, 2200);
                        w.set_card_height(clamped, true);
                    }
                });
            }
            {
                let weak_w = weak_w.clone();
                drag.connect_drag_end(move |_gesture, _dx, _dy| {
                    let Some(w) = weak_w.upgrade() else { return };
                    w.pane_box.remove_css_class("resizing");
                    let final_h = w.card_height.get();
                    let cb = w.on_height_changed.borrow().clone();
                    if let Some(cb) = cb {
                        cb(final_h);
                    }
                });
            }
            resize_bar.add_controller(drag);

            let dbl_click = gtk::GestureClick::new();
            dbl_click.set_button(1);
            let weak_w2 = Rc::downgrade(&widget);
            dbl_click.connect_pressed(move |gesture, n_press, _x, _y| {
                if n_press == 2 {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if let Some(w) = weak_w2.upgrade() {
                        let cur = w.card_height.get();
                        let next = if cur < 420 { 560 } else { 280 };
                        w.set_card_height(next, true);
                        let cb = w.on_height_changed.borrow().clone();
                        if let Some(cb) = cb {
                            cb(next);
                        }
                    }
                }
            });
            resize_bar.add_controller(dbl_click);
        }

        // Write initial mirror file immediately so CLI / extension pane discovery
        // (`$XDG_RUNTIME_DIR/choab-terminal/<id>.txt`) sees the pane right away.
        if !id.is_empty() {
            let _ = std::fs::write(crate::paths::mirror_path(id), "");
        }

        // -- pump events into the GTK main loop ---------------------------
        {
            let weak_widget = Rc::downgrade(&widget);
            let mut last_mirror =
                std::time::Instant::now() - std::time::Duration::from_secs(2);
            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let Some(w) = weak_widget.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let state = &w.state;
                let area = &w.area;
                let mut redraw = false;
                let mut exited = false;
                while let Ok(event) = rx.try_recv() {
                    match event {
                        Event::Wakeup => redraw = true,
                        Event::ChildExit(_) => {
                            redraw = true;
                            exited = true;
                        }
                        Event::Bell => {
                            let bell_mode = state.bell_mode.borrow().clone();
                            if bell_mode != "none" {
                                area.remove_css_class("bell");
                                area.add_css_class("bell");
                                let weak_a = area.downgrade();
                                glib::timeout_add_local_once(
                                    std::time::Duration::from_millis(280),
                                    move || {
                                        if let Some(a) = weak_a.upgrade() {
                                            a.remove_css_class("bell");
                                        }
                                    },
                                );
                                let cb = state.on_bell.borrow().clone();
                                if let Some(cb) = cb {
                                    cb();
                                }
                            }
                        }
                        Event::PtyWrite(text) => state.write(text.into_bytes()),
                        // OSC 52: the app asked us to put text on the system clipboard.
                        Event::ClipboardStore(_, text) => {
                            *state.clipboard_cache.borrow_mut() = text.clone();
                            if let Some(display) = gdk::Display::default() {
                                display.clipboard().set_text(&text);
                            }
                        }
                        // OSC 52 query: answer from the last text we copied (reads are async).
                        Event::ClipboardLoad(_, formatter) => {
                            let text = state.clipboard_cache.borrow().clone();
                            let reply = formatter(&text);
                            if !reply.is_empty() {
                                state.write(reply.into_bytes());
                            }
                        }
                        // OSC 10/11/12: report palette colours so TUIs can adapt.
                        Event::ColorRequest(index, formatter) => {
                            let palette = state.palette.borrow().clone();
                            let color = match index {
                                i @ 0..=15 => palette.colors[i],
                                256 => palette.bg,
                                _ => palette.fg,
                            };
                            let rgb = Rgb {
                                r: (color.red() * 255.0).round() as u8,
                                g: (color.green() * 255.0).round() as u8,
                                b: (color.blue() * 255.0).round() as u8,
                            };
                            state.write(formatter(rgb).into_bytes());
                        }
                        // CSI 18 t: report the text area size in cells.
                        Event::TextAreaSizeRequest(formatter) => {
                            let (cols, rows) = state.last_size.get();
                            let size = WindowSize {
                                num_lines: rows as u16,
                                num_cols: cols as u16,
                                cell_width: state.cell_w.get().round() as u16,
                                cell_height: state.cell_h.get().round() as u16,
                            };
                            state.write(formatter(size).into_bytes());
                        }
                        Event::Title(title) => {
                            *state.last_title.borrow_mut() = title.clone();
                            w.refresh_header_labels();
                            let callback = state.on_title.borrow().clone();
                            if let Some(callback) = callback {
                                callback(title);
                            }
                        }
                        _ => {}
                    }
                }
                if redraw {
                    let newly_added = state.record_output_activity();
                    if !newly_added.is_empty() {
                        let cb = state.on_marker_added.borrow().clone();
                        if let Some(cb) = cb {
                            for m in newly_added {
                                cb(m);
                            }
                        }
                    }
                    area.queue_draw();
                    state.sync_scrollbar();
                }
                if last_mirror.elapsed() >= std::time::Duration::from_millis(80) {
                    last_mirror = std::time::Instant::now();
                    if !state.exited_fired.get() && w.is_process_dead() {
                        exited = true;
                    }
                    if redraw {
                        w.refresh_header_labels();
                        if let Some(text) = state.try_read_tail_inner(2000) {
                            let id_now = state.id.borrow().clone();
                            if !id_now.is_empty() {
                                let mirror_path = crate::paths::mirror_path(&id_now);
                                let _ = std::fs::write(&mirror_path, &text);
                            }
                        }
                    }
                }
                if exited && !state.exited_fired.get() {
                    state.exited_fired.set(true);
                    w.shutdown();
                    let cb = state.on_exit.borrow().clone();
                    if let Some(cb) = cb {
                        cb();
                    }
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }

        // -- cursor blink timer -------------------------------------------
        {
            let weak_area = area.downgrade();
            let state_weak = Rc::downgrade(&state);
            glib::timeout_add_local(std::time::Duration::from_millis(530), move || {
                let (Some(state), Some(area)) = (state_weak.upgrade(), weak_area.upgrade()) else {
                    return glib::ControlFlow::Break;
                };
                if state.cursor_blink.get() && area.has_focus() {
                    state.cursor_visible.set(!state.cursor_visible.get());
                    area.queue_draw();
                } else if !state.cursor_visible.get() {
                    state.cursor_visible.set(true);
                    area.queue_draw();
                }
                glib::ControlFlow::Continue
            });
        }

        install_input_handlers(&widget, on_zoom);
        install_selection_and_menu(&widget);
        install_pane_drag_and_drop(&widget);

        if !command.trim().is_empty() && (mode == "type" || (mode == "run" && keep_open)) {
            let payload = if mode == "run" {
                format!("{command}\r")
            } else {
                command.to_string()
            };
            widget.queue_input(payload);
        }

        widget
    }

    pub fn id(&self) -> String {
        self.id.borrow().clone()
    }

    pub fn alias(&self) -> String {
        let a = self.alias.borrow().clone();
        if a.is_empty() {
            self.id()
        } else {
            a
        }
    }

    pub fn set_alias(&self, alias: &str) {
        let trimmed = alias.trim();
        if !trimmed.is_empty() {
            *self.alias.borrow_mut() = trimmed.to_string();
        }
    }

    pub fn set_id(&self, new_id: &str) {
        let old_id = self.id.borrow().clone();
        let trimmed = new_id.trim();
        if !old_id.is_empty() && old_id != trimmed {
            crate::paths::remove_pane_files(&old_id);
        }
        *self.id.borrow_mut() = trimmed.to_string();
        *self.state.id.borrow_mut() = trimmed.to_string();
        self.area.set_widget_name(trimmed);
        self.pane_box.set_widget_name(trimmed);
        if !trimmed.is_empty() {
            let text = self.read_tail(2000);
            let _ = std::fs::write(crate::paths::mirror_path(trimmed), &text);
        }
        self.refresh_header_labels();
    }

    pub fn set_status_caption(&self, caption: &str) {
        let trimmed = caption.trim().to_string();
        let id = self.id.borrow().clone();
        if !id.is_empty() {
            if trimmed.is_empty() {
                let _ = std::fs::remove_file(crate::paths::title_path(&id));
            } else {
                let _ = std::fs::write(crate::paths::title_path(&id), &trimmed);
            }
        }
        *self.status_caption.borrow_mut() = trimmed;
        self.refresh_header_labels();
    }

    pub fn refresh_header_labels(&self) {
        let id = self.id.borrow().clone();
        let display_id = if id.is_empty() {
            "term".to_string()
        } else {
            id
        };
        self.pane_id_label.set_text(&display_id);
        let cwd = self.current_cwd();
        self.pane_cwd_label.set_text(&pretty_path(&cwd));

        let status = self.status_caption.borrow().clone();
        let model = self.model.borrow().clone();
        for cls in ["working", "done", "blocked"] {
            self.pane_dot.remove_css_class(cls);
        }
        let badge_text = if !status.is_empty() {
            status.clone()
        } else if !model.is_empty() {
            model
                .rsplit('/')
                .next()
                .unwrap_or(&model)
                .to_string()
        } else {
            String::new()
        };
        if badge_text.is_empty() {
            self.pane_status_label.set_visible(false);
        } else {
            self.pane_status_label.set_text(&badge_text);
            self.pane_status_label.set_visible(true);
            let lower = status.to_lowercase();
            if lower.contains("done") || lower.contains("green") {
                self.pane_dot.add_css_class("done");
            } else if lower.contains("blocked") || lower.contains("question") {
                self.pane_dot.add_css_class("blocked");
            } else if lower.contains("working") {
                self.pane_dot.add_css_class("working");
            }
        }
    }

    pub fn set_card_height(&self, height: i32, is_custom: bool) {
        let clamped = height.clamp(110, 2200);
        self.card_height.set(clamped);
        if is_custom {
            self.custom_height.set(true);
        }
        if self.is_subagent.get() && !self.collapsed.get() {
            self.pane_box.set_height_request(clamped);
        }
    }

    pub fn effective_card_height(&self) -> i32 {
        if self.collapsed.get() {
            32
        } else {
            self.card_height.get().max(110)
        }
    }

    pub fn connect_height_changed(&self, callback: Rc<dyn Fn(i32)>) {
        *self.on_height_changed.borrow_mut() = Some(callback);
    }

    pub fn set_subagent_role(&self, is_subagent: bool, default_height: i32) {
        self.is_subagent.set(is_subagent);
        self.state.is_subagent.set(is_subagent);
        self.collapse_btn.set_visible(is_subagent);
        self.height_btn.set_visible(is_subagent);
        self.promote_btn.set_visible(is_subagent);
        self.resize_bar
            .set_visible(is_subagent && !self.collapsed.get());
        if is_subagent {
            if default_height > 100 && !self.custom_height.get() {
                self.card_height.set(default_height);
            }
            self.pane_box.set_vexpand(!self.collapsed.get());
            self.pane_box.set_hexpand(true);
            let h = if self.collapsed.get() {
                32
            } else {
                self.card_height.get()
            };
            self.pane_box.set_height_request(h);
        } else {
            self.collapsed.set(false);
            self.term_body.set_visible(true);
            self.resize_bar.set_visible(false);
            self.pane_box.set_vexpand(true);
            self.pane_box.set_hexpand(true);
            self.pane_box.set_height_request(-1);
        }
        self.refresh_header_labels();
    }

    pub fn update_pane_chrome(&self, is_split: bool, header_mode: &str, pane_gap: i32) {
        let id = self.id.borrow().clone();
        let auto_id = id.is_empty()
            || id == "main"
            || id == "brain"
            || (id.starts_with('t') && id[1..].chars().all(|c| c.is_ascii_digit()));
        let custom_id = !auto_id;
        let has_status =
            !self.status_caption.borrow().is_empty() || !self.model.borrow().is_empty();
        let show_header = match header_mode {
            "always" => true,
            "never" => self.is_subagent.get(),
            _ => is_split || self.is_subagent.get() || (custom_id && is_split) || has_status,
        };
        self.pane_header.set_visible(show_header);

        let gap = if is_split && !self.is_subagent.get() {
            pane_gap.clamp(0, 16)
        } else {
            0
        };
        self.pane_box.set_margin_top(gap);
        self.pane_box.set_margin_bottom(gap);
        self.pane_box.set_margin_start(gap);
        self.pane_box.set_margin_end(gap);
        if gap > 0 || self.is_subagent.get() {
            self.pane_box.add_css_class("framed");
        } else {
            self.pane_box.remove_css_class("framed");
        }
    }

    pub fn theme_override(&self) -> String {
        self.theme.borrow().clone()
    }

    pub fn set_theme_override(&self, theme_id: &str) {
        *self.theme.borrow_mut() = theme_id.trim().to_string();
    }

    pub fn title(&self) -> String {
        self.state.last_title.borrow().clone()
    }

    pub fn current_cwd(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        if let Some(pid) = self.child_pid.get() {
            if let Ok(target) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                if target.is_dir() {
                    *self.cwd.borrow_mut() = target.clone();
                    return target;
                }
            }
        }
        self.cwd.borrow().clone()
    }

    pub fn is_process_dead(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(pid) = self.child_pid.get() {
            match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => return true,
                Ok(stat) => {
                    if let Some(after_comm) = stat.rsplit_once(')') {
                        let state_ch = after_comm.1.trim_start().chars().next().unwrap_or('S');
                        if state_ch == 'Z' || state_ch == 'X' {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn is_busy(&self) -> bool {
        self.foreground_process_info().0
    }

    /// Return `(is_busy, process_name, cmdline)` for the foreground command running in this terminal.
    pub fn foreground_process_info(&self) -> (bool, String, String) {
        #[cfg(target_os = "linux")]
        if let Some(pid) = self.child_pid.get() {
            let mut fg_pid: Option<i64> = None;
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                if let Some(after_comm) = stat.rsplit_once(')') {
                    let fields: Vec<&str> = after_comm.1.split_whitespace().collect();
                    if let Some(tpgid_str) = fields.get(5) {
                        if let Ok(tpgid) = tpgid_str.parse::<i64>() {
                            if tpgid > 0 && tpgid != pid as i64 {
                                fg_pid = Some(tpgid);
                            }
                        }
                    }
                }
            }
            if fg_pid.is_none() {
                if let Ok(children) =
                    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
                {
                    if let Some(first_child) = children
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                    {
                        fg_pid = Some(first_child);
                    }
                }
            }
            if let Some(target_pid) = fg_pid {
                let comm = std::fs::read_to_string(format!("/proc/{target_pid}/comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let cmdline = std::fs::read(format!("/proc/{target_pid}/cmdline"))
                    .map(|bytes| {
                        bytes
                            .split(|&b| b == 0)
                            .filter(|s| !s.is_empty())
                            .map(|s| String::from_utf8_lossy(s).to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !comm.is_empty() || !cmdline.is_empty() {
                    let short_cmd: String = cmdline.chars().take(120).collect();
                    return (
                        true,
                        if comm.is_empty() {
                            "running".into()
                        } else {
                            comm
                        },
                        short_cmd,
                    );
                }
                return (true, "running".into(), String::new());
            }
        }
        (false, "idle".into(), String::new())
    }

    /// Send Ctrl+C (`\x03`) to interrupt a running foreground process (e.g. Node.js, Java, cargo).
    pub fn send_interrupt(&self) {
        self.state.write(vec![0x03]);
    }

    pub fn apply_config(&self, config: &choab_core::config::Config) {
        let font = config.get_str("font");
        let scale = config.get_f64("font-scale").clamp(0.5, 3.0);
        let line_height = {
            let lh = config.get_f64("line-height");
            if lh <= 0.5 { 1.05 } else { lh.clamp(0.9, 1.6) }
        };
        let pad = config.get_i64("padding").clamp(0, 60) as i32;
        let shape = match config.get_str("cursor-shape").as_str() {
            "ibeam" | "beam" => CursorShape::Beam,
            "underline" => CursorShape::Underline,
            _ => CursorShape::Block,
        };
        let blink = config.get_bool("cursor-blink");
        let cursor_accent = config.get_bool("cursor-accent");
        let bell = config.get_str("bell");

        self.area.set_margin_top(pad);
        self.area.set_margin_bottom(pad);
        self.area.set_margin_start(pad);
        self.area.set_margin_end(pad);

        self.state.cursor_shape.set(shape);
        self.state.cursor_blink.set(blink);
        self.state.line_height.set(line_height);
        self.state
            .show_inline_checkpoints
            .set(config.get_bool("show-inline-checkpoints"));
        self.state.clean_mode.set(config.get_bool("clean-mode"));
        *self.state.bell_mode.borrow_mut() = bell;

        let override_theme = self.theme.borrow().clone();
        let theme_id = if !override_theme.is_empty() {
            override_theme
        } else {
            config.get_str("theme")
        };
        let theme = choab_core::themes::get(Some(&theme_id));
        let palette = Palette::from_theme_with(&theme, cursor_accent);
        self.set_palette(palette);
        self.set_font(&font, scale);
        self.refresh_header_labels();
    }

    pub fn apply_command(&self, mode: &str, command: Option<&str>) {
        let text = command
            .map(str::to_string)
            .unwrap_or_else(|| self.command.borrow().clone());
        if text.trim().is_empty() || !matches!(mode, "run" | "type") {
            if mode == "skip" {
                *self.mode.borrow_mut() = "skip".into();
            }
            return;
        }
        *self.command.borrow_mut() = text.clone();
        *self.mode.borrow_mut() = mode.to_string();
        let payload = if mode == "run" {
            format!("{text}\r")
        } else {
            text
        };
        self.state.write(payload.into_bytes());
    }

    pub fn queue_input(&self, payload: String) {
        let elapsed = self.state.created_at.elapsed();
        let startup_wait = std::time::Duration::from_millis(550);
        if elapsed >= startup_wait {
            self.state.write(payload.into_bytes());
        } else {
            let remaining = startup_wait - elapsed;
            let weak_state = Rc::downgrade(&self.state);
            glib::timeout_add_local_once(remaining, move || {
                if let Some(state) = weak_state.upgrade() {
                    state.write(payload.into_bytes());
                }
            });
        }
    }

    pub fn to_layout(&self) -> serde_json::Value {
        let cwd = self.current_cwd();
        let mut node = serde_json::json!({
            "type": "term",
            "cwd": cwd.to_string_lossy(),
            "command": self.command.borrow().clone(),
        });
        let mode = self.mode.borrow().clone();
        if mode != "run" && !mode.is_empty() {
            node["mode"] = mode.into();
        }
        let id = self.id.borrow().clone();
        if !id.is_empty() {
            node["id"] = id.into();
        }
        let theme = self.theme.borrow().clone();
        if !theme.is_empty() {
            node["theme"] = theme.into();
        }
        let model = self.model.borrow().clone();
        if !model.is_empty() {
            node["model"] = model.into();
        }
        if self.custom_height.get() || self.is_subagent.get() {
            let h = self.card_height.get();
            if h >= 110 {
                node["height"] = h.into();
            }
        }
        node
    }

    pub fn connect_title(&self, callback: Rc<dyn Fn(String)>) {
        *self.state.on_title.borrow_mut() = Some(callback);
    }

    pub fn connect_exit(&self, callback: Rc<dyn Fn()>) {
        *self.state.on_exit.borrow_mut() = Some(callback);
    }

    pub fn connect_bell(&self, callback: Rc<dyn Fn()>) {
        *self.state.on_bell.borrow_mut() = Some(callback);
    }

    pub fn connect_focus(&self, callback: Rc<dyn Fn()>) {
        *self.state.on_focus.borrow_mut() = Some(callback);
    }

    pub fn connect_action(&self, callback: Rc<dyn Fn(TermAction)>) {
        *self.state.on_action.borrow_mut() = Some(callback);
    }

    pub fn connect_marker_added(&self, callback: Rc<dyn Fn(WorkflowMarker)>) {
        *self.state.on_marker_added.borrow_mut() = Some(callback);
    }

    pub fn markers(&self) -> Vec<WorkflowMarker> {
        self.state.markers.borrow().clone()
    }

    pub fn add_workflow_marker(
        &self,
        step_id: &str,
        label: &str,
        kind: MarkerKind,
    ) -> WorkflowMarker {
        let abs_line = self.state.current_abs_cursor_line();
        let ts = now_ms();
        let marker = WorkflowMarker {
            step_id: step_id.trim().to_string(),
            label: label.trim().to_string(),
            kind,
            abs_line,
            timestamp_ms: ts,
        };
        {
            let mut list = self.state.markers.borrow_mut();
            if let Some(existing) = list.iter_mut().find(|m| m.step_id == marker.step_id) {
                *existing = marker.clone();
            } else {
                list.push(marker.clone());
            }
        }
        {
            let mut anchors = self.state.time_anchors.borrow_mut();
            anchors.push((abs_line, ts));
        }
        self.area.queue_draw();
        if let Some(cb) = self.state.on_marker_added.borrow().clone() {
            cb(marker.clone());
        }
        marker
    }

    /// Directly feed ANSI bytes into the terminal emulator display without going
    /// through the shell (used for workflow banners / visual checkpoints).
    pub fn feed_local_banner(&self, step_id: &str, label: &str, kind: MarkerKind) {
        self.add_workflow_marker(step_id, label, kind);
    }

    pub fn scroll_to_step(&self, step_id: &str) -> bool {
        let target_abs = {
            let markers = self.state.markers.borrow();
            markers
                .iter()
                .rev()
                .find(|m| m.step_id.eq_ignore_ascii_case(step_id))
                .or_else(|| {
                    markers.iter().rev().find(|m| {
                        m.label
                            .to_lowercase()
                            .contains(&step_id.to_lowercase())
                    })
                })
                .map(|m| m.abs_line)
        };
        let Some(abs_line) = target_abs else {
            return false;
        };
        *self.state.active_sync_step.borrow_mut() = Some(step_id.to_string());
        {
            let mut term = self.state.term.lock();
            let hist = term.grid().history_size() as i32;
            let cur_offset = term.grid().display_offset() as i32;
            let desired = (hist - abs_line + 2).clamp(0, hist);
            let delta = desired - cur_offset;
            if delta != 0 {
                term.scroll_display(Scroll::Delta(delta));
            }
        }
        self.state.sync_scrollbar();
        self.area.queue_draw();
        true
    }

    pub fn scroll_to_timestamp(&self, target_ms: u64, sync_step: Option<String>) {
        let target_abs = {
            let anchors = self.state.time_anchors.borrow();
            anchors
                .iter()
                .min_by_key(|(_, ts)| ts.abs_diff(target_ms))
                .map(|(abs_l, _)| *abs_l)
        };
        let Some(abs_line) = target_abs else {
            return;
        };
        *self.state.active_sync_step.borrow_mut() = sync_step;
        {
            let mut term = self.state.term.lock();
            let hist = term.grid().history_size() as i32;
            let cur_offset = term.grid().display_offset() as i32;
            let desired = (hist - abs_line + 3).clamp(0, hist);
            let delta = desired - cur_offset;
            if delta != 0 {
                term.scroll_display(Scroll::Delta(delta));
            }
        }
        self.state.sync_scrollbar();
        self.area.queue_draw();
    }

    pub fn scroll_to_bottom(&self) {
        *self.state.active_sync_step.borrow_mut() = None;
        self.state.term.lock().scroll_display(Scroll::Bottom);
        self.state.sync_scrollbar();
        self.area.queue_draw();
    }

    pub fn set_palette(&self, palette: Palette) {
        *self.state.palette.borrow_mut() = palette;
        self.area.queue_draw();
    }

    pub fn set_font(&self, font: &str, scale: f64) {
        let (family, size) = split_font(font);
        self.state.font_family.replace(family);
        self.state.font_size.set(size);
        self.state.font_scale.set(scale);

        let ctx = self.area.pango_context();
        let desc = self.current_font_desc();
        ctx.set_font_description(Some(&desc));
        let (cw, ch, gh) = measure_cell(&ctx, &desc, self.state.line_height.get());
        self.state.cell_w.set(cw);
        self.state.cell_h.set(ch);
        self.state.glyph_h.set(gh);
        let w = self.area.width();
        let h = self.area.height();
        if w > 40 && h > 24 {
            self.state.resize_terminal(w, h);
        }
        self.area.queue_draw();
    }

    pub fn copy_text(&self) {
        if let Some(text) = self.state.selected_text() {
            *self.state.clipboard_cache.borrow_mut() = text.clone();
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&text);
            }
        }
    }

    /// Feed raw input string directly to the shell.
    pub fn send_input(&self, text: &str) {
        self.state.write(text.as_bytes().to_vec());
    }

    pub fn paste_text(&self) {
        if let Some(display) = gdk::Display::default() {
            let writer = self.state.clone();
            display
                .clipboard()
                .read_text_async(None::<&gio::Cancellable>, move |result| {
                    if let Ok(Some(text)) = result {
                        *writer.clipboard_cache.borrow_mut() = text.to_string();
                        writer.paste(&text);
                    }
                });
        }
    }

    pub fn select_all(&self) {
        {
            let mut term = self.state.term.lock_unfair();
            let start = Point::new(term.topmost_line(), Column(0));
            let end = Point::new(term.bottommost_line(), term.last_column());
            let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
            sel.update(end, Side::Right);
            term.selection = Some(sel);
        }
        self.area.queue_draw();
    }

    pub fn clear(&self) {
        self.state.term.lock_unfair().selection = None;
        self.state.write(b"\x0c".to_vec());
        self.area.queue_draw();
    }

    pub fn read_tail(&self, max_lines: usize) -> String {
        self.state.read_lines_inner(max_lines, true).unwrap_or_default()
    }

    pub fn shutdown(&self) {
        if let Some(channel) = self.state.channel.take() {
            let _ = channel.send(Msg::Shutdown);
        }
    }

    #[allow(dead_code)]
    pub fn scroll(&self, lines: i32) {
        self.state.term.lock().scroll_display(Scroll::Delta(-lines));
        self.state.sync_scrollbar();
        self.area.queue_draw();
    }

    fn current_font_desc(&self) -> pango::FontDescription {
        let family = self.state.font_family.borrow().clone();
        let size = self.state.font_size.get() * self.state.font_scale.get();
        pango::FontDescription::from_string(&format!("{family} {size:.2}"))
    }
}

pub fn pretty_path(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    let home = choab_core::config::home_dir().to_string_lossy().to_string();
    if !home.is_empty() && home != "/" && s.starts_with(&home) {
        format!("~{}", &s[home.len()..])
    } else {
        s
    }
}

fn paint_placeholder(state: &Rc<TermState>, msg: &str) {
    let mut term = state.term.lock_unfair();
    let cols = term.columns();
    for (index, line) in msg.lines().enumerate() {
        for (col, ch) in line
            .chars()
            .chain(std::iter::repeat(' '))
            .take(cols)
            .enumerate()
        {
            term.grid_mut()[Point::new(Line(index as i32), Column(col))].c = ch;
        }
    }
}

fn split_font(font: &str) -> (String, f64) {
    match font.rsplit_once(' ') {
        Some((family, size)) => match size.parse::<f64>() {
            Ok(size) => (family.to_string(), size),
            Err(_) => (font.to_string(), 11.0),
        },
        None => (font.to_string(), 11.0),
    }
}

/// Exact subpixel cell advance (`cw`), line height (`ch`), and raw glyph height (`gh`).
fn measure_cell(
    ctx: &pango::Context,
    desc: &pango::FontDescription,
    line_height: f64,
) -> (f64, f64, f64) {
    let layout = pango::Layout::new(ctx);
    layout.set_font_description(Some(desc));
    layout.set_text("MMMMMMMMMM");
    let (w10, _) = layout.size();
    let cw = ((w10 as f64) / (10.0 * pango::SCALE as f64)).max(4.0);
    let metrics = ctx.metrics(Some(desc), None);
    let gh = ((metrics.ascent() + metrics.descent()) as f64 / pango::SCALE as f64).max(8.0);
    let ch = (gh * line_height.clamp(0.9, 1.6)).ceil().max(8.0);
    (cw, ch, gh)
}

// ---------------------------------------------------------------- rendering

fn resolve_color(color: Color, palette: &Palette, dim: bool) -> gdk::RGBA {
    let mut out = match color {
        Color::Named(nc) => match nc {
            NamedColor::Foreground | NamedColor::DimForeground => palette.fg,
            NamedColor::Background => palette.bg,
            NamedColor::Black => palette.colors[0],
            NamedColor::Red => palette.colors[1],
            NamedColor::Green => palette.colors[2],
            NamedColor::Yellow => palette.colors[3],
            NamedColor::Blue => palette.colors[4],
            NamedColor::Magenta => palette.colors[5],
            NamedColor::Cyan => palette.colors[6],
            NamedColor::White => palette.colors[7],
            NamedColor::BrightBlack => palette.colors[8],
            NamedColor::BrightRed => palette.colors[9],
            NamedColor::BrightGreen => palette.colors[10],
            NamedColor::BrightYellow => palette.colors[11],
            NamedColor::BrightBlue => palette.colors[12],
            NamedColor::BrightMagenta => palette.colors[13],
            NamedColor::BrightCyan => palette.colors[14],
            NamedColor::BrightWhite => palette.colors[15],
            nc => {
                let index = ((nc as usize) - (NamedColor::DimBlack as usize)) % 16;
                palette.colors[index]
            }
        },
        Color::Spec(rgb) => rgba_from_rgb(rgb),
        Color::Indexed(i) => {
            let idx = i as usize;
            if idx < 16 {
                palette.colors[idx]
            } else if idx < 232 {
                // 6x6x6 colour cube
                let c = idx - 16;
                let r = (c / 36) as u8;
                let g = ((c / 6) % 6) as u8;
                let b = (c % 6) as u8;
                let conv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                rgba_from_rgb(Rgb {
                    r: conv(r),
                    g: conv(g),
                    b: conv(b),
                })
            } else {
                // 24-step grayscale ramp
                let v = 8 + ((idx - 232) as u8) * 10;
                rgba_from_rgb(Rgb { r: v, g: v, b: v })
            }
        }
    };
    if dim {
        out.set_alpha(out.alpha() * 0.7);
    }
    out
}

fn rgba_from_rgb(rgb: Rgb) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(rgb.r) / 255.0,
        f32::from(rgb.g) / 255.0,
        f32::from(rgb.b) / 255.0,
        1.0,
    )
}

struct Run {
    text: String,
    cols: usize,
    start_col: usize,
    line: usize,
    fg: gdk::RGBA,
    bg: gdk::RGBA,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    ascii_only: bool,
}

fn render(
    state: &Rc<TermState>,
    area: &TerminalArea,
    snapshot: &gtk::Snapshot,
    width: i32,
    height: i32,
) {
    let palette = state.palette.borrow().clone();
    let cw = state.cell_w.get().max(2.0);
    let ch = state.cell_h.get().max(4.0);
    let gh = state.glyph_h.get().max(4.0);
    let y_pad = ((ch - gh) * 0.5).max(0.0) as f32;

    let term = state.term.lock_unfair();
    let content = term.renderable_content();
    let display_offset_u = content.display_offset;
    let display_offset = display_offset_u as i32;
    let (total_cols, total_rows) = state.last_size.get();

    // background
    snapshot.append_color(
        &palette.bg,
        &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
    );

    let ctx = area.pango_context();
    let family = state.font_family.borrow().clone();
    let size = (state.font_size.get() * state.font_scale.get()).max(1.0);
    let font_desc = pango::FontDescription::from_string(&format!("{family} {size:.2}"));

    let selection = content.selection;

    let cursor = content.cursor;
    let cursor_vline = cursor.point.line.0 + display_offset;
    let cursor_col = cursor.point.column.0.max(0) as usize;
    let mut cursor_char: char = ' ';

    let mut runs: Vec<Run> = Vec::new();
    let mut wide_pending = false;

    for item in content.display_iter {
        let cell = item.cell;
        let vline = item.point.line.0 + display_offset;
        if vline < 0 || vline >= total_rows as i32 {
            continue;
        }
        let line = vline as usize;
        let col = item.point.column.0.max(0) as usize;

        if vline == cursor_vline && col == cursor_col {
            cursor_char = if cell.c == '\0' { ' ' } else { cell.c };
        }

        if wide_pending {
            wide_pending = false;
            continue;
        }
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
            || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let ch_char = if cell.c == '\0' { ' ' } else { cell.c };
        let is_ascii = ch_char.is_ascii();

        let inverse = cell.flags.contains(Flags::INVERSE);
        let mut fg = resolve_color(cell.fg, &palette, cell.flags.contains(Flags::DIM));
        let mut bg = resolve_color(cell.bg, &palette, false);
        if inverse {
            std::mem::swap(&mut fg, &mut bg);
        }

        let bold = cell.flags.contains(Flags::BOLD);
        let italic = cell.flags.contains(Flags::ITALIC);
        let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
        let strike = cell.flags.contains(Flags::STRIKEOUT);

        let continues = is_ascii
            && runs.last().is_some_and(|r: &Run| {
                r.ascii_only
                    && r.line == line
                    && r.start_col + r.cols == col
                    && r.fg == fg
                    && r.bg == bg
                    && r.bold == bold
                    && r.italic == italic
                    && r.underline == underline
                    && r.strike == strike
            });

        if !continues {
            runs.push(Run {
                text: String::new(),
                cols: 0,
                start_col: col,
                line,
                fg,
                bg,
                bold,
                italic,
                underline,
                strike,
                ascii_only: is_ascii,
            });
        }

        if let Some(run) = runs.last_mut() {
            run.text.push(ch_char);
            run.cols += if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
        }
        if cell.flags.contains(Flags::WIDE_CHAR) {
            wide_pending = true;
        }
    }

    // Pre-draw subtle historical workflow checkpoint row tints BEFORE text & cursor
    // so checkpoint markers NEVER obscure terminal text or the cursor!
    let in_alt_screen = term.mode().contains(TermMode::ALT_SCREEN) && display_offset == 0;
    let history_size = term.grid().history_size() as i32;
    let top_abs = history_size - display_offset;
    let active_step = state.active_sync_step.borrow().clone();
    let markers_snapshot = state.markers.borrow().clone();
    let show_inline = state.show_inline_checkpoints.get();

    if !in_alt_screen && !markers_snapshot.is_empty() {
        for m in &markers_snapshot {
            let vline = m.abs_line - top_abs;
            // Never paint on the cursor line or active bottom prompt line when live
            if vline == cursor_vline || (display_offset == 0 && vline >= cursor_vline - 1) {
                continue;
            }
            if vline >= 0 && (vline as usize) < total_rows {
                let y = (vline as f64 * ch) as f32;
                let is_synced = active_step
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&m.step_id));
                let color_hex = m.kind.color_hex();
                // Left margin 2.5px tick (never touches text or cursor)
                snapshot.append_color(
                    &rgba_alpha(color_hex, if is_synced { 0.90 } else { 0.55 }),
                    &graphene::Rect::new(0.0, y + 2.0, 2.5, (ch as f32 - 4.0).max(4.0)),
                );
                // Only draw row background tint when actively synced in scrollback or explicitly enabled
                if (is_synced && display_offset > 0) || show_inline {
                    let band_alpha = if is_synced { 0.14 } else { 0.07 };
                    snapshot.append_color(
                        &rgba_alpha(color_hex, band_alpha),
                        &graphene::Rect::new(0.0, y, width as f32, ch as f32),
                    );
                    snapshot.append_color(
                        &rgba_alpha(color_hex, if is_synced { 0.55 } else { 0.25 }),
                        &graphene::Rect::new(0.0, y, width as f32, 1.0),
                    );
                }
            }
        }
    }

    // draw the runs
    for run in &runs {
        let x = (run.start_col as f64 * cw) as f32;
        let y = (run.line as f64 * ch) as f32;
        let w = ((run.cols as f64 * cw) as f32).max(1.0);

        if run.bg != palette.bg {
            snapshot.append_color(&run.bg, &graphene::Rect::new(x, y, w, ch as f32));
        }
        if run.text.chars().all(|c| c == ' ') && !run.underline && !run.strike {
            continue;
        }

        let attrs = pango::AttrList::new();
        if run.bold {
            attrs.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
        }
        if run.italic {
            attrs.insert(pango::AttrInt::new_style(pango::Style::Italic));
        }
        if run.underline {
            attrs.insert(pango::AttrInt::new_underline(pango::Underline::Single));
        }
        if run.strike {
            attrs.insert(pango::AttrInt::new_strikethrough(true));
        }

        let layout = pango::Layout::new(&ctx);
        layout.set_font_description(Some(&font_desc));
        layout.set_text(&run.text);
        layout.set_attributes(Some(&attrs));

        snapshot.save();
        snapshot.translate(&graphene::Point::new(x, y + y_pad));
        snapshot.append_layout(&layout, &run.fg);
        snapshot.restore();
    }

    // draw selection overlay (anchored to grid lines so it moves with scrollback)
    if let Some(sel) = selection {
        for (line, c0, c1) in visible_selection_spans(sel, display_offset_u, total_rows, total_cols)
        {
            let x = (c0 as f64 * cw) as f32;
            let y = (line as f64 * ch) as f32;
            let w = (((c1 - c0 + 1) as f64 * cw) as f32).max(1.0);
            snapshot.append_color(
                &palette.selection_bg,
                &graphene::Rect::new(x, y, w, ch as f32),
            );
        }
    }

    // draw cursor
    if cursor.shape != CursorShape::Hidden
        && state.cursor_visible.get()
        && cursor_vline >= 0
        && (cursor_vline as usize) < total_rows
    {
        let shape = if cursor.shape == CursorShape::Block {
            state.cursor_shape.get()
        } else {
            cursor.shape
        };
        let px = (cursor_col as f64 * cw) as f32;
        let py = (cursor_vline as f64 * ch) as f32;
        let cw_f = cw as f32;
        let ch_f = ch as f32;
        let focused = area.has_focus();

        match shape {
            CursorShape::Underline => {
                let rect = graphene::Rect::new(px, py + ch_f - 2.0, cw_f, 2.0);
                snapshot.append_color(&palette.cursor, &rect);
            }
            CursorShape::Beam => {
                let rect = graphene::Rect::new(px, py, 2.0, ch_f);
                snapshot.append_color(&palette.cursor, &rect);
            }
            _ => {
                if focused {
                    let rect = graphene::Rect::new(px, py, cw_f, ch_f);
                    snapshot.append_color(&palette.cursor, &rect);
                    if cursor_char != ' ' {
                        let layout = pango::Layout::new(&ctx);
                        layout.set_font_description(Some(&font_desc));
                        let mut buf = [0u8; 4];
                        layout.set_text(cursor_char.encode_utf8(&mut buf));
                        snapshot.save();
                        snapshot.translate(&graphene::Point::new(px, py + y_pad));
                        snapshot.append_layout(&layout, &palette.bg);
                        snapshot.restore();
                    }
                } else {
                    // Unfocused pane: draw a crisp 1.5px hollow cursor outline
                    let t = 1.5_f32;
                    snapshot.append_color(
                        &palette.cursor,
                        &graphene::Rect::new(px, py, cw_f, t),
                    );
                    snapshot.append_color(
                        &palette.cursor,
                        &graphene::Rect::new(px, py + ch_f - t, cw_f, t),
                    );
                    snapshot.append_color(
                        &palette.cursor,
                        &graphene::Rect::new(px, py, t, ch_f),
                    );
                    snapshot.append_color(
                        &palette.cursor,
                        &graphene::Rect::new(px + cw_f - t, py, t, ch_f),
                    );
                }
            }
        }
    }

    // Draw right-edge workflow marker ticks ONLY when markers actually exist and not in alt-screen,
    // and never draw over the cursor line!
    if !in_alt_screen && !markers_snapshot.is_empty() {
        // Right-edge step chip only when scrolled back in history (display_offset > 0)
        // and never on the cursor line
        if display_offset > 0 || show_inline {
            for m in &markers_snapshot {
                let vline = m.abs_line - top_abs;
                if vline == cursor_vline || (display_offset == 0 && vline >= cursor_vline - 1) {
                    continue;
                }
                if vline >= 0 && (vline as usize) < total_rows {
                    let y = (vline as f64 * ch) as f32;
                    let color_hex = m.kind.color_hex();
                    let tag_str = format!(" {}·{} ", m.step_id, m.kind.tag());
                    let tag_layout = pango::Layout::new(&ctx);
                    tag_layout.set_font_description(Some(&font_desc));
                    tag_layout.set_text(&tag_str);
                    let (tw, _th) = tag_layout.size();
                    let pw = (tw as f32 / pango::SCALE as f32) + 2.0;
                    let px = (width as f32 - pw - 8.0).max(4.0);
                    let chip_h = (ch as f32 - 2.0).max(8.0);
                    snapshot.append_color(
                        &rgba_alpha(color_hex, 0.18),
                        &graphene::Rect::new(px, y + 1.0, pw, chip_h),
                    );
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(px + 1.0, y + y_pad));
                    snapshot.append_layout(&tag_layout, &rgba(color_hex));
                    snapshot.restore();
                }
            }
        }

        let total_scrollable = (history_size + total_rows as i32).max(1) as f32;
        let track_w = 3.5_f32;
        let track_x = (width as f32 - track_w - 1.0).max(0.0);
        let h_f = height as f32;
        for m in &markers_snapshot {
            let my = (((m.abs_line.max(0) as f32) / total_scrollable) * (h_f - 6.0))
                .clamp(2.0, h_f - 6.0);
            snapshot.append_color(
                &rgba(m.kind.color_hex()),
                &graphene::Rect::new(track_x, my, track_w, 4.0),
            );
        }
    }

    // draw scrollback offset indicator badge when scrolled up in history (never covering cursor)
    if display_offset > 0 {
        let badge_text = match active_step.as_deref() {
            Some(step) => format!(" {step} · ↑ {display_offset} "),
            None => format!(" ↑ {display_offset} "),
        };
        let layout = pango::Layout::new(&ctx);
        layout.set_font_description(Some(&font_desc));
        layout.set_text(&badge_text);
        let (lw, lh) = layout.size();
        let bw = (lw as f32 / pango::SCALE as f32) + 8.0;
        let bh = (lh as f32 / pango::SCALE as f32) + 4.0;
        let bx = (width as f32 - bw - 10.0).max(4.0);
        let by = if cursor_vline <= 1 {
            (height as f32 - bh - 6.0).max(6.0)
        } else {
            6.0_f32
        };
        let mut badge_bg = palette.cursor;
        badge_bg.set_alpha(0.85);
        snapshot.append_color(&badge_bg, &graphene::Rect::new(bx, by, bw, bh));
        snapshot.save();
        snapshot.translate(&graphene::Point::new(bx + 4.0, by + 2.0));
        snapshot.append_layout(&layout, &palette.bg);
        snapshot.restore();
    }

    // Draw live Tmux-style edge drop-zone preview overlay during drag & drop
    if let Some(edge) = state.hover_drop_edge.get() {
        let wf = width as f32;
        let hf = height as f32;
        let (rx, ry, rw, rh, label_text) = match edge {
            DropEdge::OuterLeft => (0.0, 0.0, wf * 0.25, hf, " ⬅ Dock Full Left "),
            DropEdge::Left => (0.0, 0.0, wf * 0.50, hf, " ⬅ Split Left (Horizontal) "),
            DropEdge::OuterRight => (wf * 0.75, 0.0, wf * 0.25, hf, " ➡ Dock Full Right "),
            DropEdge::Right => (wf * 0.50, 0.0, wf * 0.50, hf, " ➡ Split Right (Horizontal) "),
            DropEdge::OuterTop => (0.0, 0.0, wf, hf * 0.25, " ⬆ Dock Full Top "),
            DropEdge::Top => (0.0, 0.0, wf, hf * 0.50, " ⬆ Split Top (Vertical) "),
            DropEdge::OuterBottom => (0.0, hf * 0.75, wf, hf * 0.25, " ⬇ Dock Full Bottom "),
            DropEdge::Bottom => (0.0, hf * 0.50, wf, hf * 0.50, " ⬇ Split Bottom (Vertical) "),
            DropEdge::Center => (
                wf * 0.18,
                hf * 0.18,
                wf * 0.64,
                hf * 0.64,
                " ⇄ Swap Panes ",
            ),
        };
        let mut fill = palette.cursor;
        fill.set_alpha(0.22);
        snapshot.append_color(&fill, &graphene::Rect::new(rx, ry, rw, rh));

        let mut border = palette.cursor;
        border.set_alpha(0.92);
        let b = 2.5_f32;
        snapshot.append_color(&border, &graphene::Rect::new(rx, ry, rw, b));
        snapshot.append_color(&border, &graphene::Rect::new(rx, (ry + rh - b).max(0.0), rw, b));
        snapshot.append_color(&border, &graphene::Rect::new(rx, ry, b, rh));
        snapshot.append_color(&border, &graphene::Rect::new((rx + rw - b).max(0.0), ry, b, rh));

        let layout = pango::Layout::new(&ctx);
        layout.set_font_description(Some(&font_desc));
        layout.set_text(label_text);
        let (lw, lh) = layout.size();
        let bw = (lw as f32 / pango::SCALE as f32) + 12.0;
        let bh = (lh as f32 / pango::SCALE as f32) + 6.0;
        let bx = (rx + (rw - bw) * 0.5).max(4.0);
        let by = (ry + (rh - bh) * 0.5).max(4.0);
        snapshot.append_color(&border, &graphene::Rect::new(bx, by, bw, bh));
        snapshot.save();
        snapshot.translate(&graphene::Point::new(bx + 6.0, by + 3.0));
        snapshot.append_layout(&layout, &palette.bg);
        snapshot.restore();
    }
}

// ---------------------------------------------------------------- input & menu

fn install_input_handlers(widget: &Rc<TerminalWidget>, on_zoom: Rc<dyn Fn(i32)>) {
    use gdk::ModifierType as M;

    let area = &widget.area;
    let state = &widget.state;

    // focus notification
    let focus_ctrl = gtk::EventControllerFocus::new();
    {
        let state = state.clone();
        let weak_area = area.downgrade();
        focus_ctrl.connect_enter(move |_| {
            state.cursor_visible.set(true);
            if let Some(a) = weak_area.upgrade() {
                a.queue_draw();
            }
            let cb = state.on_focus.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        });
    }
    {
        let weak_area = area.downgrade();
        focus_ctrl.connect_leave(move |_| {
            if let Some(a) = weak_area.upgrade() {
                a.queue_draw();
            }
        });
    }
    area.add_controller(focus_ctrl);

    let controller = gtk::EventControllerKey::new();
    {
        let weak_widget = Rc::downgrade(widget);
        let state = state.clone();
        let on_zoom = on_zoom.clone();
        controller.connect_key_pressed(
            move |_ctrl, keyval, _keycode, modifiers: gdk::ModifierType| -> glib::Propagation {
                let ctrl = modifiers.contains(M::CONTROL_MASK);
                let shift = modifiers.contains(M::SHIFT_MASK);
                let alt = modifiers.contains(M::ALT_MASK);
                let name = keyval.name().unwrap_or_default();

                // zoom (Ctrl +, Ctrl -, Ctrl 0)
                if ctrl && !shift {
                    match name.as_str() {
                        "plus" | "equal" => {
                            on_zoom(1);
                            return glib::Propagation::Stop;
                        }
                        "minus" => {
                            on_zoom(-1);
                            return glib::Propagation::Stop;
                        }
                        "0" => {
                            on_zoom(0);
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }

                // copy (Ctrl+Shift+C) & paste (Ctrl+Shift+V)
                if ctrl && shift {
                    match name.as_str() {
                        "C" | "c" => {
                            if let Some(w) = weak_widget.upgrade() {
                                w.copy_text();
                            }
                            return glib::Propagation::Stop;
                        }
                        "V" | "v" => {
                            if let Some(w) = weak_widget.upgrade() {
                                w.paste_text();
                            }
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }

                // xterm conventions: Shift+Insert pastes, Ctrl+Insert copies
                if name == "Insert" && (shift || ctrl) {
                    if let Some(w) = weak_widget.upgrade() {
                        if shift {
                            w.paste_text();
                        } else {
                            w.copy_text();
                        }
                    }
                    return glib::Propagation::Stop;
                }

                // let window-level accelerators bubble up
                if (ctrl && shift)
                    || (ctrl && alt)
                    || (ctrl
                        && matches!(
                            name.as_str(),
                            "Page_Up" | "Page_Down" | "comma" | "question"
                        ))
                    || name == "F9"
                    || (alt && matches!(name.as_str(), "Up" | "Home"))
                {
                    return glib::Propagation::Proceed;
                }

                let (app_cursor, alt_screen) = state
                    .term
                    .try_lock_unfair()
                    .map(|t| {
                        let mode = *t.mode();
                        (
                            mode.contains(TermMode::APP_CURSOR),
                            mode.contains(TermMode::ALT_SCREEN),
                        )
                    })
                    .unwrap_or((false, false));

                let bytes: Option<Vec<u8>> = match name.as_str() {
                    "Return" | "KP_Enter" => Some(b"\r".to_vec()),
                    "BackSpace" => {
                        if ctrl {
                            Some(b"\x17".to_vec())
                        } else if alt {
                            Some(b"\x1b\x7f".to_vec())
                        } else {
                            Some(b"\x7f".to_vec())
                        }
                    }
                    "Tab" => Some(b"\t".to_vec()),
                    "ISO_Left_Tab" => Some(b"\x1b[Z".to_vec()),
                    "Escape" => Some(b"\x1b".to_vec()),
                    "Delete" => Some(b"\x1b[3~".to_vec()),
                    "Insert" => Some(b"\x1b[2~".to_vec()),
                    // Ctrl+Home / Ctrl+End: fullscreen TUIs (pi) bind these to
                    // "scroll viewport to top/bottom" and only accept xterm's
                    // legacy encodings; elsewhere send the standard CSI form.
                    "Home" => Some(if ctrl {
                        if alt_screen {
                            b"\x1b[7^".to_vec()
                        } else {
                            b"\x1b[1;5H".to_vec()
                        }
                    } else if alt {
                        b"\x1b[1;3H".to_vec()
                    } else if app_cursor {
                        b"\x1bOH".to_vec()
                    } else {
                        b"\x1b[H".to_vec()
                    }),
                    "End" => Some(if ctrl {
                        if alt_screen {
                            b"\x1b[8^".to_vec()
                        } else {
                            b"\x1b[1;5F".to_vec()
                        }
                    } else if alt {
                        b"\x1b[1;3F".to_vec()
                    } else if app_cursor {
                        b"\x1bOF".to_vec()
                    } else {
                        b"\x1b[F".to_vec()
                    }),
                    "Page_Up" => {
                        // Shift+PageUp walks the local scrollback, but a fullscreen
                        // TUI has none: hand the page key to the app so pi/less
                        // scroll their own transcript.
                        if shift && !alt_screen {
                            state.term.lock().scroll_display(Scroll::PageUp);
                            if let Some(w) = weak_widget.upgrade() {
                                w.area.queue_draw();
                            }
                            state.emit_user_scroll();
                            return glib::Propagation::Stop;
                        }
                        Some(b"\x1b[5~".to_vec())
                    }
                    "Page_Down" => {
                        if shift && !alt_screen {
                            state.term.lock().scroll_display(Scroll::PageDown);
                            if let Some(w) = weak_widget.upgrade() {
                                w.area.queue_draw();
                            }
                            state.emit_user_scroll();
                            return glib::Propagation::Stop;
                        }
                        Some(b"\x1b[6~".to_vec())
                    }
                    "Left" => Some(if ctrl {
                        b"\x1b[1;5D".to_vec()
                    } else if alt {
                        b"\x1b[1;3D".to_vec()
                    } else if app_cursor {
                        b"\x1bOD".to_vec()
                    } else {
                        b"\x1b[D".to_vec()
                    }),
                    "Right" => Some(if ctrl {
                        b"\x1b[1;5C".to_vec()
                    } else if alt {
                        b"\x1b[1;3C".to_vec()
                    } else if app_cursor {
                        b"\x1bOC".to_vec()
                    } else {
                        b"\x1b[C".to_vec()
                    }),
                    "Up" => {
                        if shift {
                            state.term.lock_unfair().scroll_display(Scroll::Delta(3));
                            if let Some(w) = weak_widget.upgrade() {
                                w.area.queue_draw();
                            }
                            state.emit_user_scroll();
                            return glib::Propagation::Stop;
                        }
                        Some(if ctrl && alt_screen {
                            // pi: legacy ctrl+up = previous semantic prompt
                            b"\x1bOa".to_vec()
                        } else if ctrl {
                            b"\x1b[1;5A".to_vec()
                        } else if app_cursor {
                            b"\x1bOA".to_vec()
                        } else {
                            b"\x1b[A".to_vec()
                        })
                    }
                    "Down" => {
                        if shift {
                            state.term.lock_unfair().scroll_display(Scroll::Delta(-3));
                            if let Some(w) = weak_widget.upgrade() {
                                w.area.queue_draw();
                            }
                            state.emit_user_scroll();
                            return glib::Propagation::Stop;
                        }
                        Some(if ctrl && alt_screen {
                            // pi: legacy ctrl+down = next semantic prompt
                            b"\x1bOb".to_vec()
                        } else if ctrl {
                            b"\x1b[1;5B".to_vec()
                        } else if app_cursor {
                            b"\x1bOB".to_vec()
                        } else {
                            b"\x1b[B".to_vec()
                        })
                    }
                    "F1" => Some(b"\x1bOP".to_vec()),
                    "F2" => Some(b"\x1bOQ".to_vec()),
                    "F3" => Some(b"\x1bOR".to_vec()),
                    "F4" => Some(b"\x1bOS".to_vec()),
                    "F5" => Some(b"\x1b[15~".to_vec()),
                    "F6" => Some(b"\x1b[17~".to_vec()),
                    "F7" => Some(b"\x1b[18~".to_vec()),
                    "F8" => Some(b"\x1b[19~".to_vec()),
                    "F9" => Some(b"\x1b[20~".to_vec()),
                    "F10" => Some(b"\x1b[21~".to_vec()),
                    "F11" => Some(b"\x1b[23~".to_vec()),
                    "F12" => Some(b"\x1b[24~".to_vec()),
                    _ => {
                        if ctrl {
                            keyval.to_unicode().and_then(|ch| {
                                let lower = ch.to_ascii_lowercase();
                                if lower.is_ascii_lowercase() {
                                    Some(vec![lower as u8 - b'a' + 1])
                                } else {
                                    match ch {
                                        ' ' | '@' => Some(vec![0]),
                                        '[' => Some(vec![0x1b]),
                                        '\\' => Some(vec![0x1c]),
                                        ']' => Some(vec![0x1d]),
                                        '^' => Some(vec![0x1e]),
                                        '_' | '/' => Some(vec![0x1f]),
                                        _ => None,
                                    }
                                }
                            })
                        } else {
                            keyval.to_unicode().map(|ch| {
                                let mut bytes = Vec::new();
                                if alt {
                                    bytes.push(0x1b);
                                }
                                let mut buf = [0u8; 4];
                                bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                                bytes
                            })
                        }
                    }
                };

                if let Some(mut bytes) = bytes {
                    {
                        let mut term = state.term.lock_unfair();
                        term.selection = None;
                        term.scroll_display(Scroll::Bottom);
                    }
                    state.sync_scrollbar();
                    if alt && bytes.first() != Some(&0x1b) {
                        bytes.insert(0, 0x1b);
                    }
                    state.write(bytes);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            },
        );
    }
    area.add_controller(controller);

    // Smooth touchpad & mouse wheel scrolling (supports scrollback + TUI alt-screen + outer sub-agents scroller)
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let state = state.clone();
        let weak_area = area.downgrade();
        scroll.connect_scroll(move |ctrl, _dx, dy| -> glib::Propagation {
            let Some(area) = weak_area.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let mods = ctrl.current_event_state();
            let alt_or_ctrl = mods
                .intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::CONTROL_MASK);

            // If inside the scrollable sub-agents panel and user holds Alt/Ctrl, or
            // the sub-agent pane is not focused, let the outer sub-agents panel scroll!
            if state.is_subagent.get() && (alt_or_ctrl || !area.has_focus()) {
                return glib::Propagation::Proceed;
            }

            // Accumulate fractional touchpad deltas so smooth scrolling never rounds to 0
            let acc = state.scroll_acc.get() + dy * 3.0;
            let lines = acc.trunc() as i32;
            state.scroll_acc.set(acc - (lines as f64));
            if lines == 0 {
                return glib::Propagation::Stop;
            }

            let (mode, hist, before_offset) = {
                let term = state.term.lock_unfair();
                (
                    *term.mode(),
                    term.grid().history_size() as i32,
                    term.grid().display_offset() as i32,
                )
            };

            // If a TUI app (like pi, less, vim, htop) is in alternate screen with 0 scrollback
            if mode.contains(TermMode::ALT_SCREEN) && hist == 0 {
                if mode.intersects(TermMode::MOUSE_MODE) {
                    // SGR mouse wheel (64 = up, 65 = down) at the hovered cell
                    let code = if lines < 0 { 64 } else { 65 };
                    let count = lines.unsigned_abs().min(6);
                    let (row, col) = state.pointer_cell.get();
                    let (cols, rows) = state.last_size.get();
                    let mx = col.saturating_add(1).min(cols.max(1));
                    let my = row.saturating_add(1).min(rows.max(1));
                    let mut seq = Vec::new();
                    for _ in 0..count {
                        seq.extend_from_slice(format!("\x1b[<{code};{mx};{my}M").as_bytes());
                    }
                    state.write(seq);
                } else {
                    // Alternate screen without mouse reporting: send Up/Down arrow keys
                    let key = if lines < 0 {
                        if mode.contains(TermMode::APP_CURSOR) {
                            &b"\x1bOA"[..]
                        } else {
                            &b"\x1b[A"[..]
                        }
                    } else if mode.contains(TermMode::APP_CURSOR) {
                        &b"\x1bOB"[..]
                    } else {
                        &b"\x1b[B"[..]
                    };
                    let count = lines.unsigned_abs().min(6);
                    let mut seq = Vec::new();
                    for _ in 0..count {
                        seq.extend_from_slice(key);
                    }
                    state.write(seq);
                }
                return glib::Propagation::Stop;
            }

            // Normal scrollback buffer
            if hist <= 0 {
                return if state.is_subagent.get() {
                    glib::Propagation::Proceed
                } else {
                    glib::Propagation::Stop
                };
            }

            let after_offset = {
                let mut term = state.term.lock_unfair();
                term.scroll_display(Scroll::Delta(-lines));
                term.grid().display_offset() as i32
            };

            if after_offset != before_offset {
                if state.dragging_selection.get() {
                    state.drag_moved.set(true);
                    let (px, py) = state.drag_last_pos.get();
                    state.update_selection_at_pixel(px, py);
                }
                area.queue_draw();
                state.emit_user_scroll();
                glib::Propagation::Stop
            } else if state.is_subagent.get() {
                // Reached top or bottom of this sub-agent's scrollback: let the
                // outer sub-agents panel continue scrolling!
                glib::Propagation::Proceed
            } else {
                glib::Propagation::Stop
            }
        });
    }
    area.add_controller(scroll);
}

/// Convert a GDK event position (relative to the toplevel window surface) into
/// coordinates of the given widget.
///
/// `gdk::Event::position()` is surface-relative, while gestures report widget
/// coordinates. Two offsets stand between the two: a GTK4 toplevel paints its
/// client-side shadow inside the surface, so the root widget is inset from the
/// surface origin (`GtkNative::surface_transform`), and the widget itself sits
/// somewhere inside that root. Subtracting only the widget bounds leaves the
/// surface inset in play, which pushes every forwarded click down and right by
/// up to one text row — the "selection lands on the row below the pointer" bug.
fn event_point_in_widget<W: IsA<gtk::Widget>>(widget: &W, x: f64, y: f64) -> (f64, f64) {
    let this = widget.upcast_ref::<gtk::Widget>();
    let Some(root) = this.root() else {
        return (x, y);
    };
    // Surface -> root widget: undo the client-side shadow/decoration inset.
    let inset = match this.native() {
        Some(native) => native.surface_transform(),
        None => (0.0, 0.0),
    };
    let point = graphene::Point::new((x - inset.0) as f32, (y - inset.1) as f32);
    // Root widget -> this widget: let GTK resolve the widget's nesting itself.
    match root.compute_point(this, &point) {
        Some(p) => (p.x() as f64, p.y() as f64),
        None => (x - inset.0, y - inset.1),
    }
}

/// Pointer-to-cell diagnostics, off unless `CHOAB_DEBUG_POINTER` is set.
///
/// `CHOAB_DEBUG_POINTER=1` writes to stderr; any other value is treated as a
/// file path to append to, which is the easy way to capture a drag from a
/// desktop-launched window (`CHOAB_DEBUG_POINTER=/tmp/choab-pointer.log`).
fn pointer_debug(line: &str) {
    let Some(target) = std::env::var_os("CHOAB_DEBUG_POINTER") else {
        return;
    };
    let target = target.to_string_lossy().into_owned();
    if target.is_empty() || target == "1" {
        eprintln!("DBG {line}");
        return;
    }
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn install_selection_and_menu(widget: &Rc<TerminalWidget>) {
    let area = &widget.area;
    let state = &widget.state;

    // Pointer events go to applications that enabled mouse tracking (pi, vim, htop,
    // less, …). That is what makes in-app buttons work — e.g. pi's per-block "copy"
    // label. Holding Shift keeps the local GTK selection, like xterm / GNOME Terminal.
    {
        let state = state.clone();
        let weak_area = area.downgrade();
        let legacy = gtk::EventControllerLegacy::new();
        legacy.connect_event(move |ctrl, event| {
            let Some(area) = weak_area.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match event.event_type() {
                gdk::EventType::ButtonPress => {
                    let Some(button) = event.downcast_ref::<gdk::ButtonEvent>() else {
                        return glib::Propagation::Proceed;
                    };
                    if button.button() != 1 {
                        return glib::Propagation::Proceed;
                    }
                    let mods = ctrl.current_event_state();
                    let Some(mode) = state.mouse_mode() else {
                        return glib::Propagation::Proceed;
                    };
                    if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                        return glib::Propagation::Proceed;
                    }
                    area.grab_focus();
                    let (sx, sy) = button.position().unwrap_or((0.0, 0.0));
                    let (x, y) = event_point_in_widget(&area, sx, sy);
                    if std::env::var_os("CHOAB_DEBUG_POINTER").is_some() {
                        let bounds = area
                            .root()
                            .and_then(|r| area.compute_bounds(&r))
                            .map(|b| (b.x(), b.y()));
                        pointer_debug(&format!(
                            "legacy_press surface=({sx:.2},{sy:.2}) local=({x:.2},{y:.2}) bounds={bounds:?} ch={:.3} cell={:?}",
                            state.cell_h.get(),
                            state.pixel_to_cell(x, y),
                        ));
                    }
                    let cell = state.pixel_to_cell(x, y);
                    state.pointer_cell.set(cell);
                    state.mouse_down.set(true);
                    state.write_mouse(mode, 0, mods, cell, false);
                }
                gdk::EventType::ButtonRelease => {
                    let Some(button) = event.downcast_ref::<gdk::ButtonEvent>() else {
                        return glib::Propagation::Proceed;
                    };
                    if button.button() != 1 || !state.mouse_down.replace(false) {
                        return glib::Propagation::Proceed;
                    }
                    if let Some(mode) = state.mouse_mode() {
                        let (sx, sy) = button.position().unwrap_or((0.0, 0.0));
                        let (x, y) = event_point_in_widget(&area, sx, sy);
                        let mods = button.modifier_state();
                        state.write_mouse(mode, 0, mods, state.pixel_to_cell(x, y), true);
                    }
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        area.add_controller(legacy);
    }

    // Track the hovered cell (wheel coordinates) and forward drag motion to apps
    // that are doing their own selection.
    {
        let move_state = state.clone();
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(move |ctrl, x, y| {
            let cell = move_state.pixel_to_cell(x, y);
            let changed = cell != move_state.pointer_cell.get();
            if changed {
                move_state.pointer_cell.set(cell);
            }
            if !changed || !move_state.mouse_down.get() {
                return;
            }
            if let Some(mode) = move_state.mouse_mode() {
                let mods = ctrl.current_event_state();
                move_state.write_mouse(mode, 32, mods, cell, false);
            }
        });
        let leave_state = state.clone();
        motion.connect_leave(move |_ctrl| {
            if !leave_state.mouse_down.replace(false) {
                return;
            }
            if let Some(mode) = leave_state.mouse_mode() {
                let cell = leave_state.pointer_cell.get();
                leave_state.write_mouse(mode, 0, gdk::ModifierType::empty(), cell, true);
            }
        });
        area.add_controller(motion);
    }

    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let state = state.clone();
        let weak_area = area.downgrade();
        drag.connect_drag_begin(move |_g, x, y| {
            if std::env::var_os("CHOAB_DEBUG_POINTER").is_some() {
                if let Some(a) = weak_area.upgrade() {
                    let bounds = a
                        .root()
                        .and_then(|r| a.compute_bounds(&r))
                        .map(|b| (b.x(), b.y(), b.width(), b.height()));
                    pointer_debug(&format!(
                        "drag_begin x={x:.2} y={y:.2} area_w={} area_h={} bounds={bounds:?} cw={:.3} ch={:.3} size={:?} cell={:?}",
                        a.width(),
                        a.height(),
                        state.cell_w.get(),
                        state.cell_h.get(),
                        state.last_size.get(),
                        state.pixel_to_cell(x, y),
                    ));
                }
            }
            state.drag_origin.set((x, y));
            state.drag_last_pos.set((x, y));
            state.drag_moved.set(false);
            // The running app owns the mouse: leave selection to it.
            if state.mouse_down.get() {
                state.dragging_selection.set(false);
                return;
            }
            if let Some(a) = weak_area.upgrade() {
                a.grab_focus();
                // Clicking within the rightmost 8px scrubs the scrollback minimap track when markers exist
                if !state.markers.borrow().is_empty() && x >= (a.width() as f64 - 8.0).max(20.0) {
                    state.scrubbing_minimap.set(true);
                    state.dragging_selection.set(false);
                    state.scrub_to_y(y, a.height() as f64);
                } else {
                    state.scrubbing_minimap.set(false);
                    state.dragging_selection.set(true);
                    state.start_selection_at_pixel(x, y);
                }
                a.queue_draw();
            }
        });
    }
    {
        let state = state.clone();
        let weak_area = area.downgrade();
        drag.connect_drag_update(move |_g, dx, dy| {
            if state.mouse_down.get() {
                return;
            }
            let (ox, oy) = state.drag_origin.get();
            if state.scrubbing_minimap.get() {
                if let Some(a) = weak_area.upgrade() {
                    state.scrub_to_y(oy + dy, a.height() as f64);
                    a.queue_draw();
                }
                return;
            }
            let cur_x = ox + dx;
            let cur_y = oy + dy;
            state.drag_last_pos.set((cur_x, cur_y));
            if !state.drag_moved.get() {
                if dx.hypot(dy) < 3.0 {
                    return;
                }
                state.drag_moved.set(true);
            }
            state.update_selection_at_pixel(cur_x, cur_y);
            if std::env::var_os("CHOAB_DEBUG_POINTER").is_some() {
                let range = state.term.lock_unfair().renderable_content().selection;
                pointer_debug(&format!(
                    "drag_update dx={dx:.1} dy={dy:.1} cur=({cur_x:.1},{cur_y:.1}) cell={:?} range={:?}",
                    state.pixel_to_cell(cur_x, cur_y),
                    range.map(|r| (r.start.line.0, r.start.column.0, r.end.line.0, r.end.column.0)),
                ));
            }
            if let Some(a) = weak_area.upgrade() {
                a.queue_draw();
                let h = a.height() as f64;
                if (cur_y < 0.0 || cur_y >= h) && !state.drag_autoscroll_active.get() {
                    state.drag_autoscroll_active.set(true);
                    let st = state.clone();
                    let weak_a = a.downgrade();
                    glib::timeout_add_local(std::time::Duration::from_millis(45), move || {
                        let Some(a) = weak_a.upgrade() else {
                            st.drag_autoscroll_active.set(false);
                            return glib::ControlFlow::Break;
                        };
                        if !st.dragging_selection.get() {
                            st.drag_autoscroll_active.set(false);
                            return glib::ControlFlow::Break;
                        }
                        let (px, py) = st.drag_last_pos.get();
                        let h = a.height() as f64;
                        let ch = st.cell_h.get().max(1.0);
                        let delta = if py < 0.0 {
                            ((-py / ch).ceil() as i32).clamp(1, 5)
                        } else if py >= h {
                            -(((py - h) / ch).ceil() as i32).clamp(1, 5)
                        } else {
                            st.drag_autoscroll_active.set(false);
                            return glib::ControlFlow::Break;
                        };
                        let changed = {
                            let mut term = st.term.lock_unfair();
                            let before = term.grid().display_offset();
                            term.scroll_display(Scroll::Delta(delta));
                            term.grid().display_offset() != before
                        };
                        if changed {
                            st.update_selection_at_pixel(px, py);
                            st.emit_user_scroll();
                            a.queue_draw();
                        }
                        glib::ControlFlow::Continue
                    });
                }
            }
        });
    }
    {
        let state = state.clone();
        drag.connect_drag_end(move |_, _, _| {
            state.scrubbing_minimap.set(false);
            state.dragging_selection.set(false);
            if !state.drag_moved.get() {
                state.term.lock_unfair().selection = None;
            }
            state.drag_moved.set(false);
        });
    }
    area.add_controller(drag);

    let right = gtk::GestureClick::new();
    right.set_button(3);
    {
        let weak_widget = Rc::downgrade(widget);
        right.connect_pressed(move |_g, _n, x, y| {
            let Some(widget) = weak_widget.upgrade() else {
                return;
            };
            widget.area.grab_focus();
            show_context_menu(&widget, x, y);
        });
    }
    area.add_controller(right);
}

fn show_context_menu(widget: &Rc<TerminalWidget>, x: f64, y: f64) {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
    menu.add_css_class("menu");
    menu.add_css_class("grove-context-menu");
    menu.set_margin_top(6);
    menu.set_margin_bottom(6);
    menu.set_margin_start(6);
    menu.set_margin_end(6);

    let add_item = |label: &str, icon: &str, cb: Box<dyn Fn()>| {
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.set_halign(gtk::Align::Fill);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&gtk::Image::from_icon_name(icon));
        let lbl = gtk::Label::new(Some(label));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        row.append(&lbl);
        button.set_child(Some(&row));
        let pop = popover.clone();
        button.connect_clicked(move |_| {
            pop.popdown();
            cb();
        });
        menu.append(&button);
    };

    {
        let w = widget.clone();
        add_item("Copy", "edit-copy-symbolic", Box::new(move || w.copy_text()));
    }
    {
        let w = widget.clone();
        add_item("Paste", "edit-paste-symbolic", Box::new(move || w.paste_text()));
    }
    {
        let w = widget.clone();
        add_item(
            "Select All",
            "edit-select-all-symbolic",
            Box::new(move || w.select_all()),
        );
    }
    {
        let w = widget.clone();
        add_item("Clear", "user-trash-symbolic", Box::new(move || w.clear()));
    }

    let sep1 = gtk::Separator::new(gtk::Orientation::Horizontal);
    sep1.set_margin_top(4);
    sep1.set_margin_bottom(4);
    menu.append(&sep1);

    for (label, icon, action) in [
        (
            "Split Right (Horizontal — Ctrl+Shift+D)",
            "view-dual-symbolic",
            TermAction::SplitRight,
        ),
        (
            "Split Below (Vertical — Ctrl+Shift+E)",
            "view-paged-symbolic",
            TermAction::SplitDown,
        ),
        (
            "Move Pane to Another Tab…",
            "tab-new-symbolic",
            TermAction::MoveToTabChooser,
        ),
        (
            "Detach Pane to New Tab",
            "window-new-symbolic",
            TermAction::MoveToNewTab,
        ),
        (
            "Move Pane Up / Earlier",
            "go-up-symbolic",
            TermAction::MoveUp,
        ),
        (
            "Move Pane Down / Later",
            "go-down-symbolic",
            TermAction::MoveDown,
        ),
        (
            "Promote to Brain Panel",
            "go-first-symbolic",
            TermAction::PromoteToBrain,
        ),
        (
            "Stop Running Command (Ctrl+C)",
            "process-stop-symbolic",
            TermAction::StopProcess,
        ),
        (
            "Edit ID / Model / Theme…",
            "document-edit-symbolic",
            TermAction::EditMeta,
        ),
        ("Close Pane", "window-close-symbolic", TermAction::ClosePane),
    ] {
        let state = widget.state.clone();
        add_item(
            label,
            icon,
            Box::new(move || {
                let cb = state.on_action.borrow().clone();
                if let Some(cb) = cb {
                    cb(action.clone());
                }
            }),
        );
    }

    popover.set_child(Some(&menu));
    popover.set_parent(&widget.area);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        p.unparent();
    });
    popover.popup();
}

fn compute_drop_edge(x: f64, y: f64, width: f64, height: f64) -> DropEdge {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let rx = (x / w).clamp(0.0, 1.0);
    let ry = (y / h).clamp(0.0, 1.0);

    // Outer 6% border docks along the full outer edge of the panel
    if rx < 0.06 {
        return DropEdge::OuterLeft;
    }
    if rx > 0.94 {
        return DropEdge::OuterRight;
    }
    if ry < 0.06 {
        return DropEdge::OuterTop;
    }
    if ry > 0.94 {
        return DropEdge::OuterBottom;
    }

    // Outer 30% ring splits this specific pane along its closest edge (Left, Right, Top, Bottom)
    if rx < 0.30 || rx > 0.70 || ry < 0.30 || ry > 0.70 {
        let d_left = rx;
        let d_right = 1.0 - rx;
        let d_top = ry;
        let d_bottom = 1.0 - ry;
        let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
        if (min_d - d_left).abs() < 1e-6 {
            return DropEdge::Left;
        }
        if (min_d - d_right).abs() < 1e-6 {
            return DropEdge::Right;
        }
        if (min_d - d_top).abs() < 1e-6 {
            return DropEdge::Top;
        }
        return DropEdge::Bottom;
    }

    // Center 40%x40% swaps the two panes
    DropEdge::Center
}

fn install_pane_drag_and_drop(widget: &Rc<TerminalWidget>) {
    // 1. Capture-phase DragSource on pane_header: drag from anywhere on the header bar
    // (skipping only the action icon buttons on the far right so button clicks work normally).
    widget.pane_header.set_cursor_from_name(Some("grab"));
    let drag_source = gtk::DragSource::new();
    drag_source.set_actions(gdk::DragAction::MOVE);
    drag_source.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let weak_w = Rc::downgrade(widget);
        drag_source.connect_prepare(move |_src, x, y| {
            let w = weak_w.upgrade()?;
            // If pointer is on an action button inside pane_header, let the button click work
            if let Some(picked) = w.pane_header.pick(x, y, gtk::PickFlags::DEFAULT) {
                if picked.is::<gtk::Button>()
                    || picked.ancestor(gtk::Button::static_type()).is_some()
                {
                    return None;
                }
            }
            let id = w.id();
            if id.is_empty() {
                return None;
            }
            let payload = format!("pane:{id}");
            Some(gdk::ContentProvider::for_value(&payload.to_value()))
        });
    }
    {
        let weak_w = Rc::downgrade(widget);
        drag_source.connect_drag_begin(move |_src, _drag| {
            if let Some(w) = weak_w.upgrade() {
                w.pane_box.add_css_class("dragging");
            }
        });
    }
    {
        let weak_w = Rc::downgrade(widget);
        drag_source.connect_drag_end(move |_src, _drag, _delete| {
            if let Some(w) = weak_w.upgrade() {
                w.pane_box.remove_css_class("dragging");
            }
        });
    }
    widget.pane_header.add_controller(drag_source);

    // 1b. Also allow Alt + Left-Drag anywhere inside the terminal area to drag the pane!
    let alt_drag = gtk::DragSource::new();
    alt_drag.set_actions(gdk::DragAction::MOVE);
    alt_drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let weak_w = Rc::downgrade(widget);
        alt_drag.connect_prepare(move |src, _x, _y| {
            let mods = src.current_event_state();
            if !mods.contains(gdk::ModifierType::ALT_MASK) {
                return None;
            }
            let w = weak_w.upgrade()?;
            let id = w.id();
            if id.is_empty() {
                return None;
            }
            let payload = format!("pane:{id}");
            Some(gdk::ContentProvider::for_value(&payload.to_value()))
        });
    }
    widget.area.add_controller(alt_drag);

    // 2. DropTarget on pane_box with live edge detection (Left, Right, Top, Bottom, Center, Outer*)!
    let drop_target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
    {
        let weak_w = Rc::downgrade(widget);
        drop_target.connect_enter(move |_dt, x, y| {
            if let Some(w) = weak_w.upgrade() {
                w.pane_box.add_css_class("drop-target");
                let edge = compute_drop_edge(
                    x,
                    y,
                    w.pane_box.width() as f64,
                    w.pane_box.height() as f64,
                );
                w.state.hover_drop_edge.set(Some(edge));
                w.area.queue_draw();
            }
            gdk::DragAction::MOVE
        });
    }
    {
        let weak_w = Rc::downgrade(widget);
        drop_target.connect_motion(move |_dt, x, y| {
            if let Some(w) = weak_w.upgrade() {
                let edge = compute_drop_edge(
                    x,
                    y,
                    w.pane_box.width() as f64,
                    w.pane_box.height() as f64,
                );
                if w.state.hover_drop_edge.get() != Some(edge) {
                    w.state.hover_drop_edge.set(Some(edge));
                    w.area.queue_draw();
                }
            }
            gdk::DragAction::MOVE
        });
    }
    {
        let weak_w = Rc::downgrade(widget);
        drop_target.connect_leave(move |_dt| {
            if let Some(w) = weak_w.upgrade() {
                w.pane_box.remove_css_class("drop-target");
                w.state.hover_drop_edge.set(None);
                w.area.queue_draw();
            }
        });
    }
    {
        let weak_w = Rc::downgrade(widget);
        drop_target.connect_drop(move |_dt, val, x, y| {
            let Some(w) = weak_w.upgrade() else {
                return false;
            };
            let edge = compute_drop_edge(
                x,
                y,
                w.pane_box.width() as f64,
                w.pane_box.height() as f64,
            );
            w.pane_box.remove_css_class("drop-target");
            w.state.hover_drop_edge.set(None);
            w.area.queue_draw();
            let Ok(payload) = val.get::<String>() else {
                return false;
            };
            if let Some(source_id) = payload.strip_prefix("pane:") {
                let target_id = w.id();
                if !source_id.is_empty() && source_id != target_id {
                    let cb = w.state.on_action.borrow().clone();
                    if let Some(cb) = cb {
                        cb(TermAction::DropPaneOnPane {
                            source_id: source_id.to_string(),
                            target_id,
                            edge,
                        });
                        return true;
                    }
                }
            }
            false
        });
    }
    widget.pane_box.add_controller(drop_target);
}

/// Bytes to feed the PTY for a paste.
///
/// With bracketed paste (`ESC [ 200 ~` / `ESC [ 201 ~`) the text keeps its real
/// newlines, so the application inserts it as one block (pi shows
/// `[paste #1 +N lines]`). Without it every newline means "press Enter", which
/// is the classic multi-row paste that fires N submits, so newlines become `\r`.
fn paste_payload(text: &str, bracketed: bool) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if bracketed {
        // Pasted content must never be able to close the bracket early.
        let clean = normalized
            .replace("\x1b[200~", "")
            .replace("\x1b[201~", "");
        format!("\x1b[200~{clean}\x1b[201~")
    } else {
        normalized.replace('\n', "\r")
    }
}

#[cfg(test)]
mod paste_tests {
    use super::paste_payload;

    #[test]
    fn bracketed_paste_keeps_rows_inside_the_bracket() {
        let payload = paste_payload("one\ntwo\r\nthree\n", true);
        assert_eq!(payload, "\x1b[200~one\ntwo\nthree\n\x1b[201~");
    }

    #[test]
    fn bracketed_paste_cannot_be_terminated_by_pasted_text() {
        let payload = paste_payload("evil\x1b[201~rm -rf /", true);
        assert_eq!(payload, "\x1b[200~evilrm -rf /\x1b[201~");
        assert_eq!(payload.matches("\x1b[201~").count(), 1);
    }

    #[test]
    fn plain_paste_maps_newlines_to_enter() {
        assert_eq!(paste_payload("cargo test\nls\n", false), "cargo test\rls\r");
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use vte::ansi::Processor;

    fn make_term_with_lines(rows: usize, cols: usize, total_lines: usize) -> Term<VoidListener> {
        let dims = Dims {
            columns: cols,
            screen_lines: rows,
        };
        let cfg = TermConfig {
            scrolling_history: 1000,
            ..TermConfig::default()
        };
        let mut term = Term::new(cfg, &dims, VoidListener);
        let mut parser: Processor = Processor::new();
        for i in 0..total_lines {
            let line = if i + 1 < total_lines {
                format!("line-{i:02}\r\n")
            } else {
                format!("line-{i:02}")
            };
            parser.advance(&mut term, line.as_bytes());
        }
        term
    }

    #[test]
    fn selection_follows_scroll_offset_and_clips_to_viewport() {
        // 10 visible rows, 30 lines total -> 20 lines in scrollback history.
        // Live viewport rows 0..10 hold line-20..line-29.
        let mut term = make_term_with_lines(10, 20, 30);
        assert_eq!(term.grid().history_size(), 20);

        // Select viewport rows 2..=4 ("line-22", "line-23", "line-24") while at bottom.
        let start = viewport_to_point(term.grid().display_offset(), Point::new(2, Column(0)));
        let end = viewport_to_point(term.grid().display_offset(), Point::new(4, Column(6)));
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);

        let expected_text = "line-22\nline-23\nline-24";
        assert_eq!(term.selection_to_string().as_deref(), Some(expected_text));

        // At display_offset = 0, spans sit on viewport rows 2, 3, 4.
        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, 0, 10, 20),
            vec![(2, 0, 19), (3, 0, 19), (4, 0, 6)]
        );

        // Scroll up 3 lines (scrollbar moved up): text moves DOWN 3 rows -> rows 5, 6, 7.
        term.scroll_display(Scroll::Delta(3));
        assert_eq!(term.grid().display_offset(), 3);
        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, term.grid().display_offset(), 10, 20),
            vec![(5, 0, 19), (6, 0, 19), (7, 0, 6)]
        );
        assert_eq!(term.selection_to_string().as_deref(), Some(expected_text));

        // Scroll up 4 more lines (offset 7): row 2->9 visible, rows 3 & 4 off bottom!
        term.scroll_display(Scroll::Delta(4));
        assert_eq!(term.grid().display_offset(), 7);
        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, term.grid().display_offset(), 10, 20),
            vec![(9, 0, 19)]
        );
        assert_eq!(term.selection_to_string().as_deref(), Some(expected_text));

        // Scroll up 1 more line (offset 8): selection is completely off the bottom.
        term.scroll_display(Scroll::Delta(1));
        let range = term.renderable_content().selection.unwrap();
        assert!(visible_selection_spans(range, term.grid().display_offset(), 10, 20).is_empty());
        // Copy STILL copies the exact selected text even while scrolled away!
        assert_eq!(term.selection_to_string().as_deref(), Some(expected_text));
    }

    #[test]
    fn selection_started_in_scrollback_follows_scrollbar_up_and_down() {
        let mut term = make_term_with_lines(10, 20, 30);
        // Scroll up 15 lines -> viewport rows 0..10 show line-05..line-14.
        term.scroll_display(Scroll::Delta(15));
        assert_eq!(term.grid().display_offset(), 15);

        // Select viewport rows 1..=2 ("line-06", "line-07")
        let start = viewport_to_point(term.grid().display_offset(), Point::new(1, Column(0)));
        let end = viewport_to_point(term.grid().display_offset(), Point::new(2, Column(6)));
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);
        assert_eq!(
            term.selection_to_string().as_deref(),
            Some("line-06\nline-07")
        );

        // Scroll down 2 lines (offset 13): row 1->-1 (clipped off top), row 2->0 (visible at top).
        term.scroll_display(Scroll::Delta(-2));
        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, term.grid().display_offset(), 10, 20),
            vec![(0, 0, 6)]
        );

        // Scroll up 5 lines (offset 18): rows shift down to viewport rows 4 and 5.
        term.scroll_display(Scroll::Delta(5));
        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, term.grid().display_offset(), 10, 20),
            vec![(4, 0, 19), (5, 0, 6)]
        );
        assert_eq!(
            term.selection_to_string().as_deref(),
            Some("line-06\nline-07")
        );
    }

    #[test]
    fn selection_moves_up_when_new_output_scrolls_screen() {
        let mut term = make_term_with_lines(10, 20, 15);
        // Live viewport shows line-05..line-14. Select row 5 ("line-10").
        let start = viewport_to_point(0, Point::new(5, Column(0)));
        let end = viewport_to_point(0, Point::new(5, Column(6)));
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);
        assert_eq!(term.selection_to_string().as_deref(), Some("line-10"));

        // Feed 3 new lines of PTY output -> everything scrolls UP 3 rows!
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\r\nnew-1\r\nnew-2\r\nnew-3");

        let range = term.renderable_content().selection.unwrap();
        assert_eq!(
            visible_selection_spans(range, term.grid().display_offset(), 10, 20),
            vec![(2, 0, 6)]
        );
        assert_eq!(term.selection_to_string().as_deref(), Some("line-10"));
    }

    #[test]
    fn select_all_spans_history_and_clips_to_visible_rows() {
        let mut term = make_term_with_lines(5, 10, 12);
        let start = Point::new(term.topmost_line(), Column(0));
        let end = Point::new(term.bottommost_line(), term.last_column());
        let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
        sel.update(end, Side::Right);
        term.selection = Some(sel);

        let range = term.renderable_content().selection.unwrap();
        let spans = visible_selection_spans(range, term.grid().display_offset(), 5, 10);
        assert_eq!(spans.len(), 5);
        assert_eq!(spans[0], (0, 0, 9));
        assert_eq!(spans[4], (4, 0, 9));

        let text = term.selection_to_string().unwrap();
        assert!(text.starts_with("line-00\n"));
        assert!(text.ends_with("line-11"));
    }
}
