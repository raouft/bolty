import SwiftUI
import UserNotifications

@main
struct BoltyApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow

    init() {
        BoltyFont.registerBundled()
        WheelScroll.install()
        Downloads.clearPreviews()
    }

    private var model: AppModel { delegate.model }

    var body: some Scene {
        let _ = delegate.openWindow = { openWindow(id: AppDelegate.window) }
        Window("Bolty", id: AppDelegate.window) {
            Shell()
                .environment(model)
                .frame(minWidth: 900, minHeight: 560)
                .writingToolsBehavior(.disabled)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1280, height: 820)
        // The delegate opens it, except when Bolty starts at login to run in the background.
        .defaultLaunchBehavior(.suppressed)
        .commands {
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { model.openSettings() }.keyboardShortcut(",")
            }
            CommandGroup(replacing: .newItem) {
                Button("New Message") { model.compose() }.keyboardShortcut("n").disabled(model.surface == .settings)
            }
            CommandGroup(after: .toolbar) {
                Button(model.dark ? "Light Theme" : "Dark Theme") { model.toggleTheme() }
            }
            CommandGroup(replacing: .appTermination) {
                if Background.shared.enabled {
                    Button("Close Bolty") { delegate.mainWindow?.close() }.keyboardShortcut("q")
                    Button("Quit Completely") { NSApp.terminate(nil) }.keyboardShortcut("q", modifiers: [.command, .option])
                } else {
                    Button("Quit Bolty") { NSApp.terminate(nil) }.keyboardShortcut("q")
                }
            }
            TextFormattingCommands()
        }
    }
}

/// Starts the engine with or without a window, holds quitting until the open draft is saved, for two
/// seconds at most, and opens the threads of clicked notifications.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    static let window = "main"

    let model = AppModel()
    var openWindow: (() -> Void)?
    private var quitting = false

    var mainWindow: NSWindow? { NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(Self.window) == true } }

    func applicationWillFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { [weak self] note in
            let closing = note.object as? NSWindow
            MainActor.assumeIsolated {
                guard let self, let closing, closing === self.mainWindow else { return }
                self.windowClosed()
            }
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let launch = NSAppleEventManager.shared().currentAppleEvent?.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))
        if Background.shared.enabled, launch?.enumCodeValue == OSType(keyAELaunchedAsLogInItem) {
            Background.shared.enter()
        } else {
            showWindow()
        }
        Task { await model.start() }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { !Background.shared.enabled }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if !hasVisibleWindows { showWindow() }
        return false
    }

    private func showWindow() {
        Background.shared.leave()
        if let window = mainWindow, window.isMiniaturized { window.deminiaturize(nil) } else { openWindow?() }
        NSApp.activate()
    }

    private func windowClosed() {
        guard Background.shared.enabled, !quitting else { return }
        Task { await model.composer?.flush() }
        Background.shared.enter()
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        guard let account = info["account"] as? String, let thread = info["thread"] as? String else { return }
        await open(ThreadKey(accountId: account, threadId: thread))
    }

    private func open(_ key: ThreadKey) {
        showWindow()
        model.openFromNotification(key)
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !quitting else { return .terminateNow }
        quitting = true
        Task {
            await model.composer?.flush()
            try? await model.core?.stopMcp()
            sender.reply(toApplicationShouldTerminate: true)
        }
        // Quitting again, or a save that hangs, ends it anyway.
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { exit(0) }
        return .terminateLater
    }
}
