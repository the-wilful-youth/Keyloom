#!/bin/sh
# Installs Keyloom from this tarball on distributions without .deb/.rpm packages (systemd required).
#   sudo ./install.sh
# Copies root/ to / (the same files and paths as the packages), records them in
# /usr/libexec/keyloom/installed-files and runs the same setup as the packages (keyloom-setup configure).
# Uninstall: sudo /usr/libexec/keyloom/uninstall.sh
set -eu
cd "$(dirname "$0")"
LIST=/usr/libexec/keyloom/installed-files

fail() { echo "keyloom: $*" >&2; exit 1; }
[ "$(id -u)" -eq 0 ] || fail "run as root: sudo $0"
[ -d root/usr ] || fail "root/ is missing; run install.sh from the extracted tarball"
if ! command -v systemctl >/dev/null || ! command -v systemd-sysusers >/dev/null; then
  fail "systemd (systemctl, systemd-sysusers) is required"
fi
if command -v dpkg-query >/dev/null && dpkg-query -W -f '${Status}' keyloom 2>/dev/null | grep -q installed; then
  fail "the keyloom .deb package is installed; remove it first (sudo apt remove keyloom)"
fi
if command -v rpm >/dev/null && rpm -q keyloom >/dev/null 2>&1; then
  fail "the keyloom .rpm package is installed; remove it first"
fi
[ "$(uname -m)" = "$(cat ARCH)" ] || fail "this tarball is for $(cat ARCH), this machine is $(uname -m)"

# Runtime libraries the binaries link against (names as the dynamic linker sees them).
missing=""
for lib in libgtk-4.so.1 libadwaita-1.so.0 libxkbcommon.so.0; do
  ldconfig -p 2>/dev/null | grep -q "$lib" || missing="$missing $lib"
done
[ -z "$missing" ] || echo "keyloom: warning: missing libraries:$missing (install GTK 4 >= 4.14, libadwaita >= 1.5, libxkbcommon)" >&2
command -v wl-copy >/dev/null || command -v xclip >/dev/null ||
  echo "keyloom: note: install wl-clipboard (Wayland) or xclip (X11) so text the keyboard layout can't type is pasted" >&2

# Upgrade over an earlier tarball install: drop files that the new version no longer ships.
new=$(cd root && find . ! -type d | sed 's|^\.||' | sort)
if [ -f "$LIST" ]; then
  echo "$new" > "${LIST}.new.$$"
  sort "$LIST" | comm -23 - "${LIST}.new.$$" | while IFS= read -r f; do
    case "$f" in /usr/*|/etc/xdg/autostart/*) rm -f "$f" ;; esac
  done
  rm -f "${LIST}.new.$$"
fi

(cd root && tar -cf - .) | tar -C / -xf - --no-same-owner --no-overwrite-dir
echo "$new" > "$LIST"
chmod 644 "$LIST"

/usr/libexec/keyloom/keyloom-setup configure
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database -q /usr/share/applications || true; fi

echo "Keyloom is installed. Open Keyloom: its welcome screen turns on expansion for your user."
