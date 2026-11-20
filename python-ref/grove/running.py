"""A running layout: the terminals of one loaded layout file.

A window can hold several of these at once. Each one owns its own Adw.TabView
(so it keeps its own tabs, panes and shells alive) and its own tab strip; the
window shows exactly one at a time and hides the rest without touching them —
the shells keep running in the background, they are simply not visible.
"""

from __future__ import annotations

from gi.repository import Adw, Gtk

from .panes import PaneGroup
from .tabstrip import TabStrip


class RunningLayout:
    def __init__(self, window, name: str, path: str | None = None,
                 document: dict | None = None):
        self.window = window
        self.name = name
        self.path = path
        self.document = document
        self.attention = False

        self.tab_view = Adw.TabView()
        self.tab_view.set_hexpand(True)
        self.tab_view.set_vexpand(True)
        self.tab_strip = TabStrip(self.tab_view, on_new_tab=self._new_tab)
        self.tab_strip.set_hexpand(True)

        self.tab_view.connect("close-page", window._close_page)
        self.tab_view.connect("page-detached", window._page_detached)
        self.tab_view.connect("notify::selected-page", window._selected_page_changed)
        self.tab_view.connect("notify::n-pages",
                              lambda *_: window.layout_pages_changed(self))

    # -- contents --------------------------------------------------------
    def _new_tab(self):
        self.window.open_tab(into=self)

    def pages(self) -> list:
        return [self.tab_view.get_nth_page(index)
                for index in range(self.tab_view.get_n_pages())]

    def terminals(self) -> list:
        found = []
        for page in self.pages():
            group = page.get_child()
            if isinstance(group, PaneGroup):
                found.extend(group.terminals())
        return found

    def tab_count(self) -> int:
        return self.tab_view.get_n_pages()

    def terminal_count(self) -> int:
        return len(self.terminals())

    def focused_terminal(self):
        page = self.tab_view.get_selected_page()
        if page is None:
            return None
        group = page.get_child()
        if isinstance(group, PaneGroup):
            return group.focused_terminal()
        return None

    def set_attention(self, on: bool = True):
        self.attention = on
        self.window.layout_pages_changed(self)

    # -- description -----------------------------------------------------
    def subtitle(self) -> str:
        tabs = self.tab_count()
        panes = self.terminal_count()
        bits = [f"{tabs} tab" + ("s" if tabs != 1 else ""),
                f"{panes} terminal" + ("s" if panes != 1 else "")]
        if self.path:
            bits.append(self.path.rsplit("/", 1)[-1])
        return " · ".join(bits)
