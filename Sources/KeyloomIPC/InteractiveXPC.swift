import Foundation

/// IPC v2: interactive expansions (forms). Contract owned by the lead; the agent side is implemented by Agent C, the
/// app side by Agent E. Flow:
///
/// 1. The agent matches an interactive template, captures the insertion context (front app pid, typing generation),
///    stores ONE pending `FormRequest` (expires after `AgentIPC.formTimeout`) and posts `AgentIPC.formNotification`.
///    If Keyloom.app isn't running, the agent opens it with LaunchServices (no AppKit in the agent).
/// 2. The app (on the notification, or at launch) calls `pendingForm`, shows a native form, and sends the values with
///    `submitForm`, or calls `cancelForm`.
/// 3. The agent evaluates the template with those values (counters inside a transaction), waits briefly (bounded)
///    for focus to return to the original app, verifies the context, inserts, and commits; otherwise it rolls back
///    and returns `.contextLost` together with the expanded text, so the app can offer an explicit "Copy" button.
///    The agent never writes the clipboard itself.
///
/// Requests are identified by random UUIDs; a response for an unknown, expired or already-answered id is rejected.
/// Payloads are JSON and bounded by `AgentIPC.maxPayloadBytes`. The connection is still validated by the code-signing
/// requirement (KeyloomIPC/AgentXPC.swift).
@objc public protocol AgentXPCv2: AgentXPC {
    /// Version handshake; the app refuses to use a different major protocol version.
    func protocolVersion(reply: @escaping @Sendable (_ version: Int) -> Void)
    /// The waiting form request as JSON (`FormRequest`), or nil.
    func pendingForm(reply: @escaping @Sendable (_ request: Data?) -> Void)
    /// Field values as JSON (`[String: TemplateFieldValue]` from KeyloomTemplates). Reply: `FormOutcome.rawValue`, an
    /// error message (for `.invalid`/`.failed`), and the expanded text only for `.contextLost`.
    func submitForm(_ requestID: String, values: Data, reply: @escaping @Sendable (_ outcome: Int, _ message: String?, _ text: String?) -> Void)
    func cancelForm(_ requestID: String, reply: @escaping @Sendable (_ cancelled: Bool) -> Void)
}

public extension AgentIPC {
    static let protocolVersion = 2
    /// Posted by the agent when a form request is waiting (no payload; the app asks with `pendingForm`).
    static let formNotification = "com.keyloom.agent.form"
    static let formTimeout: TimeInterval = 120
    /// App-side timeout for `submitForm`: the agent may wait up to 1.5 s for focus to return, evaluate (≤ 250 ms) and
    /// commit counters (≤ 200 ms busy timeout), which can exceed `requestTimeout`.
    static let formSubmitTimeout: TimeInterval = 5
    static let maxPayloadBytes = 256 * 1024

    static func interfaceV2() -> NSXPCInterface { NSXPCInterface(with: AgentXPCv2.self) }
}

/// What the app needs to render the form. `fields` is the JSON encoding of `[TemplateField]` (KeyloomTemplates), kept
/// opaque here so KeyloomIPC doesn't depend on the template module.
public struct FormRequest: Codable, Equatable, Sendable {
    public var id: String
    public var shortcut: String
    public var title: String
    public var templateSource: String
    public var fields: Data
    public var createdAt: Date
    public var expiresAt: Date

    public init(id: String, shortcut: String, title: String, templateSource: String, fields: Data, createdAt: Date, expiresAt: Date) {
        self.id = id; self.shortcut = shortcut; self.title = title; self.templateSource = templateSource
        self.fields = fields; self.createdAt = createdAt; self.expiresAt = expiresAt
    }

    public func encoded() throws -> Data {
        let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601
        let data = try e.encode(self)
        guard data.count <= AgentIPC.maxPayloadBytes else { throw CocoaError(.fileWriteUnknown) }
        return data
    }

    public static func decode(_ data: Data) throws -> FormRequest {
        guard data.count <= AgentIPC.maxPayloadBytes else { throw CocoaError(.coderInvalidValue) }
        let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601
        return try d.decode(FormRequest.self, from: data)
    }
}

public enum FormOutcome: Int, Sendable {
    /// Evaluated, counters committed, and typed into the original app.
    case inserted = 0
    /// The request id is unknown, expired, or was already answered.
    case unknownRequest = 1
    /// Field values failed validation; `message` explains; the request stays open.
    case invalid = 2
    /// Evaluation or the counter commit failed (missing variable, limits, database busy…); nothing typed, no text
    /// returned, counters rolled back.
    case failed = 3
    /// Evaluated, but the original app/context couldn't be verified: nothing typed; text returned so the user can copy
    /// it explicitly. Any counter in it was committed before the reply (ADR-12): if the user never copies it the number
    /// is a gap, never a duplicate.
    case contextLost = 4
    /// Cancelled before evaluation: no counter was reserved.
    case cancelled = 5
}
