Keyloom for Linux (alpha) - tarball for distributions without .deb or .rpm packages

Requirements: systemd, GTK 4.14+, libadwaita 1.5+, libxkbcommon; wl-clipboard (Wayland) or xclip (X11) recommended.

Install (asks for your password once):
    sudo ./install.sh
Then open Keyloom: its welcome screen turns on expansion for your user (or run:
    systemctl --user enable --now keyloom-agent)

Uninstall (your snippets stay in ~/.local/share/keyloom):
    sudo /usr/libexec/keyloom/uninstall.sh

The files in root/ are copied to the same paths the .deb and .rpm packages use. Full guide:
https://github.com/the-wilful-youth/Keyloom/blob/main/linux/docs/user-guide.md

License: Apache-2.0 (root/usr/share/doc/keyloom/LICENSE, NOTICE). Licences of the bundled Rust crates:
root/usr/share/doc/keyloom/THIRD-PARTY-NOTICES.md.
