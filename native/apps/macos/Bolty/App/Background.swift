import AppKit
import ServiceManagement

/// "Always available": closing Bolty leaves it running without a window or Dock icon, so AI apps can
/// still reach the MCP server, and it starts that way at login. macOS only: the browser runs the extension.
@MainActor @Observable
final class Background {
    static let shared = Background()
    private static let key = "keepsRunning"

    private(set) var enabled = UserDefaults.standard.bool(forKey: key)
    /// App Nap would slow the server down while nothing is on screen.
    @ObservationIgnored private var awake: (any NSObjectProtocol)?

    /// Turned off in System Settings, so Bolty won't start at login.
    var loginBlocked: Bool { enabled && SMAppService.mainApp.status == .requiresApproval }

    func set(_ on: Bool) throws {
        guard on != enabled else { return }
        let login = SMAppService.mainApp
        if on {
            if login.status != .requiresApproval { try login.register() }
        } else if login.status != .notRegistered {
            try login.unregister()
        }
        UserDefaults.standard.set(on, forKey: Self.key)
        enabled = on
    }

    func enter() {
        NSApp.setActivationPolicy(.accessory)
        awake = awake ?? ProcessInfo.processInfo.beginActivity(
            options: .userInitiatedAllowingIdleSystemSleep, reason: "Serving AI apps"
        )
    }

    func leave() {
        NSApp.setActivationPolicy(.regular)
        if let awake { ProcessInfo.processInfo.endActivity(awake) }
        awake = nil
    }
}
