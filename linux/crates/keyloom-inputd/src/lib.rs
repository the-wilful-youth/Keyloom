//! keyloom-inputd's logic, separate from `main.rs` so it is unit-tested without devices, sockets of the real
//! system, or D-Bus: client authentication ([`auth`]), event fan-out and session gating ([`hub`]), the per-connection
//! protocol ([`serve`]). The logind session watch is `keyloom_input::logind` (shared with the agent).

pub mod auth;
pub mod hub;
pub mod serve;
