import BoltyCore
import SwiftUI

/// Lets AI apps on this Mac work with the mail through the core's MCP server. macOS only: a browser extension can't listen for connections.
struct McpSection: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @State private var settings = McpSettings(enabled: false, allowSend: false)
    @State private var status = McpStatus(running: false, url: nil, error: nil)
    @State private var busy = false

    var body: some View {
        Group {
            SettingsRow(label: "MCP server", description: "Let AI apps on this Mac read your mail, organize it and write drafts") {
                SettingsToggle(label: "MCP server", checked: settings.enabled) { on in save { $0.enabled = on } }
            } below: {
                if settings.enabled, let error = status.error {
                    Text(error).font(BoltyFont.sans(12.5)).foregroundStyle(p.warn)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 6)
                }
            }
            if settings.enabled {
                SettingsRow(label: "Always available", description: "Keep Bolty running in the background after you close it, and start it when you log in") {
                    SettingsToggle(label: "Always available", checked: Background.shared.enabled) { keepRunning($0) }
                } below: {
                    if Background.shared.loginBlocked {
                        Text("Allow Bolty in System Settings → General → Login Items to start it when you log in.")
                            .font(BoltyFont.sans(12.5)).foregroundStyle(p.warn)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 6)
                    }
                }
                SettingsRow(label: "Allow sending", description: "AI apps can send your drafts. Undo send still applies") {
                    SettingsToggle(label: "Allow sending", checked: settings.allowSend) { on in save { $0.allowSend = on } }
                }
                if let url = status.url {
                    SettingsRow(label: "Connect an app", description: "\(url). The copied text includes your access token") {
                        HStack(spacing: 4) {
                            SettingsTextButton(title: "Copy for Claude Code") { copy(claudeCode, "Command copied. Run it in Terminal.") }
                            SettingsTextButton(title: "Copy JSON") { copy(json, "Configuration copied.") }
                        }
                    }
                }
                SettingsRow(label: "Access token", description: "A new token disconnects every app using the old one") {
                    SettingsTextButton(title: "Reset") { reset() }
                }
            }
        }
        .task { await load() }
    }

    private func load() async {
        guard let core = app.core, let stored = try? await core.mcpSettings() else { return }
        settings = stored
        status = core.mcpStatus()
    }

    private func save(_ change: (inout McpSettings) -> Void) {
        guard let core = app.core, !busy else { return }
        let before = settings
        change(&settings)
        // Enabling again starts from the safe choice.
        if !settings.enabled { settings.allowSend = false }
        let next = settings
        busy = true
        Task {
            defer { busy = false }
            do {
                status = try await core.setMcpSettings(settings: next)
                if !next.enabled { keepRunning(false) }
            } catch {
                settings = before
                fail("change the MCP server", error)
            }
        }
    }

    private func keepRunning(_ on: Bool) {
        do {
            try Background.shared.set(on)
        } catch {
            fail(on ? "keep Bolty available" : "stop starting Bolty at login", error)
        }
    }

    private func copy(_ text: @escaping (McpConnection) -> String, _ done: String) {
        guard let core = app.core else { return }
        Task {
            do {
                let connection = try await core.mcpConnection()
                let board = NSPasteboard.general
                board.clearContents()
                board.setString(text(connection), forType: .string)
                // Clipboard managers leave out what's marked like this.
                board.setString("", forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
                app.showToast(AppModel.Toast(message: done))
            } catch {
                fail("copy", error)
            }
        }
    }

    private func reset() {
        guard let core = app.core else { return }
        Task {
            do {
                _ = try await core.regenerateMcpToken()
                app.showToast(AppModel.Toast(message: "Token reset. Copy the connection again for each app."))
            } catch {
                fail("reset the token", error)
            }
        }
    }

    private func fail(_ what: String, _ error: Error) {
        app.showToast(AppModel.Toast(message: "Couldn’t \(what): \(AppModel.userFacing(error.localizedDescription))"))
    }

    private func claudeCode(_ c: McpConnection) -> String {
        "claude mcp add --scope user --transport http bolty \(c.url) --header \"Authorization: Bearer \(c.token)\""
    }

    private func json(_ c: McpConnection) -> String {
        """
        {"mcpServers":{"bolty":{"type":"http","url":"\(c.url)","headers":{"Authorization":"Bearer \(c.token)"}}}}
        """
    }
}
