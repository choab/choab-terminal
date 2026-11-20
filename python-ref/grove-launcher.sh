#!/bin/sh
# Dev launcher for the Grove prototype, run from anywhere inside this repo:
#   sh python-ref/grove-launcher.sh            open a window
#   sh python-ref/grove-launcher.sh ~/src/app  open one in that folder
#   sh python-ref/grove-launcher.sh -w dev-web open a workspace
# Uses the config in ~/.config/grove (shared with the installed copy).
here=$(cd "$(dirname "$0")" && pwd)
exec env PYTHONPATH="$here${PYTHONPATH:+:$PYTHONPATH}" python3 -m grove "$@"
