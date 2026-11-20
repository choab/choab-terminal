#!/bin/sh
# Grove - GNOME Console-like terminal with a folder browser, panes and workspaces.
#   grove            open (or raise) a window
#   grove <folder>   open with a terminal in that folder
#   grove --prefs    open straight into Preferences
here="$HOME/.local/share/grove"
[ -d "$here/grove" ] || { echo "grove: $here/grove is missing" >&2; exit 1; }
exec env PYTHONPATH="$here${PYTHONPATH:+:$PYTHONPATH}" python3 -m grove "$@"
