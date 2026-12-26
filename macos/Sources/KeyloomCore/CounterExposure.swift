// Counter exposure rule (ADR-12, INTEGRATION_REVIEW I-1/I-2): a counter value may leave the agent, typed into an app
// or returned to Keyloom.app for an explicit Copy, only after the transaction that reserved it has committed.
// Pure decision logic; the agent injects its SnippetStore transaction, tests inject fakes.

/// The still-open counter transaction left by an evaluation (SQLite `BEGIN IMMEDIATE`, so it holds the write lock).
public struct CounterTransaction {
    public let commit: () throws -> Void
    public let rollback: () -> Void
    public let close: () -> Void

    public init(commit: @escaping () throws -> Void, rollback: @escaping () -> Void, close: @escaping () -> Void) {
        self.commit = commit; self.rollback = rollback; self.close = close
    }
}

public enum CounterExposure {
    /// The reserved values are about to be exposed: commit, then close. Returns false if the commit failed; the
    /// transaction is then rolled back and nothing may be exposed. No transaction (no counters used) → true.
    /// The transaction is closed on return either way, so no write lock outlives this call.
    public static func commit(_ transaction: CounterTransaction?) -> Bool {
        guard let transaction else { return true }
        defer { transaction.close() }
        do { try transaction.commit(); return true } catch { transaction.rollback(); return false }
    }

    /// Nothing will be exposed: roll back and close, so the values are reused (no gap).
    public static func discard(_ transaction: CounterTransaction?) {
        transaction?.rollback()
        transaction?.close()
    }
}

/// How a submitted form ends once its values were valid. Counter states per outcome:
/// - `inserted`: committed, then typed.
/// - `contextLost`: committed, then returned for Copy; a gap if the user never pastes it, never a duplicate.
/// - `failed`: evaluation or commit failed; rolled back, no text exposed.
/// Cancelled, expired, replaced, duplicate or invalid submissions never reach evaluation (`PendingForm.claim`/`reopen`),
/// so no counter is reserved for them.
public enum FormCompletion<Output> {
    case inserted(Output)
    case contextLost(Output)
    case failed(String)

    /// Form path, on the evaluation queue right after evaluating. A successful evaluation's text is exposed whatever
    /// focus does (typed, or offered for Copy), so its counters commit *now*, before the focus wait: no write lock is
    /// held while waiting (I-2) and no uncommitted value is ever exposed (I-1). Returns the output to carry into the
    /// focus wait, or `.failed` when evaluation or the commit failed (evaluation failures are already rolled back).
    public static func settle(_ evaluation: Result<Output, some Error>, transaction: CounterTransaction?,
                              describe: (any Error) -> String) -> Result<Output, FormFailure> {
        switch evaluation {
        case .failure(let error):
            CounterExposure.discard(transaction)
            return .failure(FormFailure(message: describe(error)))
        case .success(let output):
            return CounterExposure.commit(transaction) ? .success(output) : .failure(FormFailure(message: counterNotSaved))
        }
    }

    /// After the focus wait, with counters already committed: type it, or hand it back for Copy.
    public static func deliver(_ output: Output, rejection: String?) -> FormCompletion {
        rejection == nil ? .inserted(output) : .contextLost(output)
    }

    public static var counterNotSaved: String { "the counter could not be saved" }
}

public struct FormFailure: Error, Equatable {
    public let message: String
    public init(message: String) { self.message = message }
}
