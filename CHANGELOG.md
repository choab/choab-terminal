# Changelog

## [0.4.4]

- The Pi extension and the `choab-terminal` skill now ship inside this repository,
  so `pi install git:github.com/choab/choab-terminal@v0.4.4` installs both.
- The extension finds the binary through `CHOAB_BIN`, `PATH`, the usual install
  prefixes and `CHOAB_TREE` instead of a hard-coded development checkout.
- Typechecked in CI (`tsc --noEmit`) against the published Pi extension types.

## [0.4.3]

- First packaged release: MIT, portable tarball, `.deb`, `.rpm` and Flatpak bundle.
- App id renamed to `io.github.choab.ChoabTerminal`.
