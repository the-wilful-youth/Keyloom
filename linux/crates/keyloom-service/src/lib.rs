//! systemd control of the agent and the onboarding check of the input daemon (port of `macos/Sources/KeyloomService`).
//!
//! `AgentService` drives `keyloom-agent.service` (a `systemd --user` unit) through `systemctl --user`, injected as a
//! `CommandRunner`; `AgentState` is the one state model the app and CLI report; `Autostart` is "Open Keyloom at login"
//! (an XDG autostart entry).

mod autostart;
mod runner;
mod service;
mod state;
mod unit;

pub use autostart::{Autostart, DEFAULT_APP_EXECUTABLE, LOGIN_ARGUMENT};
pub use runner::{CommandOutput, CommandRunner, SystemRunner, TIMED_OUT, run};
pub use service::{
    AGENT_UNIT, AgentService, AgentServiceError, INPUTD_UNIT, InputdState, ReconcileResult,
    VERSION_MISMATCH_MESSAGE,
};
pub use state::AgentState;
pub use unit::{UnitState, describe};
