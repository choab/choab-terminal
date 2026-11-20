"""The Grove window: sidebar, tabs, panes and everything wired together."""

from __future__ import annotations

import copy
import os
from pathlib import Path

from gi.repository import Adw, Gio, GLib, GObject, Gtk

from .browser import FileBrowser, RunningLayoutList
from .config import APP_NAME, VERSION, Config, start_directory
from . import layouts
from .panes import PaneGroup, build_tree
from .running import RunningLayout
from .prefs import Preferences
from .tabstrip import TabStrip
from .terminal import Terminal

ACCELS = {
    "new-tab": ["<Control><Shift>t"],
    "new-window": ["<Control><Shift>n"],
    "close-tab": ["<Control><Shift>w"],
    "split-right": ["<Control><Shift>d"],
    "split-down": ["<Control><Shift>e"],
    "pane-next": ["<Control><Alt>Right"],
    "pane-prev": ["<Control><Alt>Left"],
    "tab-next": ["<Control>Page_Down"],
    "tab-prev": ["<Control>Page_Up"],
    "layout-next": ["<Control><Alt>Page_Down"],
    "layout-prev": ["<Control><Alt>Page_Up"],
    "layout-new": ["<Control><Shift>L"],
    "layout-close": ["<Control><Shift>Q"],
    "copy": ["<Control><Shift>c"],
    "paste": ["<Control><Shift>v"],
    "zoom-in": ["<Control>plus", "<Control>equal"],
    "zoom-out": ["<Control>minus"],
    "zoom-reset": ["<Control>0"],
    "toggle-sidebar": ["F9"],
    "save-workspace": ["<Control><Shift>s"],
    "preferences": ["<Control>comma"],
    "shortcuts": ["<Control>question"],
    "focus-files": ["<Control><Shift>f"],
    "dir-up": ["<Alt>Up"],
    "dir-home": ["<Alt>Home"],
}

SHORTCUTS = [
    ("Tabs and windows", [
        ("New tab", "Ctrl+Shift+T"),
        ("New window", "Ctrl+Shift+N"),
        ("Close pane (or tab)", "Ctrl+Shift+W"),
        ("Next / previous tab", "Ctrl+Page Down / Up"),
    ]),
    ("Panes", [
        ("Split to the right", "Ctrl+Shift+D"),
        ("Split below", "Ctrl+Shift+E"),
        ("Next / previous pane", "Ctrl+Alt+Right / Left"),
        ("Zoom in / out / reset", "Ctrl++ / - / 0"),
    ]),
    ("Sidebar", [
        ("Show / hide sidebar", "F9"),
        ("Focus the folder browser", "Ctrl+Shift+F"),
        ("Parent folder / home", "Alt+Up / Alt+Home"),
        ("New terminal in a folder", "⤷ button on a row, or the sidebar menu"),
    ]),
    ("Workspaces and terminal", [
        ("Save the current tabs and panes", "Ctrl+Shift+S"),
        ("Open a workspace", "> button on its row"),
        ("Copy / paste", "Ctrl+Shift+C / V"),
        ("Preferences", "Ctrl+,"),
        ("Quit", "Ctrl+Q"),
    ]),
]


def _terminal_nodes(tree) -> list:
    if not isinstance(tree, dict):
        return []
    if tree.get("type") == "split":
        return _terminal_nodes(tree.get("a")) + _terminal_nodes(tree.get("b"))
    return [tree]


def _mark_pending(tabs: list):
    """Keep the commands in the tree but tell the terminals not to run them."""
    for tab in tabs:
        stack = [tab.get("layout", tab)]
        while stack:
            node = stack.pop()
            if not isinstance(node, dict):
                continue
            if node.get("type") == "split":
                stack.append(node.get("a"))
                stack.append(node.get("b"))
            elif node.get("command"):
                node["mode"] = "skip"


class Window(Adw.ApplicationWindow):
    def __init__(self, app, restored: dict | None = None, initial_cwd: str | None = None,
                 start_empty: bool = False):
        super().__init__(application=app, title=APP_NAME)
        self.app = app
        self.config: Config = app.config
        self._closing = False
        self._setting_position = False
        self._sidebar_ready = False
        self._removing_layout = False
        self._command_dialog = None
        self._pending_save_layout = None
        self.set_default_size(1150, 740)
        self.set_size_request(560, 360)
        self.add_css_class("grove-window")

        self._build_ui()
        self._install_actions()
        self._install_accels()

        if restored:
            self.restore_session(restored)
        elif not start_empty:
            layout = self.add_layout("Layout")
            self.open_tab(cwd=initial_cwd, into=layout)
        self.apply_settings()

    # -- running layouts -------------------------------------------------
    @property
    def tab_view(self):
        return self.active_layout.tab_view if self.active_layout is not None else None

    @property
    def tab_strip(self):
        return self.active_layout.tab_strip if self.active_layout is not None else None

    def _unique_layout_name(self, name: str) -> str:
        taken = {layout.name for layout in self.layouts}
        if name not in taken:
            return name
        index = 2
        while f"{name} {index}" in taken:
            index += 1
        return f"{name} {index}"

    def add_layout(self, name: str, path: str | None = None,
                   document: dict | None = None) -> RunningLayout:
        layout = RunningLayout(self, self._unique_layout_name(name or "layout"), path, document)
        layout.stack_name = f"layout-{id(layout)}"
        self.layouts.append(layout)
        self.views.add_named(layout.tab_view, layout.stack_name)
        self.titles.add_named(layout.tab_strip, layout.stack_name)
        self.activate_layout(layout)
        return layout

    def activate_layout(self, layout: RunningLayout, ask: bool = True):
        """Show this layout's terminals; every other layout keeps running."""
        if layout not in self.layouts:
            return
        self.active_layout = layout
        if layout.attention:
            layout.attention = False
            self.layouts_page.refresh_rows()
        self.views.set_visible_child_name(layout.stack_name)
        self.titles.set_visible_child_name(layout.stack_name)
        self.set_title(f"{layout.name} — {APP_NAME}")
        page = layout.tab_view.get_selected_page()
        if page is not None:
            self._label_page(page, page.get_child())
        terminal = layout.focused_terminal()
        if terminal is not None:
            GLib.idle_add(lambda: (terminal.grab_focus(), False)[1])
        self.layouts_page.refresh()
        if ask and layout.pending:
            GLib.idle_add(self._ask_pending_commands, layout)

    def remove_layout(self, layout: RunningLayout, close_terminals: bool = True):
        if layout not in self.layouts or self._removing_layout:
            return
        self._removing_layout = True
        try:
            index = self.layouts.index(layout)
            if close_terminals:
                for terminal in layout.terminals():
                    terminal.close_pty()
            while layout.tab_view.get_n_pages():
                layout.tab_view.close_page(layout.tab_view.get_nth_page(0))
            self.layouts.remove(layout)
            self.views.remove(layout.tab_view)
            self.titles.remove(layout.tab_strip)
            if self.active_layout is layout:
                self.active_layout = None
            if not self.layouts:
                self.close()
                return
            if self.active_layout is None:
                self.activate_layout(self.layouts[min(index, len(self.layouts) - 1)])
            else:
                self.layouts_page.refresh()
        finally:
            self._removing_layout = False
        self._command_dialog = None

    def close_layout(self, layout: RunningLayout):
        self.remove_layout(layout)

    def new_empty_layout(self) -> RunningLayout:
        layout = self.add_layout("Layout")
        self.open_tab(into=layout)
        self.view_stack.set_visible_child_name("layouts")
        return layout

    def layout_pages_changed(self, layout: RunningLayout):
        if getattr(self, "layouts_page", None) is None:
            return
        self.layouts_page.refresh_rows()

    def cycle_layout(self, delta: int):
        if len(self.layouts) < 2:
            return
        index = self.layouts.index(self.active_layout) if self.active_layout else 0
        self.activate_layout(self.layouts[(index + delta) % len(self.layouts)])

    # -- ui --------------------------------------------------------------
    def _build_ui(self):
        # one Adw.TabView + tab strip per running layout; the two stacks below
        # decide which layout is on screen
        self.layouts: list[RunningLayout] = []
        self.active_layout: RunningLayout | None = None

        self.views = Gtk.Stack()
        self.views.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.views.set_transition_duration(90)
        self.views.set_hexpand(True)
        self.views.set_vexpand(True)

        self.titles = Gtk.Stack()
        self.titles.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.titles.set_transition_duration(90)
        self.titles.set_hexpand(True)

        content_header = Adw.HeaderBar()
        # window buttons live at the end of the *content* header, and nowhere
        # else: a second set in the sidebar header reserves ~96px there
        content_header.set_show_start_title_buttons(False)
        content_header.set_show_end_title_buttons(True)
        content_header.set_title_widget(self.titles)

        self.sidebar_toggle = Gtk.ToggleButton(icon_name="sidebar-show-symbolic")
        self.sidebar_toggle.set_tooltip_text("Show or hide the sidebar (F9)")
        content_header.pack_start(self.sidebar_toggle)

        split_button = Gtk.MenuButton(icon_name="view-dual-symbolic")
        split_button.set_tooltip_text("Split the focused pane")
        split_button.set_menu_model(self._split_menu())
        content_header.pack_end(split_button)

        menu_button = Gtk.MenuButton(icon_name="open-menu-symbolic")
        menu_button.set_tooltip_text("Main menu")
        menu_button.set_menu_model(self._main_menu())
        content_header.pack_end(menu_button)

        content_view = Adw.ToolbarView()
        content_view.add_top_bar(content_header)
        content_view.set_content(self.views)

        # sidebar: folder browser + workspaces, with its own switcher
        self.view_stack = Adw.ViewStack()
        self.files_page = FileBrowser(
            self.config,
            on_terminal=lambda path: self.open_tab(cwd=path),
            on_new_window=lambda path: self.app.new_window(cwd=path),
            start_dir=start_directory(self.config),
        )
        self.layouts_page = RunningLayoutList(self)
        self.view_stack.add_titled_with_icon(self.files_page, "files", "Files",
                                             "folder-symbolic")
        self.view_stack.add_titled_with_icon(self.layouts_page, "layouts",
                                             "Layouts", "view-grid-symbolic")
        self.view_stack.set_visible_child_name(str(self.config.get("sidebar-page") or "files"))
        self.view_stack.connect("notify::visible-child-name",
                                lambda s, _p: self.config.set("sidebar-page", s.get_visible_child_name()))

        # two icon-only toggles instead of Adw.ViewSwitcher: the switcher's
        # labels need ~200px and the sidebar is much narrower than that
        page = str(self.config.get("sidebar-page") or "files")
        if page == "workspaces":
            page = "layouts"
        if page not in ("files", "layouts"):
            page = "files"
        self.view_stack.set_visible_child_name(page)

        self.page_toggle = Adw.ToggleGroup()
        self.page_toggle.add(Adw.Toggle(name="files", icon_name="folder-symbolic",
                                        tooltip="Files"))
        self.page_toggle.add(Adw.Toggle(name="layouts", icon_name="view-grid-symbolic",
                                        tooltip="Running layouts"))

        sidebar_header = Adw.HeaderBar()
        # the window buttons belong to the content header only; without this the
        # sidebar reserves ~96px for a second set and cannot get narrower than 245
        sidebar_header.set_show_end_title_buttons(False)
        sidebar_header.set_show_start_title_buttons(False)
        sidebar_header.set_title_widget(self.page_toggle)
        sidebar_header.pack_end(self._sidebar_menu_button())

        # set the toggle, *then* wire the two-way sync: Adw.ToggleGroup picks
        # its own default active toggle when it is created, and remembering
        # that as a preference would flip the sidebar on the next start
        self.page_toggle.set_active_name(page)
        self.page_toggle.connect(
            "notify::active-name",
            lambda group, _p: self.view_stack.set_visible_child_name(
                group.get_active_name() or "files"))
        self.view_stack.connect(
            "notify::visible-child-name",
            lambda stack, _p: (
                self.page_toggle.set_active_name(stack.get_visible_child_name()),
                self.config.set("sidebar-page", stack.get_visible_child_name())))

        new_here = Gtk.Button(icon_name="utilities-terminal-symbolic")
        new_here.set_tooltip_text("New terminal in this folder")
        new_here.set_action_name("win.new-tab-here")
        sidebar_header.pack_end(new_here)

        sidebar_view = Adw.ToolbarView()
        sidebar_view.add_css_class("grove-sidebar")
        sidebar_view.add_top_bar(sidebar_header)
        sidebar_view.set_content(self.view_stack)
        self.sidebar_view = sidebar_view

        # One horizontal Gtk.Paned does the whole job: its divider is draggable
        # with the mouse (Adw.OverlaySplitView has no resize gesture), and with
        # resize-start-child off the sidebar keeps its pixel width when the
        # window grows - extra space goes to the terminals.
        self.paned = Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL)
        self.paned.add_css_class("grove-split")
        self.paned.set_wide_handle(False)
        self.paned.set_resize_start_child(False)
        self.paned.set_shrink_start_child(False)
        self.paned.set_resize_end_child(True)
        self.paned.set_shrink_end_child(True)
        self.paned.set_end_child(content_view)
        self.paned.set_start_child(sidebar_view)
        self.paned.connect("notify::position", self._sidebar_position_changed)
        self.paned.connect("notify::width", self._reassert_sidebar_width)
        self.paned.connect("map", self._on_paned_map)

        # only a real divider drag should be remembered: GTK also moves the
        # position by itself during layout, and that is not a preference
        self._dragging_sidebar = False
        drag = Gtk.GestureDrag()
        drag.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        drag.connect("drag-begin", self._sidebar_drag_begin)
        drag.connect("drag-end", self._sidebar_drag_end)
        drag.connect("cancel", self._sidebar_drag_end)
        self.paned.add_controller(drag)

        self.sidebar_visible = bool(self.config.get("show-sidebar"))
        self.sidebar_toggle.set_active(self.sidebar_visible)
        self.sidebar_toggle.connect("toggled", self._sidebar_toggled)
        if not self.sidebar_visible:
            self.paned.set_start_child(None)

        root = Adw.ToolbarView()
        root.set_content(self.paned)
        self.set_content(root)

        style = Adw.StyleManager.get_default()
        style.connect("notify::dark", lambda *_a: self.apply_settings("theme"))

    # -- sidebar ---------------------------------------------------------
    def _sidebar_toggled(self, button):
        self.show_sidebar(button.get_active())

    def show_sidebar(self, visible: bool, persist: bool = True):
        visible = bool(visible)
        if visible and self.paned.get_start_child() is None:
            self.paned.set_start_child(self.sidebar_view)
            self._apply_sidebar_width()
        elif not visible and self.paned.get_start_child() is not None:
            self.paned.set_start_child(None)
        self.sidebar_visible = visible
        if persist:
            self.config.set("show-sidebar", visible)
        if self.sidebar_toggle.get_active() != visible:
            self.sidebar_toggle.set_active(visible)

    def _on_paned_map(self, *_args):
        # the allocation only exists once the paned is mapped, and GTK adjusts
        # the position once more while it lays the children out
        self._apply_sidebar_width()
        self._sidebar_ready = True
        GLib.idle_add(self._settle_sidebar_width)
        GLib.timeout_add(120, self._settle_sidebar_width_once)

    def _settle_sidebar_width(self):
        self._apply_sidebar_width()
        return GLib.SOURCE_REMOVE

    def _settle_sidebar_width_once(self):
        if not self._dragging_sidebar:
            self._apply_sidebar_width()
        return GLib.SOURCE_REMOVE

    def _reassert_sidebar_width(self, *_args):
        """Keep the sidebar at its pixel width when the window is resized, but
        never fight a divider drag."""
        if self._dragging_sidebar or self._setting_position or not self._sidebar_ready:
            return
        if self.paned.get_start_child() is None:
            return
        if self.paned.get_position() != self._sidebar_width():
            self._apply_sidebar_width()

    def _sidebar_width(self) -> int:
        try:
            width = int(float(self.config.get("sidebar-width") or 173))
        except (TypeError, ValueError):
            width = 173
        return max(120, min(2000, width))

    def _apply_sidebar_width(self):
        if self.paned.get_start_child() is None:
            return
        position = self._sidebar_width()
        if self.paned.get_position() == position:
            return
        self._setting_position = True
        self.paned.set_position(position)
        GLib.idle_add(self._clear_setting_position)

    def _clear_setting_position(self):
        self._setting_position = False
        return GLib.SOURCE_REMOVE

    def _sidebar_drag_begin(self, *_args):
        self._dragging_sidebar = True

    def _sidebar_drag_end(self, *_args):
        self._dragging_sidebar = False
        # flush the width that was kept in memory during the drag
        try:
            self.config.save()
        except OSError:
            pass

    def _sidebar_position_changed(self, paned, _param):
        if (not self._sidebar_ready or self._setting_position
                or not self._dragging_sidebar):
            return
        position = paned.get_position()
        if position > 60 and paned.get_start_child() is not None:
            self.config.set("sidebar-width", position, save=False)

    def set_sidebar_width(self, px: int):
        px = max(120, int(px))
        self.config.set("sidebar-width", px)
        if not self.sidebar_visible:
            self.show_sidebar(True)
        self._apply_sidebar_width()

    def set_sidebar_ratio(self, ratio: float):
        width = self.get_width() or self.get_default_size()[0] or 1150
        self.set_sidebar_width(int(width * ratio))

    def _split_menu(self) -> Gio.Menu:
        menu = Gio.Menu()
        menu.append("Split Right", "win.split-right")
        menu.append("Split Down", "win.split-down")
        menu.append("Close Pane", "win.close-tab")
        return menu

    def _main_menu(self) -> Gio.Menu:
        menu = Gio.Menu()
        section = Gio.Menu()
        section.append("New Tab", "win.new-tab")
        section.append("New Window", "win.new-window")
        section.append("Save Layout as Workspace…", "win.save-workspace")
        menu.append_section(None, section)
        section = Gio.Menu()
        section.append("Open Layout File…", "win.layout-open")
        section.append("New Layout", "win.layout-new")
        section.append("Save Layout to File…", "win.layout-save")
        section.append("Edit This Layout…", "win.layout-edit")
        section.append("Close This Layout", "win.layout-close")
        menu.append_section(None, section)
        section = Gio.Menu()
        section.append("Copy", "win.copy")
        section.append("Paste", "win.paste")
        section.append("Preferences", "win.preferences")
        section.append("Keyboard Shortcuts", "win.shortcuts")
        section.append("About Grove", "win.about")
        menu.append_section(None, section)
        return menu

    def _sidebar_menu_button(self) -> Gtk.MenuButton:
        menu = Gio.Menu()
        section = Gio.Menu()
        section.append("New Terminal Here", "win.new-tab-here")
        section.append("New Window Here", "win.new-window-here")
        section.append("Parent Folder", "win.dir-up")
        section.append("Home", "win.dir-home")
        section.append("Show Hidden Folders", "win.toggle-hidden")
        menu.append_section(None, section)
        widths = Gio.Menu()
        widths.append("Sidebar: 1/3 of the window", "win.sidebar-third")
        widths.append("Sidebar: 2/3 of the window", "win.sidebar-two-thirds")
        widths.append("Sidebar: narrow (173 px)", "win.sidebar-narrow")
        menu.append_section(None, widths)
        layouts_menu = Gio.Menu()
        layouts_menu.append("Show Running Layouts", "win.layouts-page")
        layouts_menu.append("New Layout", "win.layout-new")
        menu.append_section(None, layouts_menu)
        button = Gtk.MenuButton(icon_name="view-more-symbolic")
        button.set_tooltip_text("Sidebar actions")
        button.set_menu_model(menu)
        return button

    # -- actions ---------------------------------------------------------
    def _install_actions(self):
        simple = {
            "new-tab": lambda *_: self.open_tab(),
            "new-window": lambda *_: self.app.new_window(),
            "close-tab": lambda *_: self.close_focused(),
            "split-right": lambda *_: self.split(Gtk.Orientation.HORIZONTAL),
            "split-down": lambda *_: self.split(Gtk.Orientation.VERTICAL),
            "pane-next": lambda *_: self.focus_pane(1),
            "pane-prev": lambda *_: self.focus_pane(-1),
            "tab-next": lambda *_: self.cycle_tab(1),
            "tab-prev": lambda *_: self.cycle_tab(-1),
            "copy": lambda *_: self._with_terminal(lambda t: t.copy_text()),
            "paste": lambda *_: self._with_terminal(lambda t: t.paste_text()),
            "zoom-in": lambda *_: self.zoom(0.1),
            "zoom-out": lambda *_: self.zoom(-0.1),
            "zoom-reset": lambda *_: self.zoom(None),
            "toggle-sidebar": lambda *_: self.show_sidebar(not self.sidebar_visible),
            "save-workspace": lambda *_: self.action_save_workspace(),
            "layout-open": lambda *_: self.open_layout_action(),
            "layout-save": lambda *_: self.save_layout_as(),
            "layout-edit": lambda *_: self.edit_current_layout(),
            "layout-new": lambda *_: self.new_empty_layout(),
            "layout-close": lambda *_: (self.close_layout(self.active_layout)
                                        if self.active_layout else None),
            "layout-next": lambda *_: self.cycle_layout(1),
            "layout-prev": lambda *_: self.cycle_layout(-1),
            "layouts-page": lambda *_: self.view_stack.set_visible_child_name("layouts"),
            "preferences": lambda *_: Preferences(self.config, self.app.apply_settings).present(self),
            "shortcuts": lambda *_: self.show_shortcuts(),
            "about": lambda *_: self.show_about(),
            "focus-files": lambda *_: self.view_stack.set_visible_child_name("files"),
            "dir-up": lambda *_: self.files_page.go_up(),
            "dir-home": lambda *_: self.files_page.go_home(),
            "new-tab-here": lambda *_: self.open_tab(cwd=self.files_page.current_folder()),
            "new-window-here": lambda *_: self.app.new_window(
                cwd=self.files_page.current_folder()),
            "toggle-hidden": lambda *_: self.files_page.show_hidden_button.set_active(
                not self.files_page.show_hidden_button.get_active()),
            "sidebar-third": lambda *_: self.set_sidebar_ratio(1 / 3),
            "sidebar-two-thirds": lambda *_: self.set_sidebar_ratio(2 / 3),
            "sidebar-narrow": lambda *_: self.set_sidebar_width(173),
            "close-window": lambda *_: self.close(),
        }
        for name, callback in simple.items():
            action = Gio.SimpleAction.new(name, None)
            action.connect("activate", callback)
            self.add_action(action)

        open_workspace = Gio.SimpleAction.new("open-workspace", GLib.VariantType.new("s"))
        open_workspace.connect(
            "activate", lambda _a, param: self.open_workspace(param.get_string()))
        self.add_action(open_workspace)

    def _install_accels(self):
        for name, combos in ACCELS.items():
            self.app.set_accels_for_action(f"win.{name}", combos)

    # -- terminals and tabs ----------------------------------------------
    def _make_terminal(self, layout: dict) -> Terminal:
        raw_cwd = layout.get("cwd") or start_directory(self.config)
        cwd = os.path.expandvars(os.path.expanduser(str(raw_cwd)))
        return Terminal(
            self.config,
            cwd=cwd if os.path.isdir(cwd) else str(Path.home()),
            command=layout.get("command") or "",
            mode=layout.get("mode") or "run",
            terminal_id=layout.get("id") or "",
            theme_override=layout.get("theme") or "",
            on_title=self._terminal_title_changed,
            on_exit=self._terminal_exited,
            on_bell=self._terminal_belled,
            on_meta=self._edit_terminal_meta,
        )

    def new_pane_terminal(self, cwd: str | None = None, command: str = "") -> Terminal:
        return self._make_terminal({"cwd": cwd or self._focused_cwd(), "command": command})

    def _focused_cwd(self) -> str:
        page = self.tab_view.get_selected_page()
        if page is not None:
            group = page.get_child()
            cwd = group.cwd()
            if cwd:
                return cwd
        return start_directory(self.config)

    def open_tab(self, cwd: str | None = None, command: str = "", select: bool = True,
                 into: RunningLayout | None = None):
        layout = into or self.active_layout or self.add_layout("Layout")
        group = PaneGroup()
        terminal = self.new_pane_terminal(cwd, command)
        group.attach_first(terminal)
        page = layout.tab_view.append(group)
        group.on_pane_focus = lambda _t, g=group, p=page: self._label_page(p, g)
        self._label_page(page, group)
        if select:
            layout.tab_view.set_selected_page(page)
        terminal.spawn()
        self.layouts_page.refresh_rows()
        return page

    def open_layout(self, tree: dict, select: bool = True, title: str | None = None,
                    into: RunningLayout | None = None):
        layout = into or self.active_layout or self.add_layout("Layout")
        group = PaneGroup()
        widget = build_tree(tree, self._make_terminal)
        if widget is None:
            widget = self._make_terminal({"cwd": None, "command": ""})
        group.set_child(widget)
        group.adopt()
        page = layout.tab_view.append(group)
        group.on_pane_focus = lambda _t, g=group, p=page: self._label_page(p, g)
        self._label_page(page, group)
        if title:
            page.fixed_title = title
            page.set_title(title)
        if select:
            layout.tab_view.set_selected_page(page)
        for terminal in group.terminals():
            terminal.spawn()
        return page

    # -- layout documents ----------------------------------------------
    def snapshot_layout(self, layout: RunningLayout) -> dict:
        """Build a layout document from one layout's current tabs/panes."""
        tabs: list = []
        titles: list = []
        for page in layout.pages():
            group = page.get_child()
            if isinstance(group, PaneGroup):
                tree = group.serialize()
                if tree:
                    tabs.append(tree)
                    titles.append(getattr(page, "fixed_title", None))
        document = layouts.document_from_state(
            layout.name, tabs, commands="ask",
            size=self.get_default_size(), sidebar=self._sidebar_width())
        for index, title in enumerate(titles):
            if title and index < len(document["tabs"]):
                document["tabs"][index]["title"] = title
        return document

    def document_snapshot(self, name: str = "layout", commands: str = "ask") -> dict:
        layout = self.active_layout
        document = self.snapshot_layout(layout) if layout is not None else layouts.document_from_state(name, [])
        document["name"] = name
        document["commands"] = commands if commands in layouts.MODES else "ask"
        return document

    def load_document(self, document: dict, mode: str | None = None,
                      name: str | None = None, path: str | None = None) -> RunningLayout:
        """Add the layout as a *new running layout* and show it. The layouts that
        are already open keep their terminals running in the background.

        With no mode (or "ask") the terminals open as plain shells and the
        commands stay pending: the user is asked run / type / nothing when the
        layout is clicked in the sidebar."""
        doc = layouts.normalise(document)
        resolved = layouts.state_from_document(doc, None if mode in (None, "ask") else mode)
        pending = mode in (None, "ask") and layouts.has_commands(doc)
        state = resolved
        if pending:
            # same tree, but the terminals are told not to run anything yet
            state = copy.deepcopy(resolved)
            _mark_pending(state["tabs"])
        if doc.get("window") is not None:
            size = state.get("size") or [1150, 740]
            self.set_default_size(int(size[0]), int(size[1]))
        sidebar = state.get("sidebar")
        if sidebar:
            self.set_sidebar_width(int(sidebar))

        layout = self.add_layout(name or doc.get("name") or "layout",
                                 path=path, document=doc)
        titles = [tab.get("title") for tab in doc["tabs"]]
        for index, tree in enumerate(state["tabs"]):
            self.open_layout(tree, select=index == 0,
                             title=titles[index] if index < len(titles) else None,
                             into=layout)
        if pending:
            wanted = [node.get("mode") or "run"
                      for tab in resolved["tabs"] for node in _terminal_nodes(tab)]
            layout.pending = [
                {"terminal": terminal, "command": terminal.command,
                 "mode": wanted[index] if index < len(wanted) else "run"}
                for index, terminal in enumerate(layout.terminals()) if terminal.command
            ]
        self.view_stack.set_visible_child_name("layouts")
        self.layouts_page.refresh()
        if layout.pending and layout is self.active_layout:
            GLib.idle_add(self._ask_pending_commands, layout)
        return layout

    def open_layout_action(self):
        dialog = Gtk.FileDialog(title="Open layout")
        dialog.set_initial_folder(Gio.File.new_for_path(str(layouts.default_dir())))
        dialog.open(self, None, self._layout_file_chosen)

    def _layout_file_chosen(self, dialog, result):
        try:
            file = dialog.open_finish(result)
        except GLib.Error:
            return
        if file is None or file.get_path() is None:
            return
        try:
            document = layouts.read_file(file.get_path())
        except layouts.LayoutError as exc:
            self._show_layout_error(str(exc))
            return
        self._pending_layout_path = file.get_path()
        self._ask_layout_mode(document)

    def _ask_layout_mode(self, document: dict):
        name = document.get("name") or "layout"
        commands = layouts.has_commands(document)
        dialog = Adw.AlertDialog(
            heading=f"Add “{name}” to this window?",
            body=("It joins the running layouts in the sidebar; the other layouts keep "
                  "running. " + ("Its commands are asked about when you open it." if commands
                                 else "It has no commands.")))
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("window", "New Window")
        dialog.add_response("edit", "Edit First")
        dialog.add_response("add", "Add to Window")
        dialog.set_response_appearance("add", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("add")
        dialog.set_close_response("cancel")

        def respond(_dialog, response):
            if response == "edit":
                self.edit_document(document)
            elif response == "window":
                window = self.app.new_window(empty=True)
                window.load_document(document, None,
                                     path=getattr(self, "_pending_layout_path", None))
            elif response == "add":
                self.load_document(document, None,
                                   path=getattr(self, "_pending_layout_path", None))

        dialog.connect("response", respond)
        dialog.present(self)

    def _apply_document(self, document: dict, mode: str, path: str | None = None):
        self.load_document(document, mode, path=path)

    def open_layouts_here(self, document: dict, mode: str, path: str | None = None):
        self.load_document(document, mode, path=path)

    def save_layout_as(self, layout: RunningLayout | None = None):
        # the row's three-dots menu passes its own layout; the main menu does
        # not, so it falls back to the active one
        self._pending_save_layout = layout or self.active_layout
        dialog = Gtk.FileDialog(title="Save layout as")
        name = (self.config.get("last-layout") or "layout").replace(" ", "-")
        dialog.set_initial_name(f"{name}.json")
        dialog.set_initial_folder(Gio.File.new_for_path(str(layouts.default_dir())))
        dialog.save(self, None, self._layout_save_chosen)

    def _layout_save_chosen(self, dialog, result):
        try:
            file = dialog.save_finish(result)
        except GLib.Error:
            return
        if file is None or file.get_path() is None:
            return
        path = file.get_path()
        name = Path(path).stem
        target = getattr(self, "_pending_save_layout", None) or self.active_layout
        try:
            snapshot = self.snapshot_layout(target) if target is not None else self.document_snapshot(name)
            snapshot["name"] = name
            layouts.write_file(path, snapshot)
        except OSError as exc:
            self._show_layout_error(f"cannot write {path}: {exc}")
            return
        self.config.set("last-layout", name)

    def edit_current_layout(self):
        if self.active_layout is not None:
            self.edit_layout(self.active_layout)
        else:
            self.edit_document(self.document_snapshot(self.config.get("last-layout") or "layout"))

    def edit_layout(self, layout: RunningLayout):
        """Open the given layout (active or in the background) in the editor."""
        document = self.snapshot_layout(layout)
        document["name"] = layout.name
        self.edit_document(document)

    def edit_document(self, document: dict):
        from .editor import LayoutEditor

        LayoutEditor(self, document, on_apply=self._editor_applied,
                     config=self.config).present()

    def _editor_applied(self, document: dict, mode: str):
        self._apply_document(document, mode)

    def _ask_pending_commands(self, layout: RunningLayout):
        """A layout just got clicked and still has undecided commands."""
        if layout.pending is None or not layout.pending or self._command_dialog:
            return GLib.SOURCE_REMOVE
        if layout is not self.active_layout:
            return GLib.SOURCE_REMOVE
        described = layout.pending_descriptions()
        shown = "\n".join(f"    {index + 1}. {text}"
                          for index, text in enumerate(described[:6]))
        if len(described) > 6:
            shown += f"\n    … and {len(described) - 6} more"
        count = len(described)
        dialog = Adw.AlertDialog(
            heading=f"Commands in “{layout.name}”",
            body=f"{count} command" + ("s are" if count != 1 else " is")
                 + f" written in this layout:\n\n{shown}\n\n"
                   "Run them, type them at the prompt without pressing Enter, or just "
                   "leave the shells alone.")
        dialog.add_response("later", "Later")
        dialog.add_response("skip", "Just Shells")
        dialog.add_response("type", "Type All")
        dialog.add_response("run", "Run All")
        dialog.add_response("as-written", "As Written")
        dialog.set_response_appearance("as-written", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("as-written")
        dialog.set_close_response("later")
        self._command_dialog = dialog

        def respond(_dialog, response):
            self._command_dialog = None
            if response in ("as-written", "run", "type", "skip"):
                layout.resolve_pending(response)

        dialog.connect("response", respond)
        dialog.present(self)
        return GLib.SOURCE_REMOVE

    def _show_layout_error(self, message: str):
        dialog = Adw.AlertDialog(heading="Layout problem", body=message)
        dialog.add_response("ok", "OK")
        dialog.present(self)

    def _label_page(self, page, group: PaneGroup):
        terminal = group.focused_terminal()
        # a title written in a layout document wins over the shell's own title
        fixed = getattr(page, "fixed_title", None)
        base = fixed or (terminal.get_tab_title() if terminal else "") or "Terminal"
        # show which terminal is focused: "tab title | web" when it has an id
        alias = getattr(terminal, "terminal_id", "") if terminal else ""
        title = f"{base} | {alias}" if alias else base
        page.set_title(title)
        cwd = group.cwd()
        if cwd:
            page.set_tooltip(cwd)
        if page is self.tab_view.get_selected_page():
            self.set_title(f"{title} — {APP_NAME}")
            home = str(Path.home())
            pretty = cwd or ""
            if pretty.startswith(home):
                pretty = "~" + pretty[len(home):]
            self.set_tooltip_text(pretty or None)

    def split(self, orientation: Gtk.Orientation):
        page = self.tab_view.get_selected_page()
        if page is None:
            return
        group: PaneGroup = page.get_child()
        terminal = group.focused_terminal()
        if terminal is None:
            return
        fresh = self.new_pane_terminal(terminal.get_cwd())
        group.attach_split(terminal, orientation, fresh)
        fresh.spawn()
        self._label_page(page, group)

    def close_focused(self):
        page = self.tab_view.get_selected_page()
        if page is None:
            return
        group: PaneGroup = page.get_child()
        terminal = group.focused_terminal()
        if terminal is None:
            self.tab_view.close_page(page)
            return
        if len(group.terminals()) > 1:
            if group.close_terminal(terminal):
                self.tab_view.close_page(page)
        else:
            self.tab_view.close_page(page)

    def focus_pane(self, delta: int):
        page = self.tab_view.get_selected_page()
        if page is not None:
            page.get_child().focus_step(delta)

    def cycle_tab(self, delta: int):
        n = self.tab_view.get_n_pages()
        if n < 2:
            return
        index = self.tab_view.get_page_position(self.tab_view.get_selected_page())
        self.tab_view.set_selected_page(self.tab_view.get_nth_page((index + delta) % n))

    def _with_terminal(self, callback):
        page = self.tab_view.get_selected_page()
        if page is None:
            return
        terminal = page.get_child().focused_terminal()
        if terminal is not None:
            callback(terminal)

    def _terminal_title_changed(self, terminal, _title):
        found = self._page_of(terminal)
        if found is not None:
            _layout, page = found
            self._label_page(page, page.get_child())

    def _terminal_belled(self, terminal):
        """Fire when a terminal rings: mark its layout if it is in the background."""
        found = self._page_of(terminal)
        if found is None:
            return
        layout, _page = found
        if layout is not self.active_layout and not layout.attention:
            layout.attention = True
            self.layouts_page.refresh_rows()

    # -- terminal identity (id / theme) ---------------------------------
    def find_terminal(self, terminal_id: str):
        """Locate (layout, page, terminal) by alias, across all layouts."""
        for layout in self.layouts:
            for page in layout.pages():
                group = page.get_child()
                if isinstance(group, PaneGroup):
                    for terminal in group.terminals():
                        if terminal.terminal_id == terminal_id:
                            return layout, page, terminal
        return None

    def focus_terminal_id(self, terminal_id: str) -> bool:
        """Show the layout/tab/pane holding the alias and grab focus (CLI)."""
        found = self.find_terminal(terminal_id)
        if found is None:
            return False
        layout, page, terminal = found
        self.activate_layout(layout)
        layout.tab_view.set_selected_page(page)
        GLib.idle_add(lambda: (terminal.grab_focus(), False)[1])
        return True

    def type_terminal_id(self, terminal_id: str, text: str, press_enter: bool = False) -> bool:
        """Focus the alias and feed it text (CLI --type/--send)."""
        found = self.find_terminal(terminal_id)
        if found is None:
            return False
        layout, page, terminal = found
        self.activate_layout(layout)
        layout.tab_view.set_selected_page(page)
        GLib.idle_add(lambda: (terminal.grab_focus(), False)[1])
        payload = text + ("\n" if press_enter else "")
        if terminal._child_pid > 0:
            terminal.feed_child(payload.encode("utf-8"))
        else:
            terminal.pending_text = payload
            GLib.timeout_add(650, terminal._write_pending_text)
        return True

    def _edit_terminal_meta(self, terminal):
        """Right-click quick edit: alias + theme for one terminal."""
        from .themes import ORDER as THEME_ORDER, names as theme_names
        dialog = Adw.AlertDialog(
            heading=f"Terminal {terminal.terminal_id or '(no id)'}",
            body="Give it an id so tools and agents can address it directly "
                 "(e.g. web, t1), and pick a theme for this terminal only.")
        id_row = Gtk.Entry()
        id_row.set_text(terminal.terminal_id)
        id_row.set_placeholder_text("e.g. web")
        theme_labels = ["Inherit window theme"] + theme_names()
        theme_values = [""] + list(THEME_ORDER)
        current = theme_values.index(terminal.theme_override) \
            if terminal.theme_override in theme_values else 0
        theme_combo = Gtk.DropDown.new_from_strings(theme_labels)
        theme_combo.set_selected(current)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        box.append(Gtk.Label(label="Terminal id", xalign=0))
        box.append(id_row)
        box.append(Gtk.Label(label="Theme", xalign=0))
        box.append(theme_combo)
        dialog.set_extra_child(box)
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("save", "Save")
        dialog.set_response_appearance("save", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("save")

        def respond(_dialog, response):
            if response != "save":
                return
            new_id = id_row.get_text().strip()
            if new_id and new_id != terminal.terminal_id:
                existing = self.find_terminal(new_id)
                if existing is not None and existing[2] is not terminal:
                    self._show_layout_error(f"id {new_id!r} is already used in this window.")
                    return
            new_theme = theme_values[theme_combo.get_selected()]
            terminal.set_meta(new_id, new_theme)
            found = self._page_of(terminal)
            if found is not None:
                _layout, page = found
                self._label_page(page, page.get_child())

        dialog.connect("response", respond)
        dialog.present(self)

    def _terminal_exited(self, terminal):
        # Never touch the widget tree from inside VTE's signal: the child-exited
        # handler runs while VTE is tearing its own state down, and reparenting
        # or closing there is what made "exit" crash.
        if not self.config.get("close-on-exit", True):
            return
        GLib.idle_add(self._close_exited_terminal, terminal)

    def _close_exited_terminal(self, terminal):
        found = self._page_of(terminal)
        if found is None or self._closing:
            return GLib.SOURCE_REMOVE
        layout, page = found
        group = page.get_child()
        if isinstance(group, PaneGroup):
            empty = group.close_terminal(terminal)
            if empty:
                layout.tab_view.close_page(page)
        self.layouts_page.refresh_rows()
        return GLib.SOURCE_REMOVE

    def _page_of(self, terminal):
        """Find (layout, page) for a terminal — it may live in a hidden layout."""
        for layout in self.layouts:
            for page in layout.pages():
                group = page.get_child()
                if isinstance(group, PaneGroup) and terminal in group.terminals():
                    return layout, page
        return None

    def _selected_page_changed(self, tab_view, _param):
        page = tab_view.get_selected_page()
        if page is not None:
            self._label_page(page, page.get_child())
        if self.active_layout is not None and tab_view is self.active_layout.tab_view:
            self.layouts_page.refresh_rows()

    def _close_page(self, _tab_view, page):
        group: PaneGroup = page.get_child()
        if not isinstance(group, PaneGroup):
            return False
        if not self.config.get("confirm-close"):
            return False
        busy = [t for t in group.terminals() if t.is_busy()]
        if not busy:
            return False
        self._confirm_close(page, len(busy))
        return True

    def _confirm_close(self, page, count):
        dialog = Adw.AlertDialog(
            heading="Close this tab?",
            body=f"{count} terminal{'s' if count != 1 else ''} still running a command.")
        dialog.add_response("cancel", "Keep Open")
        dialog.add_response("close", "Close Anyway")
        dialog.set_response_appearance("close", Adw.ResponseAppearance.DESTRUCTIVE)
        dialog.set_default_response("cancel")
        dialog.connect("response", lambda _d, response:
                       self._force_close(page) if response == "close" else None)
        dialog.present(self)

    def _layout_of_page(self, page):
        for layout in self.layouts:
            if page in layout.pages():
                return layout
        return None

    def _force_close(self, page):
        group: PaneGroup = page.get_child()
        if isinstance(group, PaneGroup):
            for terminal in group.terminals():
                terminal.close_pty()
        layout = self._layout_of_page(page)
        if layout is not None:
            layout.tab_view.close_page(page)

    def _page_detached(self, tab_view, page, _position):
        group = page.get_child()
        if isinstance(group, PaneGroup):
            for terminal in group.terminals():
                terminal.close_pty()
        GLib.idle_add(self._drop_empty_layout, tab_view)

    def _drop_empty_layout(self, tab_view):
        if self._removing_layout:
            return GLib.SOURCE_REMOVE
        for layout in list(self.layouts):
            if layout.tab_view is tab_view and layout.tab_view.get_n_pages() == 0:
                self.remove_layout(layout, close_terminals=False)
                break
        return GLib.SOURCE_REMOVE

    # -- zoom ------------------------------------------------------------
    def zoom(self, delta):
        current = float(self.config.get("font-scale") or 1.0)
        if delta is None:
            new = 1.0
        else:
            new = max(0.5, min(3.0, round(current + delta, 2)))
        self.config.set("font-scale", new)
        self.app.apply_settings("font-scale")

    # -- workspaces ------------------------------------------------------
    def serialize(self) -> dict:
        width, height = self.get_default_size()
        entries = []
        active = 0
        for layout in self.layouts:
            tabs = []
            titles = []
            for page in layout.pages():
                group = page.get_child()
                if isinstance(group, PaneGroup):
                    tree = group.serialize()
                    if tree:
                        tabs.append(tree)
                        titles.append(getattr(page, "fixed_title", None))
            document = layouts.document_from_state(
                layout.name, tabs, commands="ask",
                size=(width, height), sidebar=self._sidebar_width())
            for index, title in enumerate(titles):
                if title and index < len(document["tabs"]):
                    document["tabs"][index]["title"] = title
            entries.append({"name": layout.name, "path": layout.path,
                            "document": document})
            if layout is self.active_layout:
                active = len(entries) - 1
        return {"layouts": entries, "active": active,
                "size": [width, height], "sidebar": self._sidebar_width()}

    def restore_session(self, state: dict):
        size = state.get("size") or [1150, 740]
        try:
            self.set_default_size(int(size[0]), int(size[1]))
        except (TypeError, ValueError, IndexError):
            pass
        if state.get("sidebar"):
            self.set_sidebar_width(int(state["sidebar"]))

        entries = state.get("layouts")
        if entries:
            for entry in entries:
                document = entry.get("document") or {}
                if not layouts.has_commands(document):
                    self.load_document(document, "skip", name=entry.get("name"),
                                       path=entry.get("path"))
                else:
                    self.load_document(document, None, name=entry.get("name"),
                                       path=entry.get("path"))
            active = int(state.get("active") or 0)
            if 0 <= active < len(self.layouts):
                self.activate_layout(self.layouts[active])
            return

        # older sessions were a flat list of tabs
        layout = self.add_layout("Session")
        for tree in state.get("tabs") or []:
            self.open_layout(tree, select=False, into=layout)
        if layout.tab_view.get_n_pages():
            layout.tab_view.set_selected_page(layout.tab_view.get_nth_page(0))
        else:
            self.open_tab(into=layout)

    def action_save_workspace(self):
        # workspaces store pane trees (session shape); collect them from the
        # active layout only, matching what open_workspace expects
        layout = self.active_layout
        if layout is None:
            return
        tabs = []
        for page in layout.pages():
            group = page.get_child()
            if isinstance(group, PaneGroup):
                tree = group.serialize()
                if tree:
                    tabs.append(tree)
        if not tabs:
            return
        self._ask_name("Save layout as workspace",
                       "Tabs, panes, folders and commands are saved together.",
                       on_done=lambda name: self._store_workspace(name, tabs))

    def _store_workspace(self, name, tabs):
        self.config.save_workspace(name, tabs)
        self.layouts_page.refresh()
        self.view_stack.set_visible_child_name("layouts")

    def open_workspace(self, name, in_new_window=False):
        entry = self.config.workspaces.get(name) or {}
        tabs = entry.get("tabs") or ([entry["tree"]] if entry.get("tree") else [])
        if not tabs:
            return
        # "ask" + mode None => commands stay pending until the user decides,
        # exactly like opening a layout file (never run by surprise)
        document = {
            "format": "grove-layout", "version": 1, "name": name, "commands": "ask",
            "tabs": [{"title": f"tab {index + 1}", "layout": tree}
                     for index, tree in enumerate(tabs)],
        }
        window = self.app.new_window(empty=True) if in_new_window else self
        window.load_document(document, None, name=name)

    def _delete_workspace(self, name):
        self.config.delete_workspace(name)
        self.layouts_page.refresh()

    def _ask_name(self, heading, body, on_done):
        dialog = Adw.AlertDialog(heading=heading, body=body)
        entry = Gtk.Entry(placeholder_text="e.g. dev-web")
        entry.set_margin_top(6)
        dialog.set_extra_child(entry)
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("save", "Save")
        dialog.set_response_appearance("save", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("save")
        dialog.set_close_response("cancel")

        def respond(_dialog, response):
            if response != "save":
                return
            name = entry.get_text().strip()
            if name:
                on_done(name)

        dialog.connect("response", respond)
        dialog.present(self)

    # -- apply settings --------------------------------------------------
    def apply_settings(self, changed: str = ""):
        if changed in ("opacity", ""):
            self.set_opacity(float(self.config.get("opacity") or 1.0))
        if changed in ("show-sidebar", ""):
            self.show_sidebar(bool(self.config.get("show-sidebar")), persist=False)
        if changed in ("sidebar-width", ""):
            self._apply_sidebar_width()
        if changed in ("show-hidden", ""):
            self.files_page.load(self.files_page.current_folder())
        for layout in self.layouts:
            for terminal in layout.terminals():
                terminal.apply_config()

    # -- dialogs ---------------------------------------------------------
    def show_shortcuts(self):
        dialog = Adw.PreferencesDialog(title="Keyboard Shortcuts")
        for title, rows in SHORTCUTS:
            page = Adw.PreferencesPage()
            group = Adw.PreferencesGroup(title=title)
            page.add(group)
            for label, accel in rows:
                row = Adw.ActionRow(title=label)
                keycap = Gtk.Label(label=accel)
                keycap.add_css_class("keycap")
                keycap.add_css_class("dim-label")
                keycap.set_valign(Gtk.Align.CENTER)
                row.add_suffix(keycap)
                group.add(row)
            dialog.add(page)
        dialog.present(self)

    def show_about(self):
        about = Adw.AboutDialog(
            application_name=f"{APP_NAME} — terminals and workspaces",
            application_icon="utilities-terminal",
            version=VERSION,
            developer_name="built together with pi",
            comments="A GNOME Console-like terminal with a folder browser, saved "
                     "layouts, panes and a preferences dialog that writes plain JSON.",
            license_type=Gtk.License.MIT_X11,
        )
        about.present(self)
