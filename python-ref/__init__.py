"""Grove — a GNOME Console-like terminal with folders, panes and workspaces."""

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
gi.require_version("Vte", "3.91")

from .config import APP_ID, APP_NAME, VERSION  # noqa: E402

__all__ = ["APP_ID", "APP_NAME", "VERSION"]
