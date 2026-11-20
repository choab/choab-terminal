"""Sidebar pages: a file browser and the saved workspaces."""

from __future__ import annotations

import os
from pathlib import Path

from gi.repository import Gdk, Gio, GLib, GObject, Gtk, Pango

from .config import Config, workspace_summary


class FileRow(GObject.Object):
    __gtype_name__ = "GroveFileRow"

    name = GObject.Property(type=str, default="")
    path = GObject.Property(type=str, default="")
    icon = GObject.Property(type=str, default="folder-symbolic")
    is_dir = GObject.Property(type=bool, default=True)

    def __init__(self, name: str, path: str, icon: str, is_dir: bool):
        super().__init__()
        self.name = name
        self.path = path
        self.icon = icon
        self.is_dir = is_dir


class FileBrowser(Gtk.Box):
    """A compact folder browser: click a folder to walk in, press its terminal
    button (or right-click) to start a shell there."""

    MAX_ENTRIES = 4000

    def __init__(self, config: Config, on_terminal, on_new_window, start_dir: str):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.config = config
        self.on_terminal = on_terminal
        self.on_new_window = on_new_window
        self.path = str(Path(start_dir).expanduser())
        self._history: list[str] = []

        # path bar ------------------------------------------------------
        bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        bar.add_css_class("grove-pathbar")

        self.up_button = Gtk.Button(icon_name="go-up-symbolic")
        self.up_button.add_css_class("flat")
        self.up_button.set_tooltip_text("Parent folder")
        self.up_button.connect("clicked", lambda *_a: self.go_up())
        bar.append(self.up_button)

        self.crumbs = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.crumbs.set_hexpand(True)
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.EXTERNAL, Gtk.PolicyType.NEVER)
        scroller.set_child(self.crumbs)
        scroller.set_hexpand(True)
        bar.append(scroller)

        self.menu_button = Gtk.MenuButton(icon_name="view-more-symbolic")
        self.menu_button.add_css_class("flat")
        self.menu_button.set_tooltip_text("Folder options")
        self.menu_button.set_popover(self._folder_menu())
        bar.append(self.menu_button)
        self.append(bar)

        # listing -------------------------------------------------------
        self.store = Gio.ListStore(item_type=FileRow)
        self.selection = Gtk.SingleSelection(model=self.store)
        self.selection.set_autoselect(False)
        self.selection.set_can_unselect(True)

        factory = Gtk.SignalListItemFactory()
        factory.connect("setup", self._row_setup)
        factory.connect("bind", self._row_bind)

        self.list_view = Gtk.ListView(model=self.selection, factory=factory)
        self.list_view.add_css_class("grove-files")
        self.list_view.set_single_click_activate(False)
        self.list_view.connect("activate", self._row_activated)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_vexpand(True)
        scroll.set_child(self.list_view)
        self.append(scroll)

        self.empty = Gtk.Label(label="Empty folder")
        self.empty.add_css_class("dim-label")
        self.empty.add_css_class("grove-empty")
        self.empty.set_visible(False)
        self.append(self.empty)

        self.load(self.path)

    # -- folder menu -----------------------------------------------------
    def _folder_menu(self) -> Gtk.Popover:
        popover = Gtk.Popover()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.add_css_class("menu")

        def item(label, icon, callback):
            button = Gtk.Button()
            button.add_css_class("flat")
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name=icon))
            content.append(Gtk.Label(label=label, xalign=0))
            button.set_child(content)
            button.connect("clicked", lambda *_a: (popover.popdown(), callback()))
            box.append(button)

        item("New Terminal Here", "utilities-terminal-symbolic",
             lambda: self.on_terminal(self.path))
        item("New Window Here", "window-new-symbolic",
             lambda: self.on_new_window(self.path))
        item("Home", "go-home-symbolic", lambda: self.load(str(Path.home())))
        self.show_hidden_button = Gtk.CheckButton(label="Show hidden folders")
        self.show_hidden_button.set_margin_top(6)
        self.show_hidden_button.set_margin_bottom(6)
        self.show_hidden_button.set_margin_start(10)
        self.show_hidden_button.set_margin_end(10)
        self.show_hidden_button.set_active(bool(self.config.get("show-hidden")))
        self.show_hidden_button.connect("toggled", self._hidden_toggled)
        box.append(self.show_hidden_button)

        item("Open in File Manager", "folder-open-symbolic", self._open_in_file_manager)
        popover.set_child(box)
        return popover

    def _hidden_toggled(self, button):
        self.config.set("show-hidden", button.get_active())
        self.load(self.path)

    def _open_in_file_manager(self):
        try:
            Gio.AppInfo.launch_default_for_uri(Gio.File.new_for_path(self.path).get_uri(), None)
        except GLib.Error:
            pass

    # -- navigation ------------------------------------------------------
    def load(self, path: str):
        path = str(Path(path).expanduser())
        if not os.path.isdir(path):
            path = str(Path.home())
        if path != self.path:
            self._history.append(self.path)
        self.path = path
        self._rebuild_crumbs()

        show_hidden = bool(self.config.get("show-hidden"))
        rows = []
        try:
            enumerator = Gio.File.new_for_path(path).enumerate_children(
                "standard::name,standard::icon,standard::type",
                Gio.FileQueryInfoFlags.NONE, None)
        except GLib.Error:
            enumerator = None
        while enumerator is not None:
            try:
                info = enumerator.next_file(None)
            except GLib.Error:
                break
            if info is None:
                break
            name = info.get_name()
            if not show_hidden and name.startswith("."):
                continue
            is_dir = info.get_file_type() == Gio.FileType.DIRECTORY
            if not is_dir:
                continue  # one job: getting to a folder quickly
            icon = info.get_icon()
            icon_name = "folder-symbolic"
            if isinstance(icon, Gio.ThemedIcon):
                names = icon.get_names()
                if names:
                    icon_name = names[0]
            rows.append(FileRow(name, os.path.join(path, name), icon_name, True))
            if len(rows) >= self.MAX_ENTRIES:
                break
        rows.sort(key=lambda row: row.name.casefold())

        self.store.remove_all()
        for row in rows:
            self.store.append(row)
        self.empty.set_visible(not rows)
        self.list_view.set_visible(bool(rows))
        self.up_button.set_sensitive(path != "/")
        self.set_tooltip_text(path)

    def go_up(self):
        parent = str(Path(self.path).parent)
        if parent and parent != self.path:
            self.load(parent)

    def go_home(self):
        self.load(str(Path.home()))

    def current_folder(self) -> str:
        return self.path

    def _rebuild_crumbs(self):
        while (child := self.crumbs.get_first_child()) is not None:
            self.crumbs.remove(child)
        parts = Path(self.path).parts
        entries = []
        acc = Path(parts[0]) if parts else Path("/")
        for part in parts[1:]:
            acc = acc / part
            entries.append((part, str(acc)))
        if len(entries) > 3:
            entries = entries[:1] + [("…", None)] + entries[-2:]
        for part, target in entries:
            if target is None:
                ellipsis = Gtk.Label(label="…")
                ellipsis.add_css_class("dim-label")
                self.crumbs.append(ellipsis)
                continue
            button = Gtk.Button(label=part)
            button.add_css_class("flat")
            button.add_css_class("grove-crumb")
            button.connect("clicked", lambda *_a, t=target: self.load(t))
            self.crumbs.append(button)

    # -- rows ------------------------------------------------------------
    def _row_setup(self, _factory, list_item):
        box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        box.add_css_class("grove-file")
        icon = Gtk.Image()
        label = Gtk.Label(xalign=0)
        label.set_ellipsize(Pango.EllipsizeMode.END)
        label.set_hexpand(True)
        terminal = Gtk.Button(icon_name="utilities-terminal-symbolic")
        terminal.add_css_class("flat")
        terminal.add_css_class("grove-row-action")
        terminal.set_tooltip_text("New terminal in this folder")
        terminal.set_valign(Gtk.Align.CENTER)
        box.append(icon)
        box.append(label)
        box.append(terminal)
        list_item.set_child(box)

        right = Gtk.GestureClick()
        right.set_button(3)
        right.connect("pressed", self._row_right_click, list_item)
        box.add_controller(right)

    def _row_bind(self, _factory, list_item):
        row = list_item.get_item()
        box = list_item.get_child()
        icon = box.get_first_child()
        label = icon.get_next_sibling()
        terminal = box.get_last_child()
        icon.set_from_icon_name(row.icon)
        label.set_text(row.name)
        box.set_tooltip_text(row.path)
        handler = getattr(box, "terminal_handler", None)
        if handler is not None:
            terminal.disconnect(handler)
        box.terminal_handler = terminal.connect(
            "clicked", lambda *_a, p=row.path: self.on_terminal(p))

    def _row_activated(self, _view, position):
        row = self.store.get_item(position)
        if row is not None and row.is_dir:
            self.load(row.path)

    def _row_right_click(self, _gesture, _n, x, y, list_item):
        row = list_item.get_item()
        if row is None:
            return
        box_widget = list_item.get_child()
        popover = Gtk.Popover()
        menu = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        menu.add_css_class("menu")
        for label, icon_name, callback in (
            ("New Terminal Here", "utilities-terminal-symbolic",
             lambda: self.on_terminal(row.path)),
            ("New Window Here", "window-new-symbolic",
             lambda: self.on_new_window(row.path)),
            ("Go Into Folder", "go-next-symbolic", lambda: self.load(row.path)),
        ):
            button = Gtk.Button()
            button.add_css_class("flat")
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name=icon_name))
            content.append(Gtk.Label(label=label, xalign=0))
            button.set_child(content)
            button.connect("clicked", lambda *_a, p=popover, cb=callback:
                           (p.popdown(), cb()))
            menu.append(button)
        popover.set_child(menu)
        popover.set_parent(box_widget)
        rect = Gdk.Rectangle()
        rect.x, rect.y, rect.width, rect.height = int(x), int(y), 1, 1
        popover.set_pointing_to(rect)
        popover.connect("closed", lambda p: p.unparent())
        popover.popup()


class WorkspaceRow(Gtk.ListBoxRow):
    """One saved workspace: open it, or open a fresh copy in a new window."""

    def __init__(self, config: Config, name: str, on_open, on_delete):
        super().__init__()
        self.name = name
        self.on_open = on_open
        entry = config.workspaces.get(name) or {}

        box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        box.set_margin_top(8)
        box.set_margin_bottom(8)
        box.set_margin_start(8)
        box.set_margin_end(4)

        icon = Gtk.Image(icon_name="utilities-terminal-symbolic")
        icon.set_valign(Gtk.Align.CENTER)
        box.append(icon)

        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        text.set_hexpand(True)
        title = Gtk.Label(label=name, xalign=0)
        title.add_css_class("heading")
        title.set_ellipsize(3)
        title.set_max_width_chars(16)
        subtitle = Gtk.Label(label=workspace_summary(entry), xalign=0)
        subtitle.add_css_class("dim-label")
        subtitle.add_css_class("caption")
        subtitle.set_ellipsize(3)
        subtitle.set_max_width_chars(18)
        text.append(title)
        text.append(subtitle)
        box.append(text)

        open_button = Gtk.Button(icon_name="go-next-symbolic")
        open_button.add_css_class("flat")
        open_button.set_tooltip_text("Open this workspace")
        open_button.set_valign(Gtk.Align.CENTER)
        open_button.connect("clicked", lambda *_a: on_open(name))
        box.append(open_button)

        menu = Gtk.MenuButton(icon_name="view-more-symbolic")
        menu.add_css_class("flat")
        menu.set_valign(Gtk.Align.CENTER)
        popover = Gtk.Popover()
        inner = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        inner.add_css_class("menu")
        for label, icon_name, callback in (
            ("Open in New Window", "window-new-symbolic",
             lambda: on_open(name, True)),
            ("Delete Workspace", "user-trash-symbolic", lambda: on_delete(name)),
        ):
            button = Gtk.Button()
            button.add_css_class("flat")
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name=icon_name))
            content.append(Gtk.Label(label=label, xalign=0))
            button.set_child(content)
            button.connect("clicked", lambda *_a, p=popover, cb=callback:
                           (p.popdown(), cb()))
            inner.append(button)
        popover.set_child(inner)
        menu.set_popover(popover)
        box.append(menu)

        self.set_child(box)


class WorkspaceList(Gtk.Box):
    def __init__(self, config: Config, on_open, on_delete, on_save_current):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.config = config
        self.on_open = on_open
        self.on_delete = on_delete

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_vexpand(True)

        self.listbox = Gtk.ListBox()
        self.listbox.add_css_class("boxed-list")
        self.listbox.add_css_class("grove-workspaces")
        self.listbox.set_selection_mode(Gtk.SelectionMode.NONE)
        self.listbox.set_margin_top(6)
        self.listbox.set_margin_bottom(6)
        self.listbox.set_margin_start(6)
        self.listbox.set_margin_end(6)

        holder = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        holder.append(self.listbox)
        scroll.set_child(holder)
        self.append(scroll)

        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        footer.set_margin_top(6)
        footer.set_margin_bottom(10)
        footer.set_margin_start(6)
        footer.set_margin_end(6)
        save = Gtk.Button()
        save.add_css_class("pill")
        save.set_tooltip_text("Save the tabs and panes you have now as a workspace")
        save_label = Gtk.Label(label="Save Layout")
        save_label.set_ellipsize(3)
        save.set_child(save_label)
        save.set_hexpand(True)
        save.connect("clicked", lambda *_a: on_save_current())
        footer.append(save)
        self.append(footer)

        self.refresh()

    def refresh(self):
        while (child := self.listbox.get_first_child()) is not None:
            self.listbox.remove(child)
        names = sorted(self.config.workspaces)
        if not names:
            empty = Gtk.Label(label="No saved workspaces yet.\nSet up tabs and panes, "
                                   "then press “Save Current Layout”.")
            empty.add_css_class("dim-label")
            empty.set_margin_top(24)
            empty.set_margin_bottom(24)
            empty.set_justify(Gtk.Justification.CENTER)
            self.listbox.append(empty)
            return
        for name in names:
            self.listbox.append(WorkspaceRow(self.config, name, self.on_open, self.on_delete))
