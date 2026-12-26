//! Counter exposure rule (ADR-12, INTEGRATION_REVIEW I-1/I-2): a counter value may leave the agent, typed into an app
//! or returned to the app for an explicit Copy, only after the transaction that reserved it has committed. Pure
//! decision logic; the agent injects its store transaction, tests inject fakes. Port of `CounterExposure.swift`.

use std::fmt;

/// The still-open counter transaction left by an evaluation (SQLite `BEGIN IMMEDIATE`, so it holds the write lock).
pub trait CounterTransaction {
    fn commit(&mut self) -> Result<(), Box<dyn std::error::Error>>;
    fn rollback(&mut self);
    fn close(&mut self);
}

/// The reserved values are about to be exposed: commit, then close. Returns false if the commit failed; the
/// transaction is then rolled back and nothing may be exposed. No transaction (no counters used) → true.
/// The transaction is closed on return either way, so no write lock outlives this call.
pub fn commit(transaction: Option<&mut dyn CounterTransaction>) -> bool {
    let Some(tx) = transaction else { return true };
    let ok = match tx.commit() {
        Ok(()) => true,
        Err(_) => {
            tx.rollback();
            false
        }
    };
    tx.close();
    ok
}

/// Nothing will be exposed: roll back and close, so the values are reused (no gap).
pub fn discard(transaction: Option<&mut dyn CounterTransaction>) {
    if let Some(tx) = transaction {
        tx.rollback();
        tx.close();
    }
}

/// Message of a failed counter commit.
pub const COUNTER_NOT_SAVED: &str = "the counter could not be saved";

/// How a submitted form ends once its values were valid. Counter states per outcome:
/// - `Inserted`: committed, then typed.
/// - `ContextLost`: committed, then returned for Copy; a gap if the user never pastes it, never a duplicate.
/// - `Failed`: evaluation or commit failed; rolled back, no text exposed.
///
/// Cancelled, expired, replaced, duplicate or invalid submissions never reach evaluation (`PendingForm::claim`/`reopen`),
/// so no counter is reserved for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormCompletion<O> {
    Inserted(O),
    ContextLost(O),
    Failed(String),
}

impl<O> FormCompletion<O> {
    /// Form path, right after evaluating. A successful evaluation's text is exposed whatever focus does (typed, or
    /// offered for Copy), so its counters commit *now*, before the focus wait: no write lock is held while waiting (I-2)
    /// and no uncommitted value is ever exposed (I-1). Returns the output to carry into the focus wait, or a failure
    /// when evaluation or the commit failed.
    pub fn settle<E>(
        evaluation: Result<O, E>,
        transaction: Option<&mut dyn CounterTransaction>,
        describe: impl FnOnce(&E) -> String,
    ) -> Result<O, FormFailure> {
        match evaluation {
            Err(e) => {
                discard(transaction);
                Err(FormFailure {
                    message: describe(&e),
                })
            }
            Ok(output) if commit(transaction) => Ok(output),
            Ok(_) => Err(FormFailure {
                message: COUNTER_NOT_SAVED.into(),
            }),
        }
    }

    /// After the focus wait, with counters already committed: type it, or hand it back for Copy.
    pub fn deliver(output: O, rejection: Option<&str>) -> Self {
        if rejection.is_none() {
            FormCompletion::Inserted(output)
        } else {
            FormCompletion::ContextLost(output)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormFailure {
    pub message: String,
}

impl fmt::Display for FormFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FormFailure {}
