"""A Chrome-style tab strip.

Adw.TabBar draws its own spacing, padding and overflow menu, which makes it
impossible to get the flat, edge-to-edge strip a browser has. So this is a plain
Gtk.Box of tab buttons, kept in sync with an Adw.TabView:

- tabs touch each other, rounded on top only
- the selected tab is drawn in the terminal background colour, so it reads as
  part of the page below it
- the close button appears on hover or on the selected tab
- middle click closes, the "+" button sits right after the last tab
- everything scrolls sideways when there are more tabs than room
"""

from __future__ import annotations

from gi.repository import Adw, Gtk, Pango


class TabButton(Gtk.Box):
    """One tab: title + close button, click to select."""

    def __init__(self, strip, page):
        super().__init__(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
        self.strip = strip
        self.page = page
        self.add_css_class("grove-tab")
        self.set_valign(Gtk.Align.FILL)
        self.set_cursor_from_name("default")

        self.label = Gtk.Label(xalign=0.0)
        self.label.add_css_class("grove-tab-title")
        self.label.set_ellipsize(Pango.EllipsizeMode.END)
        self.label.set_single_line_mode(True)
        self.label.set_max_width_chars(22)
        self.label.set_hexpand(True)
        self.append(self.label)

        self.close_button = Gtk.Button(icon_name="window-close-symbolic")
        self.close_button.add_css_class("flat")
        self.close_button.add_css_class("grove-tab-close")
        self.close_button.set_valign(Gtk.Align.CENTER)
        self.close_button.set_tooltip_text("Close tab")
        self.close_button.connect("clicked", self._closed)
        self.append(self.close_button)

        click = Gtk.GestureClick()
        click.set_button(0)
        click.connect("released", self._clicked)
        self.add_controller(click)

        self._page_handler_ids = [
            page.connect("notify::title", lambda *_: self.refresh()),
            page.connect("notify::tooltip", lambda *_: self.refresh()),
        ]
        self.refresh()

    def disconnect_handlers(self):
        """Drop the page signals so a rebuilt strip does not pile up handlers."""
        for handler_id in getattr(self, "_page_handler_ids", []):
            try:
                self.page.disconnect(handler_id)
            except (TypeError, AttributeError):
                pass
        self._page_handler_ids = []

    def refresh(self):
        title = self.page.get_title() or "Terminal"
        self.label.set_text(title)
        tooltip = self.page.get_tooltip() or title
        self.set_tooltip_text(tooltip)
        active = self.strip.tab_view.get_selected_page() is self.page
        if active:
            self.add_css_class("active")
        else:
            self.remove_css_class("active")

    def _clicked(self, gesture, n_press, _x, _y):
        button = gesture.get_current_button()
        if button == 2:
            self._closed()
            return
        if button != 1:
            return
        self.strip.tab_view.set_selected_page(self.page)

    def _closed(self, *_args):
        self.strip.tab_view.close_page(self.page)


class TabStrip(Gtk.Box):
    def __init__(self, tab_view: Adw.TabView, on_new_tab):
        super().__init__(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.tab_view = tab_view
        self.on_new_tab = on_new_tab
        self._buttons: dict = {}
        self.add_css_class("grove-tabstrip")
        self.set_valign(Gtk.Align.FILL)
        self.set_hexpand(True)

        self.tabs_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.tabs_box.add_css_class("grove-tabs")
        self.tabs_box.set_valign(Gtk.Align.END)

        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.EXTERNAL, Gtk.PolicyType.NEVER)
        scroller.set_propagate_natural_height(True)
        scroller.set_hexpand(True)
        scroller.set_valign(Gtk.Align.FILL)
        scroller.add_css_class("grove-tabscroll")
        scroller.set_child(self.tabs_box)
        self.append(scroller)

        self.new_button = Gtk.Button(icon_name="tab-new-symbolic")
        self.new_button.add_css_class("flat")
        self.new_button.add_css_class("grove-tab-new")
        self.new_button.set_valign(Gtk.Align.CENTER)
        self.new_button.set_tooltip_text("New tab (Ctrl+Shift+T)")
        self.new_button.connect("clicked", lambda *_a: self.on_new_tab())
        self.append(self.new_button)

        tab_view.connect("notify::selected-page", lambda *_: self.refresh_active())
        tab_view.connect("page-attached", lambda *_: self.rebuild())
        tab_view.connect("page-detached", lambda *_: self.rebuild())
        tab_view.connect("notify::n-pages", lambda *_: self.rebuild())
        self.rebuild()

    # -- syncing ---------------------------------------------------------
    def rebuild(self):
        while (child := self.tabs_box.get_first_child()) is not None:
            if hasattr(child, "disconnect_handlers"):
                child.disconnect_handlers()
            self.tabs_box.remove(child)
        buttons = {}
        for index in range(self.tab_view.get_n_pages()):
            page = self.tab_view.get_nth_page(index)
            button = TabButton(self, page)
            self.tabs_box.append(button)
            buttons[id(page)] = button
        self._buttons = buttons
        self.refresh_active()

    def refresh_active(self):
        for button in self._buttons.values():
            button.refresh()
        page = self.tab_view.get_selected_page()
        button = self._buttons.get(id(page)) if page is not None else None
        if button is not None:
            return button
        return None
