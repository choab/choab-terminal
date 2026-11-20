"""Grove: a GNOME Console-like terminal with folders, panes and workspaces."""

from __future__ import annotations

import os
import sys

from gi.repository import Adw, Gdk, Gio, GLib, Gtk

from .config import APP_ID, APP_NAME, VERSION, Config
from .themes import get as get_theme
from .window import Window

CSS_FILE = "style.css"

HELP = f"""\
{APP_NAME} {VERSION} — terminals, panes and layouts in one window

usage: grove [options] [folder | layout.json]

  grove                    open a window (or raise the running one)
  grove ~/src/proj         open a terminal in that folder
  grove layout.json        add a layout file to the running layouts
  grove --layout FILE      same, explicit
  grove --layout FILE --mode run|type|skip
                           decide for the written commands right away
  grove --layout FILE --edit
                           open the layout editor instead of applying it
  grove --workspace NAME   open a saved workspace as a running layout
  grove --terminal ID      focus the terminal with this id (e.g. web, t1)
  grove --type ID "text"   type text into that terminal (no Enter)
  grove --send ID "text"   type text and press Enter (run it)
  grove --version          print the version
  grove --help             this text

A layout file is JSON: tabs, a pane tree, a folder and a command per terminal.
See the README or the editor's Help button for the schema.
"""


def theme_css(theme) -> str:
    """The rules that carry a theme's colours into the window itself.

    Adwaita's own widgets follow the light/dark scheme; the parts Grove draws
    (window background, header, tab strip, sidebar, panes, popovers) take the
    theme's colours so the whole window reads as one palette.
    """
    if not theme.custom:
        return ""
    return f"""
window.grove-window {{
    background-color: {theme.bg};
    color: {theme.fg};
}}

headerbar,
headerbar > windowhandle,
headerbar > windowhandle > box {{
    background-color: {theme.header};
    color: {theme.fg};
}}

.grove-tabstrip,
.grove-tabscroll,
.grove-tabs {{
    background-color: {theme.header};
}}

.grove-tab {{
    color: {theme.muted};
}}

.grove-tab:hover {{
    background-color: alpha({theme.fg}, 0.08);
    color: {theme.fg};
}}

.grove-tab.active {{
    background-color: {theme.bg};
    color: {theme.fg};
    box-shadow: inset 1px 1px {theme.border}, inset -1px 1px {theme.border};
}}

.grove-tab.active:hover {{
    background-color: {theme.bg};
}}

.grove-pathbar,
.grove-crumb,
.grove-empty {{
    background-color: transparent;
    color: {theme.muted};
}}

.grove-files,
.grove-files listview,
.grove-file,
.grove-workspaces,
.grove-workspaces listview {{
    background-color: transparent;
    color: {theme.fg};
}}

scrolledwindow,
listview {{
    background-color: transparent;
}}

.grove-sidebar {{
    background-color: {theme.sidebar};
}}

.grove-split > separator,
.grove-paned > separator {{
    background-color: {theme.border};
}}

.grove-pane {{
    background-color: {theme.term_bg};
}}

.grove-pane:focus-within {{
    box-shadow: inset 0 0 0 1px {theme.accent};
}}

popover > contents {{
    background-color: {theme.sidebar};
    color: {theme.fg};
}}

.grove-tab-new:hover,
.grove-tab .grove-tab-close:hover {{
    background-color: alpha({theme.fg}, 0.12);
}}
"""


class Grove(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID,
                         flags=Gio.ApplicationFlags.HANDLES_COMMAND_LINE)
        self.config = Config()
        self._session_cache: list | None = None
        self._activated = False
        self._pending_cwd: str | None = None
        self._pending_workspace: str | None = None
        self._pending_layout: str | None = None
        self._pending_mode: str | None = None
        self._pending_edit = False
        self._pending_terminal: str | None = None
        self._pending_type: tuple[str, str, bool] | None = None
        self._theme_provider = None

    def do_command_line(self, command_line):
        args = command_line.get_arguments()[1:]
        if "--version" in args or "-V" in args:
            print(f"{APP_NAME} {VERSION}")
            return 0
        if "--help" in args or "-h" in args:
            print(HELP)
            return 0
        self._pending_cwd = None
        self._pending_workspace = None
        self._pending_layout = None
        self._pending_mode = None
        self._pending_edit = False
        self._pending_terminal = None
        self._pending_type = None
        index = 0
        while index < len(args):
            arg = args[index]
            if arg in ("--workspace", "-w"):
                if index + 1 >= len(args):
                    print(f"grove: {arg} needs a name", file=sys.stderr)
                    index += 1
                    continue
                self._pending_workspace = args[index + 1]
                index += 2
                continue
            if arg in ("--layout", "-l"):
                if index + 1 >= len(args):
                    print(f"grove: {arg} needs a path", file=sys.stderr)
                    index += 1
                    continue
                self._pending_layout = args[index + 1]
                index += 2
                continue
            if arg == "--mode":
                if index + 1 >= len(args):
                    print("grove: --mode needs run, type or skip", file=sys.stderr)
                    index += 1
                    continue
                if args[index + 1] not in ("run", "type", "skip", "ask"):
                    print(f"grove: unknown --mode {args[index + 1]!r}"
                          " (run, type, skip)", file=sys.stderr)
                self._pending_mode = args[index + 1]
                index += 2
                continue
            if arg in ("--terminal", "-t"):
                if index + 1 >= len(args):
                    print(f"grove: {arg} needs a terminal id", file=sys.stderr)
                    index += 1
                    continue
                self._pending_terminal = args[index + 1]
                index += 2
                continue
            if arg in ("--type", "--send"):
                if index + 2 >= len(args):
                    print(f"grove: {arg} needs an id and text", file=sys.stderr)
                    index += 1
                    continue
                self._pending_type = (args[index + 1], args[index + 2], arg == "--send")
                index += 3
                continue
            if arg in ("--edit", "-e"):
                self._pending_edit = True
                index += 1
                continue
            if arg.endswith(".json") and os.path.isfile(os.path.expanduser(arg)):
                self._pending_layout = arg
                index += 1
                continue
            if not arg.startswith("-"):
                candidate = os.path.abspath(os.path.expanduser(arg))
                if os.path.isdir(candidate):
                    self._pending_cwd = candidate
                else:
                    print(f"grove: not a folder: {arg}", file=sys.stderr)
                index += 1
                continue
            print(f"grove: unknown option {arg!r}", file=sys.stderr)
            index += 1
        if self._pending_mode and not self._pending_layout:
            print("grove: --mode without --layout is ignored", file=sys.stderr)
        self.activate()
        return 0

    # -- startup ---------------------------------------------------------
    def do_startup(self):
        Adw.Application.do_startup(self)
        self._load_css()
        self.apply_theme()

        quit_action = Gio.SimpleAction.new("quit", None)
        quit_action.connect("activate", lambda *_: self.quit())
        self.add_action(quit_action)
        self.set_accels_for_action("app.quit", ["<Control>q"])

        preferences = Gio.SimpleAction.new("preferences", None)
        preferences.connect("activate", lambda *_: self._preferences())
        self.add_action(preferences)
        self.set_accels_for_action("app.preferences", ["<Control>comma"])

    def _load_css(self):
        display = Gdk.Display.get_default()
        if display is None:
            return
        path = GLib.build_filenamev([GLib.path_get_dirname(__file__), CSS_FILE])
        provider = Gtk.CssProvider()
        provider.load_from_path(path)
        Gtk.StyleContext.add_provider_for_display(
            display, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

    # -- windows ---------------------------------------------------------
    def do_activate(self):
        if self._pending_type:
            terminal_id, text, press_enter = self._pending_type
            self._pending_type = None
            for window in self.get_windows():
                if isinstance(window, Window) and window.type_terminal_id(
                        terminal_id, text, press_enter):
                    window.present()
                    return
            print(f"grove: no terminal with id {terminal_id!r}", file=sys.stderr)
            window = self.get_active_window() or self.new_window()
            window.present()
            return
        if self._pending_terminal:
            terminal_id, self._pending_terminal = self._pending_terminal, None
            for window in self.get_windows():
                if isinstance(window, Window) and window.focus_terminal_id(terminal_id):
                    window.present()
                    return
            print(f"grove: no terminal with id {terminal_id!r}", file=sys.stderr)
            window = self.get_active_window() or self.new_window()
            window.present()
            return
        if self._pending_layout:
            path = os.path.expanduser(self._pending_layout)
            mode = self._pending_mode
            edit = self._pending_edit
            self._pending_layout = self._pending_mode = None
            self._pending_edit = False
            self._load_layout_path(path, mode, edit)
            return
        if self._pending_workspace:
            name, self._pending_workspace = self._pending_workspace, None
            window = self.get_active_window() or self.new_window(empty=True)
            window.open_workspace(name)
            return
        if self._pending_cwd:
            cwd, self._pending_cwd = self._pending_cwd, None
            window = self.get_active_window()
            if window is not None:
                window.open_tab(cwd=cwd)
            else:
                self.new_window(cwd=cwd).present()
            return
        if not self._activated:
            self._activated = True
            if self.config.get("restore-session") and self.config.session:
                for state in self.config.session:
                    window = Window(self, restored=state)
                    window.present()
                return
        self.new_window().present()

    def _load_layout_path(self, path: str, mode: str | None, edit: bool):
        from . import layouts

        # a layout loads into the window you are looking at: it appears in the
        # sidebar next to the layouts already running there
        window = self.get_active_window() or self.new_window(empty=True)
        try:
            document = layouts.read_file(path)
        except layouts.LayoutError as exc:
            window._show_layout_error(str(exc))
            window.open_tab()
            return
        if edit:
            window.edit_document(document)
            return
        window.load_document(document, mode or document.get("commands"))

    def new_window(self, cwd: str | None = None, empty: bool = False) -> Window:
        window = Window(self, initial_cwd=cwd, start_empty=empty)
        window.connect("close-request", self._window_closing)
        window.present()
        return window

    def _window_closing(self, window):
        self._session_cache = self._snapshot_session()
        return False

    def _snapshot_session(self) -> list:
        states = []
        for window in self.get_windows():
            try:
                states.append(window.serialize())
            except Exception:  # a window that is halfway torn down
                continue
        return states

    def do_shutdown(self):
        if self.config.get("restore-session"):
            states = self._session_cache or self._snapshot_session()
            if states:
                self.config.store_session(states)
            else:
                self.config.store_session([])
        Adw.Application.do_shutdown(self)

    # -- settings --------------------------------------------------------
    def apply_theme(self):
        theme = get_theme(self.config.get("theme"))
        scheme = {
            "auto": Adw.ColorScheme.DEFAULT,
            "light": Adw.ColorScheme.FORCE_LIGHT,
            "dark": Adw.ColorScheme.FORCE_DARK,
        }.get(theme.kind, Adw.ColorScheme.DEFAULT)
        Adw.StyleManager.get_default().set_color_scheme(scheme)
        self._apply_theme_css(theme)

    def _apply_theme_css(self, theme):
        display = Gdk.Display.get_default()
        if display is None:
            return
        provider = Gtk.CssProvider()
        provider.load_from_data(theme_css(theme).encode("utf-8"))
        if self._theme_provider is not None:
            Gtk.StyleContext.remove_provider_for_display(display, self._theme_provider)
        self._theme_provider = provider
        # above style.css (layout) but below dialogs/inspector
        Gtk.StyleContext.add_provider_for_display(
            display, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 10)

    def apply_settings(self, changed: str = ""):
        if changed in ("theme", ""):
            self.apply_theme()
        for window in self.get_windows():
            if isinstance(window, Window):
                window.apply_settings(changed)

    def _preferences(self):
        from .prefs import Preferences

        window = self.get_active_window()
        dialog = Preferences(self.config, self.apply_settings)
        if window is not None:
            dialog.present(window)
        else:
            dialog.present(None)


def main(argv: list[str] | None = None) -> int:
    app = Grove()
    return app.run(argv if argv is not None else sys.argv)


if __name__ == "__main__":
    raise SystemExit(main())
