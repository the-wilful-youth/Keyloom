import Testing
@testable import KeyloomCore

// ADR-12 / INTEGRATION_REVIEW I-1, I-2: counter values are committed before exposure, and no write lock is held
// during the form focus wait. Model-level: a fake single-writer counter database stands in for SQLite BEGIN IMMEDIATE.

private struct Busy: Error {}
private struct EvalError: Error {}

/// One writer at a time, like SQLite's reserved lock; `begin` while locked fails like the agent's 200 ms busy timeout.
private final class FakeCounterDB {
    var committed = 0
    var locked = false
    var failNextCommit = false
    var log: [String] = []

    /// Reserves the next value inside an open transaction.
    func reserve() throws -> (value: Int, transaction: CounterTransaction) {
        guard !locked else { throw Busy() }
        locked = true
        let value = committed + 1
        let tx = CounterTransaction(
            commit: { [self] in
                log.append("commit")
                if failNextCommit { failNextCommit = false; throw Busy() }
                committed = value; locked = false
            },
            rollback: { [self] in log.append("rollback"); locked = false },
            close: { [self] in log.append("close"); locked = false })
        return (value, tx)
    }
}

private func describe(_ e: any Error) -> String { "\(e)" }

/// Form path as the agent runs it: evaluate → settle → (focus wait) → deliver.
private func runForm(_ db: FakeCounterDB, rejection: String?, duringWait: () -> Void = {}) -> FormCompletion<Int> {
    let (value, tx) = try! db.reserve()
    switch FormCompletion.settle(Result<Int, EvalError>.success(value), transaction: tx, describe: describe) {
    case .failure(let f): return .failed(f.message)
    case .success(let v):
        duringWait()
        return FormCompletion.deliver(v, rejection: rejection)
    }
}

@Test func insertedFormValueIsCommittedFirst() {
    let db = FakeCounterDB()
    guard case .inserted(1) = runForm(db, rejection: nil, duringWait: { #expect(db.committed == 1) }) else {
        Issue.record("expected inserted"); return
    }
    #expect(db.log == ["commit", "close"])
}

@Test func contextLostFormTextIsCommittedSoTheNextExpansionGetsANewNumber() {
    // I-1: before the fix this path rolled back yet returned N for Copy; the next expansion reused N.
    let db = FakeCounterDB()
    guard case .contextLost(let copied) = runForm(db, rejection: "focusChanged") else { Issue.record("expected contextLost"); return }
    #expect(copied == 1 && db.committed == 1)
    guard case .inserted(let next) = runForm(db, rejection: nil) else { Issue.record("expected inserted"); return }
    #expect(next == 2) // gap if the copy is never pasted, never a duplicate
}

@Test func focusNeverReturningStillExposesOnlyCommittedText() {
    let db = FakeCounterDB()
    let result = runForm(db, rejection: "focusChanged", duringWait: { #expect(!db.locked && db.committed == 1) })
    guard case .contextLost(1) = result else { Issue.record("expected contextLost"); return }
}

@Test func commitFailureExposesNothingAndRollsBack() {
    let db = FakeCounterDB()
    db.failNextCommit = true
    var waited = false
    guard case .failed(let message) = runForm(db, rejection: nil, duringWait: { waited = true }) else {
        Issue.record("expected failed"); return
    }
    #expect(message == FormCompletion<Int>.counterNotSaved)
    #expect(!waited && db.committed == 0 && !db.locked)
    #expect(db.log == ["commit", "rollback", "close"])
    guard case .inserted(1) = runForm(db, rejection: nil) else { Issue.record("value must be reused after rollback"); return }
}

@Test func evaluationFailureRollsBackAndReportsTheMessage() {
    let db = FakeCounterDB()
    let (_, tx) = try! db.reserve()
    let settled = FormCompletion<Int>.settle(Result<Int, EvalError>.failure(EvalError()), transaction: tx, describe: { _ in "boom" })
    #expect(settled == .failure(FormFailure(message: "boom")))
    #expect(db.log == ["rollback", "close"] && db.committed == 0)
}

@Test func templatesWithoutCountersNeedNoCommit() {
    #expect(CounterExposure.commit(nil))
    CounterExposure.discard(nil) // no-op
    let settled = FormCompletion<String>.settle(Result<String, EvalError>.success("x"), transaction: nil, describe: describe)
    #expect(settled == .success("x"))
}

@Test func nonInteractiveDropBeforeCommitRollsBackWithoutGap() {
    let db = FakeCounterDB()
    let (_, tx) = try! db.reserve()
    CounterExposure.discard(tx) // first context check failed: nothing was exposed
    #expect(db.log == ["rollback", "close"] && !db.locked)
    #expect(try! db.reserve().value == 1)
}

@Test func noWriteLockIsHeldDuringTheFocusWait() {
    // I-2: another counter template expanded while form A waits for focus must not hit the busy timeout.
    let db = FakeCounterDB()
    var other: Int?
    let a = runForm(db, rejection: nil, duringWait: {
        #expect(!db.locked)
        let (value, tx) = try! db.reserve()
        #expect(CounterExposure.commit(tx))
        other = value
    })
    guard case .inserted(1) = a else { Issue.record("expected inserted"); return }
    #expect(other == 2) // serialised by the single writer: distinct values
}

@Test func concurrentReservationWhileLockedIsBusyNotDuplicate() {
    let db = FakeCounterDB()
    let (first, tx) = try! db.reserve()
    #expect(throws: Busy.self) { try db.reserve() }
    #expect(CounterExposure.commit(tx))
    #expect(first == 1 && (try! db.reserve().value) == 2)
}

@Test func cancelledExpiredInvalidAndDuplicateSubmissionsNeverReachEvaluation() {
    // The agent opens a counter transaction only after `claim` succeeds and the values validate.
    var p = PendingForm<String>()
    func claim(_ id: String, now: UInt64) -> String? { p.claim(id, now: now) }
    func cancel(_ id: String, now: UInt64) -> Bool { p.cancel(id, now: now) }
    p.open(id: "a", payload: "job", now: 0, timeoutNs: 100)
    #expect(cancel("a", now: 1))
    #expect(claim("a", now: 2) == nil) // cancelled: unknownRequest, nothing reserved

    p.open(id: "b", payload: "job", now: 0, timeoutNs: 100)
    #expect(claim("b", now: 100) == nil) // expired

    p.open(id: "c", payload: "job", now: 0, timeoutNs: 100)
    #expect(claim("c", now: 1) == "job")
    p.reopen("c") // invalid values: reopened before evaluation, nothing reserved
    #expect(claim("c", now: 2) == "job")
    #expect(claim("c", now: 3) == nil) // duplicate submit while evaluating
}

@Test func formInputTargetsClearAnExpiredFormsTarget() {
    var t = FormInputTargets()
    func counts(_ pid: Int64, at now: UInt64) -> Bool { t.countsInput(target: pid, now: { now }) }
    var clockReads = 0
    _ = t.countsInput(target: 5, now: { clockReads += 1; return 0 })
    #expect(clockReads == 0) // no form open: no clock read
    t.opened(target: 5, expiresAt: 100)
    #expect(counts(5, at: 99))
    #expect(counts(0, at: 99)) // unknown target counts, to be safe
    #expect(!counts(6, at: 99)) // another app: macOS keeps the field's caret
    #expect(!counts(5, at: 100)) // expired unanswered
    #expect(t.openTarget == 0)
}

@Test func formInputTargetsKeepSubmittedTargetsUntilTheirLastFinish() {
    var t = FormInputTargets()
    func counts(_ pid: Int64, at now: UInt64) -> Bool { t.countsInput(target: pid, now: { now }) }
    t.opened(target: 5, expiresAt: 100)
    t.submitted(target: 5)
    t.submitted(target: 5) // a second form for the same app, submitted while the first still waits for focus
    t.opened(target: 6, expiresAt: 200) // a second form replaces the open target
    #expect(counts(5, at: 1)) // typing back in the first app still invalidates its result
    t.finished(target: 5, formPending: true)
    #expect(counts(5, at: 1))
    #expect(t.openTarget == 6) // form for 6 still waiting
    t.finished(target: 5, formPending: false)
    #expect(!counts(5, at: 1))
    #expect(t.openTarget == 0)
    t.opened(target: 7, expiresAt: 300)
    t.closed() // cancelled
    #expect(!counts(7, at: 1))
}
