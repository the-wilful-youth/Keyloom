// Interactive templates (IPC v2, Sources/KeyloomIPC/InteractiveXPC.swift). The agent never shows UI: it keeps one
// pending request, tells Keyloom.app (Darwin notification + LaunchServices open), and inserts once the app submits
// values and focus is back in the original app. All state here is main-thread only.
//
// Requests live in memory only: after an agent restart the app's submit answers `.unknownRequest`.
import Carbon.HIToolbox
import CoreGraphics
import CoreServices
import Darwin
import Foundation
import KeyloomCore
import KeyloomIPC
import KeyloomStorage
import KeyloomTemplates
import notify

private struct FormJob {
    let template: CompiledTemplate
    let hit: ShortcutIndex.Match
    /// Process that received the shortcut's keystrokes; 0 = unknown, and then the result can only be copied.
    let targetPID: Int64
    /// `formGeneration` when the form opened.
    let generation: UInt64
    let request: FormRequest
}

private var pendingForm = PendingForm<FormJob>()

/// Bumped by input that can change the original app's text or caret while a form is open: keystrokes and clicks
/// whose target is the original process (or unknown, to be safe), plus context resets (sleep/wake, input source, lock,
/// tap re-enable). Keystrokes typed into the form (Keyloom.app) or other apps don't count: macOS keeps a field's
/// caret when its app loses and regains focus. `typingGeneration` can't be used, every form keystroke bumps it.
var formGeneration: UInt64 = 0
/// Target of the open form, 0 when none: the only per-event cost while no form is open is this comparison.
private var formTargetPID: Int64 = 0
/// Targets of submitted forms still evaluating or waiting for focus (pid → count). Without it, a second form opened
/// during that wait replaced `formTargetPID`, so typing back in the first app no longer invalidated its result, which
/// could then erase the newly typed characters instead of the shortcut.
private var submittedTargets: [Int64: Int] = [:]

private func monotonicNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) } // keeps counting during sleep

/// Called from the tap for every user keystroke and click.
func noteFormInput(_ event: CGEvent) {
    guard formTargetPID != 0 || !submittedTargets.isEmpty else { return }
    let target = event.getIntegerValueField(.eventTargetUnixProcessID)
    if target == 0 || target == formTargetPID || submittedTargets[target] != nil { formGeneration &+= 1 }
}

/// A match of an interactive template: nothing is erased, the shortcut stays typed while the form is open. A new
/// match replaces an older waiting request (only one form at a time; the old id then answers `.unknownRequest`).
func openForm(_ template: CompiledTemplate, hit: ShortcutIndex.Match, keyTarget: Int64) {
    guard let fields = try? JSONEncoder().encode(template.fields) else { return }
    let now = Date()
    let request = FormRequest(id: UUID().uuidString, shortcut: hit.shortcut, title: hit.shortcut, templateSource: hit.expansion,
                              fields: fields, createdAt: now, expiresAt: now.addingTimeInterval(AgentIPC.formTimeout))
    guard (try? request.encoded()) != nil else { log.error("form request too large; not shown"); return }
    pendingForm.open(id: request.id, payload: FormJob(template: template, hit: hit, targetPID: keyTarget,
                                                      generation: formGeneration, request: request),
                     now: monotonicNs(), timeoutNs: UInt64(AgentIPC.formTimeout * 1e9))
    formTargetPID = keyTarget
    notify_post(AgentIPC.formNotification)
    // Always open: LaunchServices launches the app if needed and otherwise just activates it, which the form needs.
    if let app = AgentIPC.enclosingApp(ofAgent: Bundle.main.bundleURL) {
        DispatchQueue.global(qos: .userInitiated).async { _ = LSOpenCFURLRef(app as CFURL, nil) }
    }
    log.info("form request opened")
}

func pendingFormRequest() -> Data? {
    try? pendingForm.pending(now: monotonicNs())?.request.encoded()
}

func cancelPendingForm(_ id: String) -> Bool {
    let cancelled = pendingForm.cancel(id, now: monotonicNs())
    if cancelled { formTargetPID = 0 }
    return cancelled
}

/// submit → claim (duplicates rejected from here on) → decode + validate (invalid: request reopens) → evaluate → commit
/// any counters at once (the text is exposed either way: typed or offered for Copy) → wait (bounded, no lock held) for
/// focus to return → verify → type, or reply `.contextLost` with the committed text. A failed commit replies `.failed`
/// with no text. Rules: `FormCompletion` (KeyloomCore). The agent never touches the clipboard.
func submitPendingForm(_ id: String, values: Data, reply: @escaping (Int, String?, String?) -> Void) {
    guard values.count <= AgentIPC.maxPayloadBytes else { // also enforced at the XPC entry; kept here for direct callers (S10-09)
        reply(FormOutcome.invalid.rawValue, "the form values are too large", nil); return
    }
    guard let job = pendingForm.claim(id, now: monotonicNs()) else {
        reply(FormOutcome.unknownRequest.rawValue, nil, nil); return
    }
    guard let fieldValues = try? JSONDecoder().decode([String: TemplateFieldValue].self, from: values) else {
        pendingForm.reopen(id)
        reply(FormOutcome.invalid.rawValue, "the form values could not be read", nil); return
    }
    let errors = TemplateEngine.validateFields(fieldValues, for: job.template)
    if let field = job.template.fields.first(where: { errors[$0.name] != nil }) {
        pendingForm.reopen(id)
        reply(FormOutcome.invalid.rawValue, "\(field.label ?? field.name): \(errors[field.name] ?? "")", nil); return
    }
    submittedTargets[job.targetPID, default: 0] += 1
    func finish(_ outcome: FormOutcome, _ message: String? = nil, _ text: String? = nil) {
        if let n = submittedTargets[job.targetPID] { submittedTargets[job.targetPID] = n > 1 ? n - 1 : nil }
        pendingForm.finish(id)
        if pendingForm.pending(now: monotonicNs()) == nil { formTargetPID = 0 }
        reply(outcome.rawValue, message, text)
    }
    let sources = templateSources, variables = templateVariables
    templateQueue.async {
        let (result, store) = evaluateTemplate(job.template, shortcut: job.hit.shortcut, sources: sources,
                                               variables: variables, fieldValues: fieldValues)
        let settled = FormCompletion.settle(result, transaction: store.map(counterTransaction),
                                            describe: { ($0 as? TemplateError)?.message ?? String(describing: $0) })
        DispatchQueue.main.async {
            let out: TemplateOutput
            switch settled {
            case .success(let o): out = o
            case .failure(let failure): // rolled back, nothing exposed
                log.error("form expansion failed: \(failure.message, privacy: .private)")
                finish(.failed, failure.message); return
            }
            waitForFocus(on: job.targetPID) {
                let reason = formRejection(job)
                switch FormCompletion.deliver(out, rejection: reason) {
                case .inserted:
                    let left = out.cursorFromEnd.map { $0 + job.hit.trailing.count } ?? 0
                    guard expand(deleting: job.hit.deleteCount, insert: out.text + job.hit.trailing, cursorLeft: left,
                                 target: job.targetPID) else {
                        // Refused in a terminal, no PostEvent, or events not built: nothing erased, so offer the text for pasting.
                        log.info("form expansion not typed, offered for copying")
                        finish(.contextLost, nil, out.text); return
                    }
                    log.info("form expansion inserted") // content-free; lets `log stream` time forms (BENCHMARK_PLAN §6)
                    finish(.inserted)
                case .contextLost, .failed: // deliver never fails: counters were settled before the wait
                    log.info("form expansion not inserted, offered for copying (counters committed): \(reason ?? "", privacy: .public)")
                    finish(.contextLost, nil, out.text)
                }
            }
        }
    }
}

/// Why the result must not be typed now, or nil. Same checks as non-interactive templates, with `formGeneration` for
/// the typing generation and the original key target (required here: the form itself took focus) for focus.
private func formRejection(_ job: FormJob) -> String? {
    guard job.targetPID != 0 else { return "original app unknown" }
    let matched = InsertionContext(typingGeneration: job.generation, frontPID: Int32(truncatingIfNeeded: job.targetPID),
                                   body: job.hit.expansion)
    let now = InsertionContext(typingGeneration: formGeneration, frontPID: frontWindowOwnerPID(),
                               body: engine.index.body(for: job.hit.shortcut))
    return matched.rejection(now: now, paused: paused, secureInput: IsSecureEventInputEnabled())?.rawValue
}

/// Seconds after submission at which focus is checked: the app closes its form and macOS reactivates the previous app,
/// which takes a moment. One-shot `asyncAfter` checks, stopping at the first success: no repeating timer, and nothing
/// is scheduled while idle. After the last one the verification fails and the text is offered for copying.
private let focusChecks: [Double] = [0, 0.05, 0.15, 0.3, 0.6, 1.0, 1.5]

private func waitForFocus(on pid: Int64, then done: @escaping () -> Void) {
    let start = DispatchTime.now()
    func check(_ i: Int) {
        if pid == 0 || Int64(frontWindowOwnerPID() ?? 0) == pid || i + 1 == focusChecks.count { done(); return }
        DispatchQueue.main.asyncAfter(deadline: start + focusChecks[i + 1]) { check(i + 1) }
    }
    check(0)
}
