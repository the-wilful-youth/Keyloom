import Foundation
import KeyloomCore
import KeyloomIPC
import KeyloomStorage
import KeyloomTemplates
import notify

/// The agent's answer to `submitForm` (IPC v2).
public struct FormReply: Equatable, Sendable {
    public var outcome: Int
    public var message: String?
    public var text: String?
    public init(outcome: Int, message: String? = nil, text: String? = nil) { self.outcome = outcome; self.message = message; self.text = text }
}

/// The app side of IPC v2, injectable so the form state machine is tested without an agent.
@MainActor
public protocol FormTransport: AnyObject {
    /// The waiting `FormRequest` JSON, or nil (none, or the agent doesn't speak this protocol version).
    func pendingForm() async -> Data?
    /// nil: no answer (agent gone, timeout).
    func submitForm(_ id: String, values: Data) async -> FormReply?
    func cancelForm(_ id: String) async -> Bool?
}

/// Read-only data a preview may use: snippets for {snippet}, variables, and counters that are only peeked.
public struct PreviewSources {
    public var snippets: [Snippet]
    public var variables: [String: String]
    public var peek: (String) -> Int

    public init(snippets: [Snippet] = [], variables: [String: String] = [:], peek: @escaping (String) -> Int = { _ in 1 }) {
        self.snippets = snippets; self.variables = variables; self.peek = peek
    }

    /// One read of the database; empty sources if it can't be opened (the preview then shows a missing-variable error).
    public static func load(storeURL: URL) -> PreviewSources {
        guard let store = try? SnippetStore(url: storeURL) else { return PreviewSources() }
        defer { store.close() }
        let counters = Dictionary(((try? store.counters()) ?? []).map { ($0.name, $0.value) }, uniquingKeysWith: { a, _ in a })
        return PreviewSources(snippets: (try? store.all()) ?? [], variables: (try? store.variables()) ?? [:],
                              peek: { (counters[$0] ?? 0) + 1 })
    }
}

/// One interactive form: values, visibility, validation, preview and the submit/cancel lifecycle. The view only binds
/// to it. A trial session (the editor's "Try form") has no transport and never leaves the app.
@MainActor @Observable
public final class FormSession: Identifiable {
    public enum Phase: Equatable, Sendable {
        case editing, submitting, inserted, cancelled
        /// The request is unknown to the agent or past its expiry.
        case expired
        case failed(String)
        /// Evaluated but not typed: the text is offered for an explicit copy.
        case contextLost(String)
        /// The agent didn't answer in time; it may still type, so nothing is offered for copying (a copy could
        /// duplicate a counter number).
        case noReply

        public var isOpen: Bool { self == .editing || self == .submitting }
    }

    /// The agent waits (bounded) for focus to return to the original app before typing, so submit gets longer than 2 s.
    public static let submitTimeout = AgentIPC.formSubmitTimeout
    /// Shown for `.noReply`: a timeout says nothing about whether the agent still types.
    public static let noReplyMessage = "No reply from Keyloom's agent in time; the text may still be typed — check before retrying."

    public let id: String
    public let shortcut: String
    public let title: String
    public let templateSource: String
    public let fields: [TemplateField]
    /// `{note:…}` texts from the template, shown above the fields.
    public let notes: [String]
    public let expiresAt: Date
    public private(set) var values: [String: TemplateFieldValue] = [:]
    public private(set) var phase: Phase = .editing
    /// The agent's (or our) explanation of the last rejected submit.
    public internal(set) var message: String?
    /// Preview with the real clipboard; set only by an explicit user action.
    public var liveValues = false
    @ObservationIgnored private let sources: PreviewSources
    private var touched: Set<String> = []
    private var attempted = false

    public init(id: String, shortcut: String, title: String, templateSource: String, fields: [TemplateField], expiresAt: Date,
                sources: PreviewSources = PreviewSources()) {
        self.id = id; self.shortcut = shortcut; self.title = title; self.templateSource = templateSource
        self.fields = fields; self.expiresAt = expiresAt; self.sources = sources
        notes = (try? TemplateCompiler.compile(templateSource))?.notes ?? []
        for f in fields { if let d = f.defaultValue { values[f.name] = d } } // defaults are shown, not hidden
    }

    /// Decodes and checks a request from the agent. Throws for malformed or already expired requests.
    public static func decode(_ data: Data, now: Date = Date(), sources: PreviewSources = PreviewSources()) throws -> FormSession {
        let request = try FormRequest.decode(data)
        let fields = try JSONDecoder().decode([TemplateField].self, from: request.fields)
        guard !fields.isEmpty, fields.count <= 200, Set(fields.map(\.name)).count == fields.count,
              fields.allSatisfy({ TemplateNames.isValid($0.name) }) else { throw ValidationError("the form request has invalid fields") }
        guard request.expiresAt > now else { throw ValidationError("the form request has expired") }
        return FormSession(id: request.id, shortcut: request.shortcut, title: request.title, templateSource: request.templateSource,
                           fields: fields, expiresAt: request.expiresAt, sources: sources)
    }

    public var isTrial: Bool { expiresAt == .distantFuture }
    public var visibleFields: [TemplateField] { TemplateEngine.visibleFields(fields, values: values) }
    public var errors: [String: String] { TemplateEngine.validateFields(values, for: fields) }
    public var hasErrors: Bool { !errors.isEmpty }

    /// Inline errors appear once a field was edited, and for every field after a submit attempt.
    public func error(for name: String) -> String? { attempted || touched.contains(name) ? errors[name] : nil }

    /// Required now: always, or while its `requiredif=` holds (probed by validating it as empty, without its default).
    public func isRequired(_ field: TemplateField) -> Bool {
        if field.required { return true }
        guard field.requiredIf != nil else { return false }
        var probe = values
        probe[field.name] = field.kind == .checkbox ? .bool(false) : field.kind == .multiselect ? .list([]) : .text("")
        let stripped = fields.map { f -> TemplateField in var f = f; if f.name == field.name { f.defaultValue = nil }; return f }
        return TemplateEngine.validateFields(probe, for: stripped)[field.name] != nil
    }

    public func value(_ name: String) -> TemplateFieldValue? { values[name] }

    public func set(_ name: String, _ value: TemplateFieldValue?) {
        guard phase == .editing else { return }
        values[name] = value
        touched.insert(name)
        message = nil
    }

    /// Sample-safe by default: no clipboard read unless `liveValues`, fixed random picks, counters peeked.
    public func preview(clipboard: @escaping () -> String?, now: Date = Date()) -> Result<TemplateOutput, TemplateError> {
        TemplatePreview.evaluate(source: templateSource, shortcut: shortcut, snippets: sources.snippets, variables: sources.variables,
                                 peekCounter: sources.peek, mode: liveValues ? .live(clipboard: clipboard) : .sample, now: now,
                                 fieldValues: values)
    }

    /// Validates locally, then hands the visible values to the agent. Returns the resulting phase.
    @discardableResult
    public func submit(via transport: FormTransport?, now: Date = Date()) async -> Phase {
        guard phase == .editing, !isTrial else { return phase }
        if now >= expiresAt { phase = .expired; return phase }
        attempted = true
        if let first = visibleFields.first(where: { errors[$0.name] != nil }) {
            message = "\(first.label ?? first.name): \(errors[first.name]!)"
            return phase
        }
        guard let transport else { phase = .failed("The expansion agent isn't running."); return phase }
        let visible = Set(visibleFields.map(\.name))
        guard let data = try? JSONEncoder().encode(values.filter { visible.contains($0.key) }), data.count <= AgentIPC.maxPayloadBytes else {
            message = "The values are too large to send."
            return phase
        }
        phase = .submitting
        let reply = await transport.submitForm(id, values: data)
        guard phase == .submitting else { return phase } // expired or cancelled meanwhile
        switch reply.flatMap({ FormOutcome(rawValue: $0.outcome) }) {
        case .inserted?: phase = .inserted
        case .unknownRequest?: phase = .expired
        case .invalid?:
            message = reply?.message ?? "The agent rejected these values."
            phase = .editing
        case .failed?: phase = .failed(reply?.message ?? "The expansion failed. Nothing was typed.")
        case .contextLost?:
            if let text = reply?.text { phase = .contextLost(text) } else { phase = .failed("The original app couldn't be verified. Nothing was typed.") }
        case .cancelled?: phase = .cancelled
        case nil: phase = .noReply // a timeout doesn't mean the agent won't still type (I-5)
        }
        return phase
    }

    public func cancel(via transport: FormTransport?) async {
        guard phase.isOpen else { return }
        phase = .cancelled
        if !isTrial { _ = await transport?.cancelForm(id) }
    }

    /// The agent replaced this request with a newer one: its id is stale, so it can no longer be submitted.
    func markReplaced() { if phase == .editing { phase = .expired } }

    /// One-shot expiry (scheduled by the coordinator), or a local check.
    public func expire(now: Date = Date()) {
        if phase == .editing, now >= expiresAt { phase = .expired }
    }
}

/// Watches for form requests (Darwin notification, event-driven) and keeps at most one form open.
@MainActor @Observable
public final class FormCoordinator {
    public private(set) var session: FormSession?
    /// Called when a new session should be shown (the app opens its panel).
    @ObservationIgnored public var onPresent: ((FormSession) -> Void)?
    @ObservationIgnored private let transport: () -> FormTransport?
    @ObservationIgnored private let storeURL: URL
    @ObservationIgnored private var token: Int32 = 0

    public init(transport: @escaping () -> FormTransport?, storeURL: URL = SnippetStore.defaultURL(), observe: Bool = false) {
        self.transport = transport
        self.storeURL = storeURL
        if observe {
            _ = notify_register_dispatch(AgentIPC.formNotification, &token, .main) { [weak self] _ in
                MainActor.assumeIsolated { guard let self else { return }; Task { await self.checkPending() } }
            }
        }
    }

    /// On the notification, at launch, after a stale submit and when the panel closes. The agent keeps one request:
    /// a different id means ours was replaced, so the open form is swapped for the new one (I-3). Never during a
    /// submit; that path checks again once the agent answers.
    public func checkPending(now: Date = Date(), afterStaleSubmit: Bool = false) async {
        let shown = session
        guard !DataOperationLock.isBusy(storeURL), shown?.phase != .submitting,
              let transport = transport(), let data = await transport.pendingForm(),
              !DataOperationLock.isBusy(storeURL), session === shown, shown?.phase != .submitting,
              let next = try? FormSession.decode(data, now: now, sources: PreviewSources.load(storeURL: storeURL)),
              next.id != shown?.id else { return }
        if let shown, shown.phase == .editing || afterStaleSubmit {
            shown.markReplaced()
            next.message = "A newer request replaced the form for \(shown.shortcut); nothing was typed from it."
        }
        session = next
        DispatchQueue.main.asyncAfter(deadline: .now() + next.expiresAt.timeIntervalSince(now)) { [weak next] in
            MainActor.assumeIsolated { next?.expire() }
        }
        onPresent?(next)
    }

    /// `id`: the form the user submitted; nothing is sent if it was replaced meanwhile.
    public func submit(id: String? = nil) async {
        guard let s = session, id == nil || s.id == id else { return }
        if await s.submit(via: transport()) == .expired, session === s { await checkPending(afterStaleSubmit: true) }
    }
    public func cancel() async { await session?.cancel(via: transport()) }

    /// The window closed: an open request is cancelled, and the session (with its values) is released.
    public func close() async {
        let closing = session
        if let closing, closing.phase.isOpen { await closing.cancel(via: transport()) }
        guard session === closing else { return } // a new request can appear while cancellation is in flight
        session = nil
        await checkPending() // a request that arrived while this one was being submitted
    }
}
