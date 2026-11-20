"""The terminal itself: a VTE widget configured from Grove's settings."""

from __future__ import annotations

import os
import shlex
from pathlib import Path
from urllib.parse import unquote, urlparse

from gi.repository import Adw, Gdk, GLib, Gtk, Pango, Vte

from .config import Config, shell_path
from .themes import get as get_theme

# Adwaita-flavoured palettes, used when the theme follows the desktop.
PALETTE_DARK = [
    "#171421", "#c01c28", "#26a269", "#a2734c", "#12488b", "#a347ba",
    "#2aa1b3", "#d0cfcc", "#5e5c64", "#f66151", "#33d17a", "#e9ad0c",
    "#2a7bde", "#c061cb", "#33c7de", "#ffffff",
]
PALETTE_LIGHT = [
    "#241f31", "#c01c28", "#1b8553", "#9c6d33", "#1c71d8", "#813d9c",
    "#218fa8", "#8b8b8b", "#5e5c64", "#f66151", "#2ec27e", "#f5e050",
    "#3584e4", "#c061cb", "#33c7de", "#ffffff",
]
COLORS = {
    "dark": ("#ffffff", "#1c1c1e", PALETTE_DARK),
    "light": ("#1c1c1e", "#ffffff", PALETTE_LIGHT),
}

SHELLS_WITH_IC = {"bash", "zsh", "dash", "ksh", "mksh", "ash", "yash"}


def _rgba(value: str) -> Gdk.RGBA:
    rgba = Gdk.RGBA()
    rgba.parse(value)
    return rgba


class Terminal(Vte.Terminal):
    """A VTE terminal that knows its folder, its command and how to look."""

    def __init__(self, config: Config, cwd: str, command: str = "",
                 mode: str = "run", on_title=None, on_exit=None, on_bell=None,
                 terminal_id: str = "", theme_override: str = "",
                 on_meta=None):
        super().__init__()
        self.config = config
        self.command = command or ""
        self.mode = mode if mode in ("run", "type", "skip") else "run"
        self.pending_text = self.command if self.mode == "type" and self.command else ""
        # stable alias (e.g. "web", "t1") so tools/agents can address this
        # terminal directly; theme_override is a theme id or "" for inherit
        self.terminal_id = (terminal_id or "").strip()
        self.theme_override = theme_override or ""
        self._on_title = on_title
        self._on_exit = on_exit
        self._on_bell = on_bell
        self._on_meta = on_meta
        self._cwd = cwd or str(Path.home())
        self._child_pid = -1
        self._spawned = False
        self._pty_closed = False

        self.set_vexpand(True)
        self.set_hexpand(True)
        self.set_mouse_autohide(True)
        self.set_rewrap_on_resize(True)
        self.set_scroll_on_output(False)
        self.set_scroll_on_keystroke(True)
        self.set_allow_hyperlink(True)
        self.add_css_class("grove-terminal")
        self.apply_config()

        self.connect("window-title-changed", self._title_changed)
        self.connect("child-exited", self._child_exited)
        self.connect("bell", self._bell)
        self.connect("notify::current-directory-uri", self._cwd_changed)
        # reparenting a terminal (splitting) re-realises it; colours are cheap
        self.connect("map", lambda *_a: self.apply_theme())

        click = Gtk.GestureClick()
        click.set_button(3)
        click.connect("pressed", self._right_click)
        self.add_controller(click)

        self._menu = self._build_menu()

    # -- appearance ------------------------------------------------------
    def apply_config(self):
        config = self.config
        font = Pango.FontDescription.from_string(str(config.get("font") or "Adwaita Mono 11"))
        self.set_font(font)
        self.set_font_scale(float(config.get("font-scale") or 1.0))
        self.set_scrollback_lines(int(config.get("scrollback") or 20000))

        shapes = {"block": Vte.CursorShape.BLOCK, "ibeam": Vte.CursorShape.IBEAM,
                  "underline": Vte.CursorShape.UNDERLINE}
        self.set_cursor_shape(shapes.get(str(config.get("cursor-shape")), Vte.CursorShape.BLOCK))
        self.set_cursor_blink_mode(
            Vte.CursorBlinkMode.ON if config.get("cursor-blink") else Vte.CursorBlinkMode.OFF)

        pad = int(config.get("padding") or 0)
        for side in ("top", "bottom", "start", "end"):
            getattr(self, f"set_margin_{side}")(pad)

        self.apply_theme()

    def apply_theme(self):
        theme = get_theme(self.theme_override or self.config.get("theme"))
        if theme.custom:
            fg, bg, palette = theme.term_fg, theme.term_bg, theme.palette
        else:
            dark = Adw.StyleManager.get_default().get_dark()
            fg, bg, palette = COLORS["dark" if dark else "light"]
        self.set_colors(_rgba(fg), _rgba(bg), [_rgba(c) for c in palette])
        self.set_color_cursor(None)

    # -- lifecycle -------------------------------------------------------
    def spawn(self):
        if self._spawned:
            return
        self._spawned = True
        shell = shell_path(self.config)
        # "type" keeps the command for after the shell is up: it appears at the
        # prompt, unexecuted; "skip" simply ignores it
        run_command = self.command if self.mode == "run" else ""
        if run_command:
            if Path(shell).name in SHELLS_WITH_IC:
                script = run_command
                if self.config.get("keep-open"):
                    script += f"\nexec {shlex.quote(shell)} -i"
                argv = [shell, "-ic", script]
            elif self.config.get("keep-open"):
                # fish/nushell/etc. have no -ic form: run via sh, then exec the
                # shell so the pane stays open as a prompt after the command.
                # Its stdin is the ptys tty, so it becomes interactive even
                # without an -i flag on shells that do not accept one.
                script = run_command + f"\nexec {shlex.quote(shell)}"
                argv = ["/bin/sh", "-c", script, "grove-keep-open"]
            else:
                argv = [shell, "-c", run_command]
        else:
            argv = [shell]

        env = dict(os.environ)
        env.setdefault("TERM", "xterm-256color")
        env["COLORTERM"] = "truecolor"
        env["GROVE"] = "1"
        envv = [f"{key}={value}" for key, value in env.items()]

        pty = Vte.Pty.new_sync(Vte.PtyFlags.DEFAULT, None)
        self.set_pty(pty)
        cwd = self._cwd or str(Path.home())
        self.spawn_async(
            Vte.PtyFlags.DEFAULT, cwd, argv, envv, GLib.SpawnFlags.DEFAULT,
            None, None, -1, None, self._spawned_cb, None,
        )

    def _spawned_cb(self, terminal, pid, error, _user_data=None):
        if error is not None:
            self.feed(
                f"\r\n\x1b[31mGrove could not start a shell: {error.message}\x1b[0m\r\n"
                .encode("utf-8"))
            return
        self._child_pid = pid
        self.grab_focus()
        if self.pending_text:
            GLib.timeout_add(650, self._write_pending_text)

    def _write_pending_text(self):
        """Feed the command as if it had been typed, without the newline."""
        text, self.pending_text = self.pending_text, ""
        if text and self._child_pid > 0:
            self.feed_child(text.encode("utf-8"))
        return GLib.SOURCE_REMOVE

    def apply_command(self, mode: str, command: str | None = None):
        """Run or type a command in the shell that is already running.

        Used when a layout is loaded without deciding yet: the terminals open as
        plain shells, and the choice is made later (run / type / nothing).
        """
        text = (command if command is not None else self.command) or ""
        if not text or mode not in ("run", "type"):
            self.mode = "skip" if mode == "skip" else self.mode
            return
        self.command = text
        self.mode = mode
        payload = text + ("\n" if mode == "run" else "")
        if self._child_pid > 0:
            self.feed_child(payload.encode("utf-8"))
        else:
            # the shell is still starting: type it as soon as it is up
            self.pending_text = text
            GLib.timeout_add(650, self._write_pending_text)

    def _title_changed(self, *_args):
        if self._on_title:
            self._on_title(self, self.get_window_title() or "")

    def _child_exited(self, *_args):
        self._child_pid = -1
        self.pending_text = ""
        if self._on_exit:
            # the callback must not touch this widget: VTE is mid-teardown
            GLib.idle_add(lambda: (self._on_exit(self), False)[1])

    def _bell(self, *_args):
        # "bell" is "visual"|"none"; tolerate legacy bool False from prefs
        if self.config.get("bell") in ("none", False):
            return
        self.add_css_class("bell")
        GLib.timeout_add(120, self._unbell)
        if self._on_bell:
            self._on_bell(self)

    def _unbell(self):
        self.remove_css_class("bell")
        return GLib.SOURCE_REMOVE

    def _cwd_changed(self, *_args):
        uri = self.get_current_directory_uri()
        if not uri:
            return
        parsed = urlparse(uri)
        if parsed.scheme == "file":
            path = unquote(parsed.path)
            if os.path.isdir(path):
                self._cwd = path

    # -- state -----------------------------------------------------------
    def get_cwd(self) -> str:
        if self._child_pid < 0:
            return self._cwd
        uri = self.get_current_directory_uri()
        if uri:
            parsed = urlparse(uri)
            if parsed.scheme == "file" and os.path.isdir(unquote(parsed.path)):
                return unquote(parsed.path)
        return self._cwd

    def get_tab_title(self) -> str:
        return self.get_window_title() or ""

    def close_pty(self):
        """Close the pty once, tolerating a child that already exited."""
        if self._pty_closed:
            return
        self._pty_closed = True
        pty = self.get_pty()
        if pty is None:
            return
        try:
            pty.close()
        except GLib.Error:
            pass

    def is_busy(self) -> bool:
        if self._child_pid <= 0:
            return False
        # A shell sitting at its prompt has a foreground process group equal to
        # its own; anything else means a command is running in the foreground.
        try:
            fg = os.tcgetpgrp(self.get_pty().get_fd())
        except (OSError, AttributeError):
            return False
        return fg not in (-1, self._child_pid)

    def to_layout(self) -> dict:
        node = {"type": "term", "cwd": self.get_cwd(), "command": self.command}
        if self.mode != "run":
            node["mode"] = self.mode
        if self.terminal_id:
            node["id"] = self.terminal_id
        if self.theme_override:
            node["theme"] = self.theme_override
        return node

    def set_meta(self, terminal_id: str = "", theme_override: str = ""):
        """Update alias/theme live (right-click edit / CLI) and repaint."""
        self.terminal_id = (terminal_id or "").strip()
        self.theme_override = theme_override or ""
        self.apply_theme()

    # -- clipboard / menu ------------------------------------------------
    def copy_text(self):
        self.copy_clipboard_format(Vte.Format.TEXT)

    def paste_text(self):
        self.paste_clipboard()

    def _build_menu(self) -> Gtk.Popover:
        popover = Gtk.Popover()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        box.add_css_class("menu")
        items = [
            ("Copy", self.copy_text, "edit-copy-symbolic"),
            ("Paste", self.paste_text, "edit-paste-symbolic"),
            ("Select All", self._select_all, "edit-select-all-symbolic"),
            ("Clear", self._clear, "user-trash-symbolic"),
            ("Edit ID / Theme…", self._edit_meta, "document-edit-symbolic"),
        ]
        for label, callback, icon in items:
            button = Gtk.Button()
            button.add_css_class("flat")
            button.set_halign(Gtk.Align.FILL)
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name=icon))
            content.append(Gtk.Label(label=label, xalign=0))
            button.set_child(content)
            button.connect("clicked", lambda _b, cb=callback: (popover.popdown(), cb()))
            box.append(button)
        popover.set_child(box)
        popover.set_parent(self)
        return popover

    def _edit_meta(self):
        if self._on_meta:
            self._on_meta(self)

    def _select_all(self):
        Vte.Terminal.select_all(self)

    def _clear(self):
        self.feed(b"\x1b[H\x1b[2J")

    def _right_click(self, _gesture, _n_press, x, y):
        rect = Gdk.Rectangle()
        rect.x, rect.y, rect.width, rect.height = int(x), int(y), 1, 1
        self._menu.set_pointing_to(rect)
        self._menu.popup()
