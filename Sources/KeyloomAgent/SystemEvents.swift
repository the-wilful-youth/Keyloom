// System context for safe insertion: frontmost app, pid → bundle id, input source kind, sleep/wake.
// Everything here is event-driven (Mach port / distributed notification on the main run loop) or called on a match;
// nothing runs per keystroke and nothing polls.
import Carbon.HIToolbox
import CoreGraphics
import Darwin
import Foundation
import IOKit
import IOKit.pwr_mgt
import KeyloomCore

/// Owner pid of the frontmost normal (layer 0) on-screen window, without AppKit. Called only on matches (plain and
/// template) and before inserting their result. Window owner and layer don't need Screen Recording (titles would).
func frontWindowOwnerPID() -> Int32? {
    guard let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] else { return nil }
    let front = windows.first { ($0[kCGWindowLayer as String] as? Int) == 0 }
    return front?[kCGWindowOwnerPID as String] as? Int32
}

/// Bundle identifier of the app containing the process's executable. Called once per target-process change, and only
/// while exclusions exist (AppExclusions).
func bundleIdentifier(ofPID pid: Int64) -> String? {
    guard pid > 0, let pid32 = Int32(exactly: pid) else { return nil }
    var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN)) // PROC_PIDPATHINFO_MAXSIZE
    guard proc_pidpath(pid32, &buffer, UInt32(buffer.count)) > 0,
          let app = AppExclusions.appBundlePath(forExecutable: String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)) else { return nil }
    return Bundle(url: URL(fileURLWithPath: app))?.bundleIdentifier
}

/// Whether the selected keyboard input source is an input method (Japanese, Chinese, Korean IMEs…), whose keystrokes
/// are composition input rather than final text. Main thread only (TIS).
func selectedInputSourceIsInputMethod() -> Bool {
    guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
          let raw = TISGetInputSourceProperty(source, kTISPropertyInputSourceType) else { return false }
    let type = Unmanaged<CFString>.fromOpaque(raw).takeUnretainedValue()
    return [kTISTypeKeyboardInputMethodWithoutModes, kTISTypeKeyboardInputMethodModeEnabled, kTISTypeKeyboardInputMode]
        .contains { CFEqual($0, type) }
}

// C callbacks can't capture, so handlers live in globals. Set once at startup on the main thread.
@MainActor private var contextHandler: (@MainActor (_ inputSourceChanged: Bool) -> Void)?
@MainActor private var powerRootPort: io_connect_t = 0

/// Runs `body` on the main actor: at once when already on the main thread (how these callbacks arrive today), else
/// asynchronously, so a callback delivered elsewhere never touches main-actor state from the wrong thread.
private func onMain(_ body: @escaping @MainActor @Sendable () -> Void) {
    if Thread.isMainThread { MainActor.assumeIsolated(body) } else { DispatchQueue.main.async(execute: body) }
}

/// Distributed notifications that invalidate what was typed: input source switched, screen locked/unlocked
/// (the lock names are undocumented but long-standing; if they stop being posted, the next click/keystroke resets).
/// Any process can post these, which costs at most a buffer reset.
private let screenLockNames = ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"]

/// Calls `handler` on the main thread for input-source changes, screen lock/unlock and system sleep/wake.
@MainActor func observeContextChanges(_ handler: @escaping @MainActor (_ inputSourceChanged: Bool) -> Void) {
    contextHandler = handler
    let center = CFNotificationCenterGetDistributedCenter()
    let callback: CFNotificationCallback = { _, _, name, _, _ in
        let inputSourceChanged = name.map { CFEqual($0.rawValue, kTISNotifySelectedKeyboardInputSourceChanged) } ?? false
        onMain { contextHandler?(inputSourceChanged) }
    }
    for name in [kTISNotifySelectedKeyboardInputSourceChanged as String] + screenLockNames {
        CFNotificationCenterAddObserver(center, nil, callback, name as CFString, nil, .deliverImmediately)
    }

    var port: IONotificationPortRef?
    var notifier: io_object_t = 0
    powerRootPort = IORegisterForSystemPower(nil, &port, { _, _, message, argument in
        // Delivered on the main queue (IONotificationPortSetDispatchQueue below), so no hop: sleep is never delayed.
        MainActor.assumeIsolated {
            switch message {
            case ioMessage(0x270), ioMessage(0x280): // kIOMessageCanSystemSleep, kIOMessageSystemWillSleep
                if message == ioMessage(0x280) { contextHandler?(false) }
                IOAllowPowerChange(powerRootPort, Int(bitPattern: argument)) // never delay or veto sleep
            case ioMessage(0x300): // kIOMessageSystemHasPoweredOn
                contextHandler?(false)
            default: break
            }
        }
    }, &notifier)
    if powerRootPort != 0, let port {
        IONotificationPortSetDispatchQueue(port, .main)
    }
}

/// iokit_common_msg(m): the kIOMessage* macros aren't imported into Swift.
private func ioMessage(_ m: UInt32) -> UInt32 { 0xE000_0000 | m }
