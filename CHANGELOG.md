# Changelog

## [0.4.8]

- Curated theme catalogue: eight hand-tuned themes (four deep dark themes with
  their four opposite lights) plus `system`, with dedicated header, sidebar,
  border and muted tones instead of derived mixes. `Sweet Ambar Blue` is the new
  default.
- The chrome now ships its own symbolic icon set (`choab-*-symbolic`) compiled
  into the binary, replacing stock Adwaita glyphs across the header bar, tabs,
  sidebar, file browser and status bar.
- Preferences reorganised into Theme, Text, Shell & closing, Workspace, Agents,
  Theme editor and Advanced pages, with the close/quit confirmations merged into
  one switch and geometry/scrollback knobs tucked under Advanced.
- Terminal selection now uses the VT grid's own selection model: pointer mapping
  accounts for the client-side surface inset, selections stay anchored to
  scrollback lines, and dragging past the edge auto-scrolls.
- Theme-aware CSS variables and polished chrome styles for header buttons,
  segmented controls, tabs, sidebar rows, filter entry and status bar.

## [0.4.4]

- The Pi extension and the `choab-terminal` skill now ship inside this repository,
  so `pi install git:github.com/choab/choab-terminal@v0.4.4` installs both.
- The extension finds the binary through `CHOAB_BIN`, `PATH`, the usual install
  prefixes and `CHOAB_TREE` instead of a hard-coded development checkout.
- Typechecked in CI (`tsc --noEmit`) against the published Pi extension types.

## [0.4.3]

- First packaged release: MIT, portable tarball, `.deb`, `.rpm` and Flatpak bundle.
- App id renamed to `io.github.choab.ChoabTerminal`.
