//! App state and logic, toolkit-free and unit-tested (port of `macos/Sources/KeyloomAppModel`). The GTK crate
//! `keyloom-app` holds only widgets on top of this.

// Part A: library, editing, forms and data.
pub mod app;
pub mod auto_backup;
pub mod data_services;
pub mod editor;
pub mod forms;
pub mod library;
pub mod settings;
pub mod template_data;
pub mod user_message;
pub mod whats_new;

// Part B: agent, sync and updates.
pub mod agent_monitor;
pub mod cloud_sync;
pub mod sync_coordinator;
pub mod update_checker;
pub mod update_installer;
