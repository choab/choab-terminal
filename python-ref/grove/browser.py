"""Sidebar pages: a file browser and the saved workspaces."""

from __future__ import annotations

import os
from pathlib import Path

from gi.repository import Gdk, Gio, GLib, GObject, Gtk, Pango

from .config import Config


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
            self._history = self._history[-50:]  # cap: never grows unbounded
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
        if enumerator is not None:
            try:
                enumerator.close(None)
            except GLib.Error:
                pass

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


class RunningLayoutRow(Gtk.ListBoxRow):
    """One running layout in the sidebar."""

    def __init__(self, layout, on_activate, on_close, on_edit=None, on_save=None):
        super().__init__()
        self.layout_ref = layout
        self.on_activate = on_activate
        self.on_close = on_close
        self.on_edit = on_edit
        self.on_save = on_save

        box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        box.set_margin_top(6)
        box.set_margin_bottom(6)
        box.set_margin_start(8)
        box.set_margin_end(4)

        self.dot = Gtk.Image(icon_name="media-record-symbolic")
        self.dot.add_css_class("grove-layout-dot")
        self.dot.set_valign(Gtk.Align.CENTER)
        self.dot.set_visible(bool(layout.attention))
        box.append(self.dot)

        icon = Gtk.Image(icon_name="utilities-terminal-symbolic")
        icon.set_valign(Gtk.Align.CENTER)
        box.append(icon)

        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        text.set_hexpand(True)
        self.title = Gtk.Label(label=layout.name, xalign=0)
        self.title.add_css_class("heading")
        self.title.set_ellipsize(Pango.EllipsizeMode.END)
        self.title.set_max_width_chars(16)
        self.subtitle = Gtk.Label(label=layout.subtitle(), xalign=0)
        self.subtitle.add_css_class("dim-label")
        self.subtitle.add_css_class("caption")
        self.subtitle.set_ellipsize(Pango.EllipsizeMode.END)
        self.subtitle.set_max_width_chars(18)
        text.append(self.title)
        text.append(self.subtitle)
        box.append(text)

        close = Gtk.Button(icon_name="window-close-symbolic")
        close.add_css_class("flat")
        close.add_css_class("grove-row-action")
        close.set_valign(Gtk.Align.CENTER)
        close.set_tooltip_text("Close this layout and its terminals")
        close.connect("clicked", lambda *_a: on_close(layout))
        box.append(close)

        # per-layout actions: three dots + right-click open the same menu, so
        # Edit/Save do not need a trip through the main menu
        self._menu_popover = self._build_menu_popover()
        menu_button = Gtk.MenuButton(icon_name="view-more-symbolic")
        menu_button.add_css_class("flat")
        menu_button.add_css_class("grove-row-action")
        menu_button.set_valign(Gtk.Align.CENTER)
        menu_button.set_tooltip_text("Layout actions: edit, save, close")
        menu_button.set_popover(self._menu_popover)
        box.append(menu_button)
        self._menu_button = menu_button

        right = Gtk.GestureClick()
        right.set_button(3)
        right.connect("pressed", self._right_click)
        box.add_controller(right)

        self.set_child(box)

    def _build_menu_popover(self) -> Gtk.Popover:
        popover = Gtk.Popover()
        menu = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        menu.add_css_class("menu")
        layout = self.layout_ref
        items = [
            ("Edit This Layout…", "document-edit-symbolic",
             lambda: self.on_edit(layout) if self.on_edit else None),
            ("Save Layout to File…", "document-save-symbolic",
             lambda: self.on_save(layout) if self.on_save else None),
            ("Close This Layout", "window-close-symbolic",
             lambda: self.on_close(layout)),
        ]
        for label, icon_name, callback in items:
            button = Gtk.Button()
            button.add_css_class("flat")
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name=icon_name))
            content.append(Gtk.Label(label=label, xalign=0))
            button.set_child(content)
            button.connect("clicked",
                           lambda *_a, p=popover, cb=callback: (p.popdown(), cb()))
            menu.append(button)
        popover.set_child(menu)
        # no set_parent here: Gtk.MenuButton re-parents the popover itself
        # when it is attached, and double-parenting warns at runtime
        return popover

    def _right_click(self, _gesture, _n, _x, _y):
        # the popover is attached to the MenuButton; opening it directly anchors
        # it to the dots (pointing coords are parent-relative, so a cursor rect
        # from the row box would land in the wrong place)
        self._menu_popover.popup()

    def refresh(self):
        self.title.set_text(self.layout_ref.name)
        self.subtitle.set_text(self.layout_ref.subtitle())
        self.dot.set_visible(bool(self.layout_ref.attention))


class RunningLayoutList(Gtk.Box):
    """Every loaded layout; clicking one shows its terminals, the others keep
    running in the background."""

    def __init__(self, window):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.window = window

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_vexpand(True)

        self.listbox = Gtk.ListBox()
        self.listbox.add_css_class("boxed-list")
        self.listbox.add_css_class("grove-layouts")
        self.listbox.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.listbox.set_margin_top(6)
        self.listbox.set_margin_bottom(6)
        self.listbox.set_margin_start(6)
        self.listbox.set_margin_end(6)
        self.listbox.connect("row-selected", self._row_selected)

        holder = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        holder.append(self.listbox)
        scroll.set_child(holder)
        self.append(scroll)

        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        footer.set_margin_top(6)
        footer.set_margin_bottom(10)
        footer.set_margin_start(6)
        footer.set_margin_end(6)

        new_button = Gtk.Button(icon_name="list-add-symbolic")
        new_button.set_tooltip_text("New empty layout")
        new_button.add_css_class("flat")
        new_button.connect("clicked", lambda *_a: window.new_empty_layout())
        footer.append(new_button)

        open_button = Gtk.Button()
        open_button.add_css_class("pill")
        open_button.set_hexpand(True)
        open_button.set_tooltip_text("Load a layout file and keep it in this list")
        label = Gtk.Label(label="Open Layout…")
        label.set_ellipsize(Pango.EllipsizeMode.END)
        open_button.set_child(label)
        open_button.connect("clicked", lambda *_a: window.open_layout_action())
        footer.append(open_button)
        self.append(footer)

        self.refresh()

    # -- syncing ---------------------------------------------------------
    def _row_selected(self, _list, row):
        if row is None or getattr(self, "_updating", False):
            return
        layout = getattr(row, "layout_ref", None)
        if layout is None:      # the "no layout" placeholder is not a layout
            return
        self.window.activate_layout(layout)

    def refresh(self):
        self._updating = True
        try:
            while (child := self.listbox.get_first_child()) is not None:
                self.listbox.remove(child)
            layouts = self.window.layouts
            if not layouts:
                empty = Gtk.Label(label="No running layout.\nLoad a layout file "
                                       "or press ＋.")
                empty.add_css_class("dim-label")
                empty.set_margin_top(24)
                empty.set_margin_bottom(24)
                empty.set_justify(Gtk.Justification.CENTER)
                placeholder = Gtk.ListBoxRow()
                placeholder.set_selectable(False)
                placeholder.set_activatable(False)
                placeholder.set_child(empty)
                self.listbox.append(placeholder)
                return
            for layout in layouts:
                self.listbox.append(RunningLayoutRow(
                    layout, self.window.activate_layout, self.window.close_layout,
                    on_edit=self.window.edit_layout,
                    on_save=self.window.save_layout_as))
            active = self.window.active_layout
            if active is not None:
                index = layouts.index(active)
                row = self.listbox.get_row_at_index(index)
                if row is not None:
                    self.listbox.select_row(row)
        finally:
            self._updating = False

    def refresh_rows(self):
        row = self.listbox.get_first_child()
        while row is not None:
            if hasattr(row, "refresh"):
                row.refresh()
            row = row.get_next_sibling()
