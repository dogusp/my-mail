# The .rpm for Fedora 45 and later: my-mail built with Fedora's own Qt, which Fedora repairs, Qt WebEngine
# included. Built by packaging/build-packages.sh, which gives `app_version` and `commit_time`, has fetched Cargo's
# packages, each checked against Cargo.lock, and has built our own OpenSSL (`openssl`, `openssl_version`).
#
# Qt marks a part of what my-mail is linked to as belonging to one minor version (Qt_6.12_PRIVATE_API), so rpm
# installs it with that one only: when Fedora moves on, the package is built again. openSUSE names that part
# otherwise, so this package does not install there.

%global app_id io.github.dogusp.my-mail
# Cargo's release build has no debug information to split off.
%global debug_package %{nil}

Name:           my-mail
Version:        %{app_version}
Release:        1%{?dist}
Summary:        Mail, calendar and contacts

# my-mail itself, and the Ubuntu Sans fonts. The licences of what is linked in are listed by the program:
# Settings, About.
License:        GPL-3.0-or-later AND Ubuntu-font-1.0
URL:            https://github.com/dogusp/my-mail
Source0:        my-mail.tar

ExclusiveArch:  x86_64
BuildRequires:  desktop-file-utils
BuildRequires:  gcc-c++
BuildRequires:  appstream
BuildRequires:  qt6-qtbase-devel >= 6.12
BuildRequires:  qt6-qtdeclarative-devel >= 6.12
BuildRequires:  qt6-qtwebengine-devel

# Linked into my-mail-seal and into nothing else (packaging/openssl/README.md says why it is not Fedora's).
Provides:       bundled(openssl) = %{openssl_version}

# Loaded by their names, so rpm does not find them itself: the QML modules, the engine's own, and the
# plugin that draws the icons.
Requires:       qt6-qtdeclarative%{?_isa}
Requires:       qt6-qtwebengine%{?_isa}
Requires:       qt6-qtsvg%{?_isa}
Requires:       hicolor-icon-theme
# What a server's certificate is checked against.
Requires:       ca-certificates
Requires:       tzdata
# Checks the spelling with the dictionaries that are installed.
Recommends:     hunspell-en

%description
A native mail client for Linux, written in Rust with a Qt Quick interface. It
looks and works the same on every desktop, on Wayland and on X11. It works with
Microsoft 365 and Outlook.com, Gmail and Google Workspace, Yahoo, iCloud,
Fastmail, and any other server with IMAP and SMTP.

my-mail talks to your mail provider directly: no server of ours, no telemetry,
no ads. Your sign-in stays in your system's keyring. Formatted mail is cleaned
before it is shown, and shown inside a sandbox.

%prep
%autosetup -c

%build
export QMAKE=%{_bindir}/qmake6 CARGO_NET_OFFLINE=true
export RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=$CARGO_HOME=cargo"
cargo build --release --locked -p my-mail
# The two programs without rights that my-mail starts for signed and encrypted mail and for Outlook's files. Each
# by itself: what one of them needs is not switched on in another.
cargo build --release --locked -p my-mail-pst-helper --bin my-mail-pst
packaging/openssl/helper.sh %{openssl} build --release --locked --bin my-mail-seal

%install
# my-mail looks for the other two in its own folder.
for program in my-mail my-mail-pst my-mail-seal; do
  install -Dsm755 "$CARGO_TARGET_DIR/release/$program" -t %{buildroot}%{_bindir}
done
install -Dm644 packaging/flatpak/%{app_id}.desktop -t %{buildroot}%{_datadir}/applications
install -Dm644 packaging/flatpak/%{app_id}.metainfo.xml -t %{buildroot}%{_metainfodir}
install -Dm644 packaging/flatpak/%{app_id}.svg -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
# Inside the program for the interface; here for the engine's page process, which finds fonts through
# fontconfig only.
install -Dm644 app/resources/fonts/*.ttf -t %{buildroot}%{_datadir}/fonts/my-mail
# Which package this copy came with (packaging/deb/build.sh).
mkdir -p %{buildroot}%{_datadir}/my-mail
echo rpm > %{buildroot}%{_datadir}/my-mail/package
cp app/resources/fonts/LICENCE.txt UBUNTU-FONT-LICENCE.txt
cp %{openssl}/LICENSE.txt OPENSSL-LICENCE.txt

%check
%{packaging}/check-release-binary.sh %{buildroot}%{_bindir}/my-mail{,-pst,-seal}
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml

# Mail, settings and sign-ins are the user's: nothing here touches them when the package goes.

%files
%license LICENSE UBUNTU-FONT-LICENCE.txt OPENSSL-LICENCE.txt
%doc CHANGELOG.md docs/GUIDE.md
%{_bindir}/my-mail
%{_bindir}/my-mail-pst
%{_bindir}/my-mail-seal
%{_datadir}/applications/%{app_id}.desktop
%{_metainfodir}/%{app_id}.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/fonts/my-mail/
%{_datadir}/my-mail/

%changelog
* %(LC_ALL=C date --utc --date=@%{commit_time} "+%%a %%b %%d %%Y") dogusp <dogusp@users.noreply.github.com> - %{app_version}-1
- What is new in this version: /usr/share/doc/my-mail/CHANGELOG.md
