#!/bin/sh
# Checks the packaging: static lints of linux/packaging (shellcheck, desktop-file-validate, appstreamcli,
# systemd-analyze, each only where installed) and, unless --lint is given, the contents of the packages that
# scripts/package.sh wrote to dist/ for this machine: every file at its linux/DESIGN.md path with the right mode.
#   scripts/check-packages.sh [--lint]
set -eu
cd "$(dirname "$0")/.."
LINT_ONLY=0; [ "${1:-}" = --lint ] && LINT_ONLY=1
P=packaging
ID=io.github.the_wilful_youth.Keyloom
FAILED=0
bad() { echo "FAIL: $*" >&2; FAILED=1; }
have() { command -v "$1" >/dev/null 2>&1; }

# --- static lints ---
# The rpm %pre creates the same users as sysusers.d/keyloom.conf (it runs before that file is unpacked).
sed -n "/<<'SYSUSERS'/,/^SYSUSERS\$/p" $P/rpm/pre | sed '1d;$d' > "${TMPDIR:-/tmp}/keyloom-pre.$$"
grep -v '^#' $P/sysusers/keyloom.conf | diff -u - "${TMPDIR:-/tmp}/keyloom-pre.$$" >&2 || bad "packaging/rpm/pre and sysusers/keyloom.conf differ"
rm -f "${TMPDIR:-/tmp}/keyloom-pre.$$"
grep -q '^NoNewPrivileges' $P/systemd/keyloom-agent.service && bad "keyloom-agent.service must not set NoNewPrivileges (setgid agent)"
# The agent is enabled per user by the app, never for everyone by the package (DESIGN.md "Packaging").
grep -rn -- '--global enable' $P && bad "packaging must not enable keyloom-agent globally"
# The bundled crates' licences match Cargo.lock (cheap: cargo metadata over the already-fetched registry).
scripts/third-party-notices.sh --check || bad "THIRD-PARTY-NOTICES.md is stale: run scripts/third-party-notices.sh"

if have shellcheck; then
  shellcheck -s sh $P/common/keyloom-setup $P/deb/postinst $P/deb/prerm $P/deb/postrm $P/rpm/pre $P/rpm/post \
    $P/rpm/preun $P/rpm/postun $P/tarball/install.sh $P/tarball/uninstall.sh scripts/*.sh || bad shellcheck
  # PKGBUILD variables are read by makepkg; keyloom.install functions are called by pacman.
  shellcheck -s bash -e SC2034,SC2154,SC2164 $P/aur/PKGBUILD || bad "shellcheck PKGBUILD"
  shellcheck -s bash -e SC2317 $P/aur/keyloom.install || bad "shellcheck keyloom.install"
else echo "skipped: shellcheck not installed"; fi
if have desktop-file-validate; then
  desktop-file-validate $P/desktop/$ID.desktop $P/desktop/$ID.Agent.desktop || bad desktop-file-validate
else echo "skipped: desktop-file-validate not installed"; fi
if have appstreamcli; then
  appstreamcli validate --no-net --explain $P/desktop/$ID.metainfo.xml || bad "appstreamcli validate"
else echo "skipped: appstreamcli not installed"; fi
if have systemd-analyze; then
  # Unit syntax only: the binaries are not installed here, so missing-executable messages are filtered out.
  # The user unit is checked by the system manager too (a container has no user manager); the syntax is the same.
  for unit in keyloom-inputd keyloom-agent; do
    out=$(systemd-analyze verify --man=no $P/systemd/$unit.service 2>&1 | grep -v "Command .* is not executable\|Failed to prepare filename\|$unit.service: Unit configuration has fatal error" || true)
    [ -z "$out" ] || { echo "$out" >&2; bad "systemd-analyze verify $unit.service"; }
  done
else echo "skipped: systemd-analyze not installed"; fi

[ "$LINT_ONLY" = 1 ] && { [ "$FAILED" = 0 ] && echo "packaging lint: OK"; exit "$FAILED"; }

# --- package contents ---
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
ARCH=$(uname -m); case "$ARCH" in x86_64) DEBARCH=amd64 ;; aarch64) DEBARCH=arm64 ;; *) DEBARCH=$ARCH ;; esac
DEB=dist/keyloom_${VERSION}_${DEBARCH}.deb RPM=dist/keyloom-${VERSION}-1.${ARCH}.rpm TGZ=dist/keyloom-${VERSION}-${ARCH}.tar.gz

# path, mode in the .deb and the tarball (the agent becomes root:keyloom-agent 2755 in postinst/keyloom-setup).
EXPECTED="/usr/bin/keyloom -rwxr-xr-x
/usr/bin/keyloom-app -rwxr-xr-x
/usr/libexec/keyloom/keyloom-agent -rwxr-xr-x
/usr/libexec/keyloom/keyloom-inputd -rwxr-xr-x
/usr/libexec/keyloom/keyloom-setup -rwxr-xr-x
/usr/lib/systemd/system/keyloom-inputd.service -rw-r--r--
/usr/lib/systemd/user/keyloom-agent.service -rw-r--r--
/usr/lib/sysusers.d/keyloom.conf -rw-r--r--
/usr/lib/udev/rules.d/70-keyloom.rules -rw-r--r--
/usr/lib/modules-load.d/keyloom.conf -rw-r--r--
/usr/share/applications/$ID.desktop -rw-r--r--
/etc/xdg/autostart/$ID.Agent.desktop -rw-r--r--
/usr/share/metainfo/$ID.metainfo.xml -rw-r--r--
/usr/share/dbus-1/services/$ID.service -rw-r--r--
/usr/share/icons/hicolor/symbolic/apps/$ID-symbolic.svg -rw-r--r--
/usr/share/doc/keyloom/LICENSE -rw-r--r--
/usr/share/doc/keyloom/NOTICE -rw-r--r--
/usr/share/doc/keyloom/THIRD-PARTY-NOTICES.md -rw-r--r--"
for s in 16 24 32 48 64 128 256 512; do
  EXPECTED="$EXPECTED
/usr/share/icons/hicolor/${s}x${s}/apps/$ID.png -rw-r--r--"
done

# check LISTING KIND: LISTING holds "mode owner path" lines; every expected path must appear with its mode, and
# nothing unexpected may be packaged.
check() {
  listing=$1 kind=$2
  echo "$EXPECTED" | while read -r path mode; do
    case "$kind" in tarball|deb) want="$mode 0/0" ;; *) want="$mode root/root" ;; esac
    [ "$kind" = rpm ] && [ "$path" = /usr/libexec/keyloom/keyloom-agent ] && want="-rwxr-sr-x root/keyloom-agent"
    line=$(echo "$listing" | awk -v p="$path" '$3 == p')
    [ -n "$line" ] || { echo "FAIL: $kind: missing $path" >&2; echo x; continue; }
    got=$(echo "$line" | awk '{print $1 " " $2}')
    [ "$got" = "$want" ] || { echo "FAIL: $kind: $path is '$got', want '$want'" >&2; echo x; }
  done | grep x >/dev/null && FAILED=1
  extra=$(echo "$listing" | awk '$1 !~ /^d/ {print $3}' | while read -r path; do
    echo "$EXPECTED" | awk -v p="$path" '$1 == p {f=1} END {exit !f}' || echo "$path"
  done)
  [ -z "$extra" ] || bad "$kind: unexpected files: $(echo "$extra" | tr '\n' ' ')"
  return 0
}

for f in "$DEB" "$RPM" "$TGZ"; do [ -f "$f" ] || bad "missing $f (run scripts/package.sh)"; done
[ "$FAILED" = 0 ] || exit 1

# --qf, not -qlv: -qlv truncates owner and group names to 8 characters.
check "$(rpm -qp --qf '[%{FILEMODES:perms} %{FILEUSERNAME}/%{FILEGROUPNAME} %{FILENAMES}\n]' "$RPM" 2>/dev/null)" rpm
# Debian's machine-readable copyright file (cargo-deb, from LICENSE); the tarball is the .deb's tree plus uninstall.sh.
EXPECTED="$EXPECTED
/usr/share/doc/keyloom/copyright -rw-r--r--"
check "$(dpkg-deb -c "$DEB" | awk '{p=$6; sub(/^\./, "", p); print $1, $2, p}')" deb
EXPECTED="$EXPECTED
/usr/libexec/keyloom/uninstall.sh -rwxr-xr-x"
check "$(tar -tvzf "$TGZ" | awk '{p=$6; if (sub(/^[^\/]*\/root/, "", p)) print $1, $2, p}')" tarball

dpkg-deb -f "$DEB" Package | grep -qx keyloom || bad "deb: package name"
dpkg-deb -f "$DEB" Depends | grep -q 'libgtk-4-1' || bad "deb: Depends lacks libgtk-4-1"
dpkg-deb -f "$DEB" Recommends | grep -q 'wl-clipboard | xclip' || bad "deb: Recommends"
for s in postinst prerm postrm; do
  dpkg-deb -I "$DEB" "$s" >/dev/null 2>&1 || bad "deb: no $s"
done
rpm -qp --scripts "$RPM" 2>/dev/null | grep -q 'keyloom-setup configure' || bad "rpm: no %post"
rpm -qp --requires "$RPM" 2>/dev/null | grep -q '^gtk4 >= 4.14' || bad "rpm: Requires lacks gtk4"
tar -tzf "$TGZ" | grep -q "/install.sh\$" || bad "tarball: no install.sh"
tar -tzf "$TGZ" | grep -q "/root/usr/libexec/keyloom/uninstall.sh\$" || bad "tarball: no installed uninstall.sh"

[ "$FAILED" = 0 ] && echo "packages: OK ($DEB, $RPM, $TGZ)"
exit "$FAILED"
