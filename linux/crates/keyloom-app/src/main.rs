//! GTK4 + libadwaita desktop app (port of `macos/Sources/KeyloomApp`). Widgets only: state and logic live in
//! `keyloom-appmodel` (DESIGN.md "keyloom-app").

// Fixtures and builders used only by the debug-only screenshot harness; debug builds (clippy -D warnings) still
// catch real dead code.
#![cfg_attr(not(debug_assertions), allow(dead_code))]

// Part A: application shell, main window, editor, examples, import/export, styling, screenshots.
mod application;
mod archive;
mod editor;
mod examples;
mod main_window;
mod screenshot;
mod style;

// Part B: secondary windows and the tray.
mod form_window;
mod onboarding;
mod settings;
mod sync_settings;
mod tray;
mod whats_new;

mod shared;

fn main() -> gtk::glib::ExitCode {
    application::run()
}
