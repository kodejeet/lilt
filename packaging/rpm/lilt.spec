%global debug_package %{nil}
%if %{undefined _userunitdir}
%define _userunitdir %{_prefix}/lib/systemd/user
%endif
%if %{undefined lilt_version}
%define lilt_version 0.1.0
%endif
%if %{undefined lilt_release}
%define lilt_release 1
%endif

Name:           lilt
Version:        %{lilt_version}
Release:        %{lilt_release}%{?dist}
Summary:        Lightweight native Rust application launcher for Wayland and X11
License:        MIT
URL:            https://github.com/kodejeet/lilt

%if 0%{?lilt_prebuilt}
# Prebuilt system SQLite binary pair (glibc >= 2.34, no DT_RELR).
Source0:        lilt
Source1:        lilt-ui
Source2:        local.lilt.Launcher.desktop
Source3:        lilt.service
Source4:        config
Source5:        README.md
Source6:        LICENSE
Source7:        THIRD_PARTY_NOTICES.md
Source8:        lilt-icons.tar
%else
Source0:        lilt-%{version}.tar.gz
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  pkgconf-pkg-config
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(sqlite3) >= 3.45.3
%endif

Requires:       libxkbcommon.so.0()(64bit)
Requires:       libsqlite3.so.0()(64bit)
%if 0%{?suse_version}
Requires:       libsqlite3-0 >= 3.45.3
Recommends:     glib2-tools
Recommends:     fontconfig
Recommends:     dejavu-fonts
Recommends:     rsvg-convert
Recommends:     dbus-1
%else
Requires:       sqlite-libs >= 3.45.3
Recommends:     glib2
Recommends:     fontconfig
Recommends:     dejavu-sans-fonts
Recommends:     librsvg2-tools
Recommends:     dbus
%endif

%description
Lilt is an on-demand software-rendered application launcher written in Rust
with native Wayland (Layer Shell and xdg-shell) and X11 backends, SQLite
frecency history, and minimal runtime dependencies.

%prep
%if 0%{?lilt_prebuilt}
%else
%autosetup
%endif

%build
%if 0%{?lilt_prebuilt}
# Prebuilt binaries supplied via Source0/Source1.
%else
LIBSQLITE3_SYS_USE_PKG_CONFIG=1 cargo build --locked --release --bins
%endif

%install
rm -rf %{buildroot}
install -d -m 0755 \
    %{buildroot}%{_bindir} \
    %{buildroot}%{_datadir}/applications \
    %{buildroot}%{_userunitdir} \
    %{buildroot}%{_docdir}/%{name} \
    %{buildroot}%{_licensedir}/%{name}

%if 0%{?lilt_prebuilt}
install -m 0755 %{SOURCE0} %{buildroot}%{_bindir}/lilt
install -m 0755 %{SOURCE1} %{buildroot}%{_bindir}/lilt-ui
install -m 0644 %{SOURCE2} %{buildroot}%{_datadir}/applications/local.lilt.Launcher.desktop
install -d %{buildroot}%{_datadir}/icons
tar -C %{buildroot}%{_datadir}/icons -xf %{SOURCE8}
sed 's|^ExecStart=.*|ExecStart=%{_bindir}/lilt-ui --resident|' %{SOURCE3} \
    > %{buildroot}%{_userunitdir}/lilt.service
chmod 0644 %{buildroot}%{_userunitdir}/lilt.service
install -m 0644 %{SOURCE4} %{buildroot}%{_docdir}/%{name}/config.example
install -m 0644 %{SOURCE5} %{buildroot}%{_docdir}/%{name}/README.md
install -m 0644 %{SOURCE6} %{buildroot}%{_licensedir}/%{name}/LICENSE
install -m 0644 %{SOURCE7} %{buildroot}%{_licensedir}/%{name}/THIRD_PARTY_NOTICES.md
%else
install -m 0755 target/release/lilt %{buildroot}%{_bindir}/lilt
install -m 0755 target/release/lilt-ui %{buildroot}%{_bindir}/lilt-ui
install -m 0644 packaging/local.lilt.Launcher.desktop %{buildroot}%{_datadir}/applications/local.lilt.Launcher.desktop
cp -R packaging/icons %{buildroot}%{_datadir}/
sed 's|^ExecStart=.*|ExecStart=%{_bindir}/lilt-ui --resident|' packaging/lilt.service \
    > %{buildroot}%{_userunitdir}/lilt.service
chmod 0644 %{buildroot}%{_userunitdir}/lilt.service
install -m 0644 packaging/config %{buildroot}%{_docdir}/%{name}/config.example
install -m 0644 README.md %{buildroot}%{_docdir}/%{name}/README.md
install -m 0644 LICENSE %{buildroot}%{_licensedir}/%{name}/LICENSE
install -m 0644 THIRD_PARTY_NOTICES.md %{buildroot}%{_licensedir}/%{name}/THIRD_PARTY_NOTICES.md
%endif

%files
%license %{_licensedir}/%{name}/LICENSE
%license %{_licensedir}/%{name}/THIRD_PARTY_NOTICES.md
%doc %{_docdir}/%{name}/README.md
%doc %{_docdir}/%{name}/config.example
%{_bindir}/lilt
%{_bindir}/lilt-ui
%{_datadir}/applications/local.lilt.Launcher.desktop
%{_datadir}/icons/hicolor/*/apps/local.lilt.Launcher.png
%{_userunitdir}/lilt.service

%changelog
* Fri Dec 25 2026 Lilt Maintainers <maintainers@lilt.local> - 0.1.0-1
- Universal Linux packaging with Wayland (Layer Shell/xdg-shell) and native X11 support
