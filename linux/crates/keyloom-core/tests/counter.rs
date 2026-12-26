//! Port of CounterExposureTests.swift: counter values are committed before exposure, and no write lock is held during
//! the form focus wait. A fake single-writer counter database stands in for SQLite BEGIN IMMEDIATE.

use std::cell::RefCell;
use std::rc::Rc;

use keyloom_core::counter::{
    self, COUNTER_NOT_SAVED, CounterTransaction, FormCompletion, FormFailure,
};
use keyloom_core::{FormInputTargets, PendingForm};

#[derive(Debug)]
struct Busy;
impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("busy")
    }
}
impl std::error::Error for Busy {}

#[derive(Debug)]
struct EvalError;

#[derive(Default)]
struct Db {
    committed: i64,
    locked: bool,
    fail_next_commit: bool,
    log: Vec<&'static str>,
}

#[derive(Clone, Default)]
struct FakeCounterDb(Rc<RefCell<Db>>);

struct Tx {
    db: FakeCounterDb,
    value: i64,
}

impl CounterTransaction for Tx {
    fn commit(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let mut db = self.db.0.borrow_mut();
        db.log.push("commit");
        if db.fail_next_commit {
            db.fail_next_commit = false;
            return Err(Box::new(Busy));
        }
        db.committed = self.value;
        db.locked = false;
        Ok(())
    }
    fn rollback(&mut self) {
        let mut db = self.db.0.borrow_mut();
        db.log.push("rollback");
        db.locked = false;
    }
    fn close(&mut self) {
        let mut db = self.db.0.borrow_mut();
        db.log.push("close");
        db.locked = false;
    }
}

impl FakeCounterDb {
    /// Reserves the next value inside an open transaction; fails like the busy timeout while locked.
    fn reserve(&self) -> Result<(i64, Tx), Busy> {
        let mut db = self.0.borrow_mut();
        if db.locked {
            return Err(Busy);
        }
        db.locked = true;
        let value = db.committed + 1;
        Ok((
            value,
            Tx {
                db: self.clone(),
                value,
            },
        ))
    }
    fn get(&self) -> std::cell::Ref<'_, Db> {
        self.0.borrow()
    }
}

/// Form path as the agent runs it: evaluate → settle → (focus wait) → deliver.
fn run_form(
    db: &FakeCounterDb,
    rejection: Option<&str>,
    during_wait: impl FnOnce(),
) -> FormCompletion<i64> {
    let (value, mut tx) = db.reserve().unwrap();
    match FormCompletion::settle(Ok::<i64, EvalError>(value), Some(&mut tx), |e| {
        format!("{e:?}")
    }) {
        Err(f) => FormCompletion::Failed(f.message),
        Ok(v) => {
            during_wait();
            FormCompletion::deliver(v, rejection)
        }
    }
}

#[test]
fn inserted_form_value_is_committed_first() {
    let db = FakeCounterDb::default();
    let r = run_form(&db, None, || assert_eq!(db.get().committed, 1));
    assert_eq!(r, FormCompletion::Inserted(1));
    assert_eq!(db.get().log, ["commit", "close"]);
}

#[test]
fn context_lost_form_text_is_committed_so_the_next_expansion_gets_a_new_number() {
    let db = FakeCounterDb::default();
    assert_eq!(
        run_form(&db, Some("focusChanged"), || {}),
        FormCompletion::ContextLost(1)
    );
    assert_eq!(db.get().committed, 1);
    assert_eq!(run_form(&db, None, || {}), FormCompletion::Inserted(2));
}

#[test]
fn focus_never_returning_still_exposes_only_committed_text() {
    let db = FakeCounterDb::default();
    let r = run_form(&db, Some("focusChanged"), || {
        assert!(!db.get().locked && db.get().committed == 1)
    });
    assert_eq!(r, FormCompletion::ContextLost(1));
}

#[test]
fn commit_failure_exposes_nothing_and_rolls_back() {
    let db = FakeCounterDb::default();
    db.0.borrow_mut().fail_next_commit = true;
    let mut waited = false;
    assert_eq!(
        run_form(&db, None, || waited = true),
        FormCompletion::Failed(COUNTER_NOT_SAVED.into())
    );
    assert!(!waited && db.get().committed == 0 && !db.get().locked);
    assert_eq!(db.get().log, ["commit", "rollback", "close"]);
    assert_eq!(run_form(&db, None, || {}), FormCompletion::Inserted(1));
}

#[test]
fn evaluation_failure_rolls_back_and_reports_the_message() {
    let db = FakeCounterDb::default();
    let (_, mut tx) = db.reserve().unwrap();
    let settled = FormCompletion::<i64>::settle(Err(EvalError), Some(&mut tx), |_| "boom".into());
    assert_eq!(
        settled,
        Err(FormFailure {
            message: "boom".into()
        })
    );
    assert!(db.get().log == ["rollback", "close"] && db.get().committed == 0);
}

#[test]
fn templates_without_counters_need_no_commit() {
    assert!(counter::commit(None));
    counter::discard(None);
    let settled = FormCompletion::settle(Ok::<_, EvalError>("x"), None, |e| format!("{e:?}"));
    assert_eq!(settled, Ok("x"));
}

#[test]
fn non_interactive_drop_before_commit_rolls_back_without_gap() {
    let db = FakeCounterDb::default();
    let (_, mut tx) = db.reserve().unwrap();
    counter::discard(Some(&mut tx));
    assert!(db.get().log == ["rollback", "close"] && !db.get().locked);
    assert_eq!(db.reserve().unwrap().0, 1);
}

#[test]
fn no_write_lock_is_held_during_the_focus_wait() {
    let db = FakeCounterDb::default();
    let mut other = None;
    let a = run_form(&db, None, || {
        assert!(!db.get().locked);
        let (value, mut tx) = db.reserve().unwrap();
        assert!(counter::commit(Some(&mut tx)));
        other = Some(value);
    });
    assert_eq!(a, FormCompletion::Inserted(1));
    assert_eq!(other, Some(2));
}

#[test]
fn concurrent_reservation_while_locked_is_busy_not_duplicate() {
    let db = FakeCounterDb::default();
    let (first, mut tx) = db.reserve().unwrap();
    assert!(db.reserve().is_err());
    assert!(counter::commit(Some(&mut tx)));
    assert!(first == 1 && db.reserve().unwrap().0 == 2);
}

#[test]
fn cancelled_expired_invalid_and_duplicate_submissions_never_reach_evaluation() {
    let mut p = PendingForm::<String>::new();
    p.open("a", "job".into(), 0, 100);
    assert!(p.cancel("a", 1));
    assert_eq!(p.claim("a", 2), None);

    p.open("b", "job".into(), 0, 100);
    assert_eq!(p.claim("b", 100), None);

    p.open("c", "job".into(), 0, 100);
    assert_eq!(p.claim("c", 1).as_deref(), Some("job"));
    p.reopen("c");
    assert_eq!(p.claim("c", 2).as_deref(), Some("job"));
    assert_eq!(p.claim("c", 3), None);
}

#[test]
fn form_input_targets_clear_an_expired_forms_target() {
    let mut t = FormInputTargets::new();
    let mut clock_reads = 0;
    let _ = t.counts_input(5, || {
        clock_reads += 1;
        0
    });
    assert_eq!(clock_reads, 0);
    t.opened(5, 100);
    assert!(t.counts_input(5, || 99));
    assert!(t.counts_input(0, || 99));
    assert!(!t.counts_input(6, || 99));
    assert!(!t.counts_input(5, || 100));
    assert_eq!(t.open_target(), 0);
}

#[test]
fn form_input_targets_keep_submitted_targets_until_their_last_finish() {
    let mut t = FormInputTargets::new();
    t.opened(5, 100);
    t.submitted(5);
    t.submitted(5);
    t.opened(6, 200);
    assert!(t.counts_input(5, || 1));
    t.finished(5, true);
    assert!(t.counts_input(5, || 1));
    assert_eq!(t.open_target(), 6);
    t.finished(5, false);
    assert!(!t.counts_input(5, || 1));
    assert_eq!(t.open_target(), 0);
    t.opened(7, 300);
    t.closed();
    assert!(!t.counts_input(7, || 1));
}
