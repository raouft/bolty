import BoltyCore
import SwiftUI

/// SettingsView.svelte: the reader's frame (back chevron, sticky title) around one scrolling column of rows.
struct SettingsView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @State private var metrics = PageScrollMetrics()

    var body: some View {
        ZStack(alignment: .topLeading) {
            VStack(spacing: 0) {
                PageTitle(title: "Settings", metrics: metrics)
                ScrollView {
                    column
                        .frame(maxWidth: 680)
                        .padding(.top, 12)
                        .padding(.horizontal, 32)
                        .padding(.bottom, 96)
                        .frame(maxWidth: .infinity)
                        .tracksPageContent($metrics)
                }
                .tracksPageScroll($metrics)
                .scrollIndicators(.automatic)
            }
            PageBackButton(label: "Back", hint: "Back  Esc", autofocus: true, action: app.closeSettings)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(p.bg)
    }

    private var column: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading("General", top: 24)
            SettingsRow(label: "Theme") {
                SegmentedControl(
                    label: "Theme", options: [(Theme.dark, "Dark"), (Theme.light, "Light")], value: app.settings.theme
                ) { theme in app.updateSettings { $0.theme = theme } }
            }
            SettingsRow(label: "Sender avatars", description: "Show logos and avatars in the thread list") {
                SettingsToggle(label: "Sender avatars", checked: app.settings.senderAvatars) { value in
                    app.updateSettings { $0.senderAvatars = value }
                }
            }
            SettingsRow(label: "Notifications", description: "Desktop alerts and a chime for new mail") {
                SettingsToggle(label: "Notifications", checked: app.settings.notifications) { value in
                    app.updateSettings { $0.notifications = value }
                }
            }
            SettingsRow(label: "Block trackers", description: "Stop senders from seeing when you open their email") {
                SettingsToggle(label: "Block trackers", checked: app.settings.blockTrackers) { value in
                    app.updateSettings { $0.blockTrackers = value }
                }
            }

            heading("Writing")
            SettingsRow(label: "Autocomplete", description: "Suggest the rest of your sentence as you type") {
                SettingsToggle(label: "Autocomplete", checked: app.settings.autocomplete) { value in
                    app.updateSettings { $0.autocomplete = value }
                }
            }
            SettingsRow(label: "Undo send", description: "How long you can take back a sent email") {
                SegmentedControl(
                    label: "Undo send",
                    options: [UndoSend.five, .ten, .twenty, .thirty].map { ($0, $0.label) },
                    value: app.settings.undoSend
                ) { delay in app.updateSettings { $0.undoSend = delay } }
            }
            SettingsRow(label: "View tracking", description: "See when emails you send are viewed") {
                SettingsToggle(label: "View tracking", checked: app.settings.trackOpens) { value in
                    app.updateSettings { $0.trackOpens = value }
                }
            }
            SignatureEditor()
            SnippetsSection()

            heading("Accounts")
            Text("The top account sends new mail when you're viewing All. Drag accounts in the sidebar to reorder them.")
                .font(BoltyFont.sans(12.5)).foregroundStyle(p.ink3)
                .padding(.bottom, 4)
            ForEach(app.accounts, id: \.id) { account in accountRow(account) }
            SettingsOutlineButton(title: "Connect another account", icon: "plus", disabled: app.isConnecting) {
                Task { await app.connectAccount() }
            }
            .padding(.vertical, 14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }

            heading("AI apps")
            McpSection()

            heading("Shortcuts")
            SettingsRow(label: "Keyboard shortcuts", description: "See every shortcut") {
                SettingsTextButton(title: "View") { app.helpOpen = true }
            }
        }
        .padding(.horizontal, 28)
    }

    private func heading(_ title: String, top: CGFloat = 40) -> some View {
        Text(title).font(BoltyFont.sans(13, .semibold)).foregroundStyle(p.ink)
            .padding(.top, top).padding(.bottom, 4)
            .accessibilityAddTraits(.isHeader)
    }

    private func accountRow(_ account: AccountSummary) -> some View {
        let named = !account.displayName.isEmpty
        return HStack(spacing: 12) {
            AccountAvatar(label: named ? account.displayName : account.email, url: account.avatarUrl, size: 32)
            VStack(alignment: .leading, spacing: 0) {
                Text(named ? account.displayName : account.email)
                    .font(BoltyFont.sans(14, .medium)).foregroundStyle(p.ink).lineLimit(1)
                if named { Text(account.email).font(BoltyFont.sans(12.5)).foregroundStyle(p.ink3).lineLimit(1) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            SettingsTextButton(title: "Sign out") { Task { await app.disconnect(account.id) } }
        }
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }
    }
}
