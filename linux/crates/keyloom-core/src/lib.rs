//! Snippet model, rules, matching engine and insertion planning (port of `macos/Sources/KeyloomCore`).

pub mod agent_status;
pub mod counter;
pub mod engine;
pub mod filter;
pub mod index;
pub mod insertion;
pub mod isolation;
pub mod model;
pub mod paths;
pub mod rules;
pub mod start_history;
pub mod terminal;
pub mod text;

pub use agent_status::{AgentStateFile, AgentStatus};
pub use counter::{CounterTransaction, FormCompletion, FormFailure};
pub use engine::{
    AppExclusions, FormInputTargets, InsertionContext, KeyEffect, KeystrokeEngine, PendingForm,
    PendingKeys, Rejection, TapReenableBackoff, Verdict,
};
pub use filter::ExpansionPreview;
pub use index::{Entry, Match, ShortcutIndex, TypingBuffer, unicode_chunks};
pub use insertion::InsertionPlan;
pub use model::{ArchiveMetadata, Folder, Snippet, SnippetArchive, Trigger, ValidationError};
pub use paths::Paths;
pub use rules::{Conflict, ShortcutTable};
