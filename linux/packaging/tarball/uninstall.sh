#!/bin/sh
# Removes a tarball installation of Keyloom (sudo /usr/libexec/keyloom/uninstall.sh, or ./uninstall.sh from the
# tarball): stops and disables the services, deletes the installed files, the daemon's system user and the agent
# group. Snippets, settings and secrets in home directories are left alone.
set -eu
LIST=/usr/libexec/keyloom/installed-files

fail() { echo "keyloom: $*" >&2; exit 1; }
[ "$(id -u)" -eq 0 ] || fail "run as root: sudo $0"
[ -f "$LIST" ] || fail "no tarball installation found ($LIST is missing); packages are removed with the package manager"

if [ -x /usr/libexec/keyloom/keyloom-setup ]; then /usr/libexec/keyloom/keyloom-setup deconfigure; fi

# Only paths under the locations the tarball installs to are removed.
while IFS= read -r f; do
  case "$f" in
    /usr/*|/etc/xdg/autostart/*) rm -f "$f" ;;
  esac
done < "$LIST"
rm -f "$LIST"
rmdir /usr/libexec/keyloom /usr/share/doc/keyloom 2>/dev/null || true

if [ -d /run/systemd/system ]; then
  systemctl daemon-reload || true
  udevadm control --reload-rules || true
fi
if getent passwd keyloom >/dev/null; then userdel keyloom || true; fi
for g in keyloom keyloom-agent; do
  if getent group "$g" >/dev/null; then groupdel "$g" || true; fi
done
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database -q /usr/share/applications || true; fi

echo "Keyloom is removed. Your snippets are still in ~/.local/share/keyloom (delete that folder to remove them)."
