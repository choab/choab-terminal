# Built by packaging/build-packages.sh from the staged tree that
# packaging/build-dist.sh produces, so .rpm, .deb, Flatpak and the tarball all
# carry the same binary.
#
#   rpmbuild -bb packaging/rpm/choab-terminal.spec \
#       --define "_version <version>" --define "_topdir <dir>"

%global debug_package %{nil}
# build-packages.sh passes --define "_version <version>"; the fallback keeps a
# bare `rpmbuild -bb` working for whoever forgets it.
%global pkg_version %{?_version}%{!?_version:0.4.8}

Name:           choab-terminal
Version:        %{pkg_version}
Release:        1%{?dist}
Summary:        Native terminal emulator with a sub-agent workspace
License:        MIT
URL:            https://github.com/choab/choab-terminal
Source0:        %{name}-%{version}.tar.gz

Requires:       gtk4 >= 4.12
Requires:       libadwaita >= 1.5
Requires:       glib2 >= 2.74

Suggests:       xdg-utils

%description
Choab Terminal is a GTK4 + libadwaita terminal emulator written in Rust.
It keeps tabs and splits, and adds a workspace where one pane (the Brain)
drives a scrollable panel of sub-agent panes with stable ids, so scripts and
agents can spawn panes, send commands, read scrollback and stamp workflow
checkpoints.

Also included: a folder browser sidebar, running and previous layouts, a visual
layout builder, 8 curated light and dark themes plus system with a live theme editor, four tab styles and
four header styles. No webview, no tmux.

%prep
%setup -q -n %{name}-%{version}

%build
# The binary is already compiled by packaging/build-dist.sh (cargo release);
# this package only assembles the files.

%install
install -d %{buildroot}%{_bindir}
install -d %{buildroot}%{_datadir}/applications
install -d %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -d %{buildroot}%{_datadir}/metainfo
install -d %{buildroot}%{_datadir}/%{name}/layouts

install -m 755 bin/choab-terminal %{buildroot}%{_bindir}/choab-terminal
ln -sf choab-terminal %{buildroot}%{_bindir}/choab
ln -sf choab-terminal %{buildroot}%{_bindir}/grove

install -m 644 share/applications/io.github.choab.ChoabTerminal.desktop \
    %{buildroot}%{_datadir}/applications/
install -m 644 share/icons/hicolor/scalable/apps/choab-terminal.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/
install -m 644 share/icons/hicolor/scalable/apps/io.github.choab.ChoabTerminal.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/
install -m 644 share/metainfo/io.github.choab.ChoabTerminal.metainfo.xml \
    %{buildroot}%{_datadir}/metainfo/
install -m 644 layouts/*.json %{buildroot}%{_datadir}/%{name}/layouts/

%files
%license LICENSE
%doc README.md
%{_bindir}/choab-terminal
%{_bindir}/choab
%{_bindir}/grove
%{_datadir}/applications/io.github.choab.ChoabTerminal.desktop
%{_datadir}/icons/hicolor/scalable/apps/choab-terminal.svg
%{_datadir}/icons/hicolor/scalable/apps/io.github.choab.ChoabTerminal.svg
%{_datadir}/metainfo/io.github.choab.ChoabTerminal.metainfo.xml
%{_datadir}/%{name}/layouts/*.json

%changelog
* Fri Dec 18 2026 choab <choab@users.noreply.github.com> - 0.4.8-1
- Curated 8-theme light/dark catalogue, compiled-in symbolic icons,
  reorganised preferences and grid-accurate terminal selection.
* Fri Dec 11 2026 choab <choab@users.noreply.github.com> - 0.4.3-1
- First packaged release: MIT, tarball, .deb, .rpm and Flatpak bundle.
