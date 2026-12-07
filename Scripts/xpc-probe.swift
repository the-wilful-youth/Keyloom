// Unauthorized-caller probe for the agent's XPC endpoint (docs/security/security-review.md, S-05). Manual session ONLY:
// run it while the real, launchd-managed KeyloomAgent is running, never in automated tests.
//
//   swiftc -O Scripts/xpc-probe.swift -o /tmp/xpc-probe && /tmp/xpc-probe     # unsigned (linker ad-hoc) binary
//   swift Scripts/xpc-probe.swift                                             # or interpreted
//
// It connects to `com.keyloom.agent.xpc`, calls `status` and `pendingForm`, and prints what happened. It sends no
// form values and changes nothing (no setPaused, submitForm or cancelForm).
//
// Expected result (PASS): the agent's listener has `setConnectionCodeSigningRequirement` pinned to Keyloom.app's
// signer, so this binary's connection is rejected before the agent's delegate runs. The probe prints
// "REJECTED: …" with an invalidation/interruption error (typically NSCocoaErrorDomain 4097 or 4099) and exits 0.
// FAIL: it prints "ACCEPTED: status …" and exits 1. That means any local process can read agent state: report it.
// INCONCLUSIVE (exit 2): no reply and no error within the timeout, e.g. the agent isn't running as the launchd job
// (the Mach service only exists then) — start it with Keyloom.app or `keyloom agent start` and retry.
import Foundation

@objc protocol AgentXPCProbe {
    func status(reply: @escaping (Int, Int, Bool, Bool, Bool, String) -> Void)
    func pendingForm(reply: @escaping (Data?) -> Void)
}

let connection = NSXPCConnection(machServiceName: "com.keyloom.agent.xpc", options: [])
connection.remoteObjectInterface = NSXPCInterface(with: AgentXPCProbe.self)
var outcome: Int32 = 2
let done = DispatchSemaphore(value: 0)
connection.invalidationHandler = { print("connection invalidated"); done.signal() }
connection.interruptionHandler = { print("connection interrupted") }
connection.resume()

let proxy = connection.remoteObjectProxyWithErrorHandler { error in
    print("REJECTED: \(error as NSError)")
    outcome = 0
    done.signal()
} as? AgentXPCProbe

proxy?.status { count, generation, listen, post, paused, version in
    print("ACCEPTED: status snippets=\(count) generation=\(generation) listen=\(listen) post=\(post) paused=\(paused) version=\(version)")
    outcome = 1
    proxy?.pendingForm { data in
        print("ACCEPTED: pendingForm returned \(data.map { "\($0.count) bytes" } ?? "nil")") // size only, never contents
        done.signal()
    }
}

if done.wait(timeout: .now() + 5) == .timedOut { print("INCONCLUSIVE: no reply or error within 5 s") }
connection.invalidate()
print(outcome == 0 ? "PASS: unauthorized caller rejected" : outcome == 1 ? "FAIL: unauthorized caller accepted" : "INCONCLUSIVE")
exit(outcome)
