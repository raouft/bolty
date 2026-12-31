import AppKit
import BoltyCore
import SwiftUI

/// ToastHost.svelte: bottom-center panel with undo.
struct ToastView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let toast: AppModel.Toast

    var body: some View {
        HStack(spacing: 10) {
            Text(toast.message)
            if toast.affordance != .none {
                Button { app.runUndo(); app.dismissToast() } label: {
                    HStack(spacing: 6) {
                        Text("Undo").font(BoltyFont.sans(13, .semibold))
                        if toast.affordance == .commandZ { Text("⌘Z").foregroundStyle(p.ink4) }
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .contentShape(.rect)
                    .hoverBackground(p.bg3, radius: 8)
                }
                .buttonStyle(.pressable)
                .padding(.leading, 4)
            }
        }
        .font(BoltyFont.sans(13, .medium))
        .foregroundStyle(p.ink)
        // Toasts keep their text on one line, whatever room the window offers.
        .fixedSize()
        .frame(minHeight: 32)
        .padding(.leading, 16)
        .padding(.trailing, toast.affordance == .none ? 16 : 6)
        .padding(.vertical, 6)
        .floatingPanel(p)
    }
}

/// BulkBar.svelte: floating multi-select actions; shortcuts live in the tooltips.
struct BulkBar: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    // Passed in, not read from the list, so the bar keeps them while it fades out.
    let count: Int
    let allRead: Bool

    var body: some View {
        HStack(spacing: 2) {
            Text("\(count) selected")
                .font(BoltyFont.sans(13, .medium))
                .monospacedDigit()
                .foregroundStyle(p.ink)
                .padding(.horizontal, 10)
            divider
            item("archive", "Archive  E") { app.act(.archive, commandZ: true) }
            // Read only when nothing selected is unread; one unread thread makes it mark all read.
            if allRead {
                item("mailunread", "Mark as unread  U") { app.act(.unread, commandZ: true) }
            } else {
                item("mailread", "Mark as read  M") { app.act(.read, commandZ: true) }
            }
            item("clock", "Snooze  H") { app.whenPicker = WhenPicker(.snooze, core: app.core) }
            item("trash", "Delete  #") { app.act(.delete, commandZ: true) }
            item("star", "Star  S") { app.act(.star, commandZ: true) }
            divider
            item("close", "Clear selection  Esc", size: 15) { app.list.clearSelection() }
        }
        .padding(6)
        .floatingPanel(p)
    }

    private var divider: some View {
        Rectangle().fill(p.line2).frame(width: 1, height: 20).padding(.horizontal, 4)
    }

    private func item(_ icon: String, _ help: String, size: CGFloat = 17, run: @escaping () -> Void) -> some View {
        Button(action: run) {
            Icon(icon, size: size)
                .frame(width: 34, height: 32)
                .contentShape(.rect)
                .hoverBackground(p.bg3, radius: 8)
        }
        .buttonStyle(.pressable)
        .hoverTint(p.ink2, p.ink)
        .tooltip(help)
    }
}

private extension View {
    /// The bulk bar and toast surface (BulkBar.svelte / ToastHost.svelte).
    func floatingPanel(_ p: Palette) -> some View {
        background(p.bg2, in: .rect(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(p.line2))
            .compositingGroup()
            .shadow(color: Palette.shadow.opacity(0.28), radius: 16, y: 12)
    }
}

struct UndoSendPill: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 12) {
            Text("Email sent")
            Button(action: app.cancelSend) {
                Text("Undo")
                    .font(BoltyFont.sans(12, .semibold))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 4)
                    .overlay(Capsule().strokeBorder(p.line))
                    .contentShape(.capsule)
                    .hoverBackground(p.bg2, radius: 99)
            }
            .buttonStyle(.clickable)
        }
        .font(BoltyFont.sans(13))
        .foregroundStyle(p.ink)
        .fixedSize()
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(p.panel, in: .capsule)
        .overlay(Capsule().strokeBorder(p.line))
        .compositingGroup()
        .shadow(color: Palette.shadow.opacity(0.18), radius: 12, y: 8)
    }
}

/// SyncNoticeBar.svelte.
struct SyncNoticeBar: View {
    enum Tone { case info, error }

    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let tone: Tone
    let message: String
    var signIn: (() -> Void)?
    var dismiss: (() -> Void)?

    var body: some View {
        HStack(spacing: 10) {
            Icon(tone == .info ? "clock" : "warn", size: 14)
            Text(message).frame(maxWidth: .infinity, alignment: .leading)
            if let signIn {
                Button(action: signIn) {
                    Text("Sign in")
                        .font(BoltyFont.sans(12.5, .medium))
                        .padding(.horizontal, 10)
                        .padding(.vertical, 2)
                        .overlay(Capsule().strokeBorder(colors.fg.opacity(0.4)))
                        .contentShape(.capsule)
                        .hoverBackground(colors.fg.opacity(0.1), radius: 99)
                }
                .buttonStyle(.clickable)
                .disabled(app.isConnecting)
                .opacity(app.isConnecting ? 0.5 : 1)
                .padding(.vertical, -4)
            }
            if let dismiss {
                Button(action: dismiss) {
                    Icon("close", size: 13)
                        .frame(width: 24, height: 24)
                        .contentShape(.rect)
                        .hoverBackground(colors.fg.opacity(0.1), radius: 6)
                }
                .buttonStyle(.clickable)
                .accessibilityLabel("Dismiss")
                .padding(.vertical, -4)
                .padding(.trailing, -6)
            }
        }
        .font(BoltyFont.sans(12.5))
        .foregroundStyle(colors.fg)
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(maxWidth: 640)
        .fixedSize(horizontal: false, vertical: true)
        .background(colors.bg, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(colors.border))
        .shadow(color: .black.opacity(0.1), radius: 8, y: 4)
    }

    private var colors: (bg: Color, fg: Color, border: Color) {
        switch (tone, p.dark) {
        case (.info, _): (p.panel, p.ink2, p.line)
        case (.error, false): (Color(hex: 0xFDEFEC), Color(hex: 0x9E2B25), Color(hex: 0xE89A8D))
        case (.error, true): (Color(hex: 0x4A221E), Color(hex: 0xF5C6BC), Color(hex: 0xE89A8D))
        }
    }
}

/// InboxLoading.svelte: full-bleed photo for an account's first sync and an empty list still loading.
struct InboxLoading: View {
    let phase: BootstrapPhase?
    /// Overrides the phase's message.
    let label: String?
    /// Fills its container instead of the window, fading in late so quick loads never flash it.
    let contained: Bool
    @State private var shown = false

    init(phase: BootstrapPhase? = nil, label: String? = nil, contained: Bool = false) {
        self.phase = phase
        self.label = label
        self.contained = contained
    }

    private var message: String {
        if let label { return label }
        return switch phase {
        case .connecting: "Connecting to Gmail"
        case .syncingLabels: "Fetching your folders"
        case .loadingInbox, .backfilling: "Fetching your emails"
        case .openingWorkspace: "Opening your inbox"
        case nil: "Loading your inbox"
        }
    }

    var body: some View {
        ZStack {
            LoadingBackdrop()
            GeometryReader { geo in
                VStack(spacing: 16) {
                    Image("bolty-symbol").resizable().scaledToFit().frame(height: 24).opacity(0.9)
                    HStack(spacing: 10) {
                        Text(message).font(BoltyFont.sans(15, .medium)).tracking(0.2)
                        LoadingDots()
                    }
                    .shadow(color: .black.opacity(0.45), radius: 6, y: 1)
                }
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .position(x: geo.size.width / 2, y: geo.size.height * 0.82 - 30)
            }
        }
        .clipped()
        .ignoresSafeArea()
        .gesture(WindowDragGesture())
        .opacity(!contained || shown ? 1 : 0)
        .task {
            guard contained else { return }
            try? await Task.sleep(for: .milliseconds(300))
            withAnimation(.easeOut(duration: 0.2)) { shown = true }
        }
    }
}

/// The loading screen's art, shared with sign-in so connecting flows straight into it.
private struct LoadingBackdrop: View {
    @State private var shown = false

    var body: some View {
        // Overlays, so the filled image can't size the view past its container (it pushed the rail's Settings off-window).
        Color(hex: 0x232529)
            .overlay {
                if let url = Bundle.main.url(forResource: "loading-bg", withExtension: "webp"), let image = NSImage(contentsOf: url) {
                    Image(nsImage: image)
                        .resizable()
                        .scaledToFill()
                        .scaleEffect(shown ? 1 : 1.05)
                        .opacity(shown ? 1 : 0)
                }
            }
            .overlay {
                LinearGradient(stops: [
                    .init(color: .black.opacity(0.3), location: 0),
                    .init(color: .black.opacity(0.1), location: 0.5),
                    .init(color: .black.opacity(0.6), location: 1),
                ], startPoint: .top, endPoint: .bottom)
            }
            .clipped()
        .onAppear { withAnimation(.easeOut(duration: 1.2)) { shown = true } }
    }
}

private struct LoadingDots: View {
    var body: some View {
        TimelineView(.animation) { context in
            let t = context.date.timeIntervalSinceReferenceDate
            HStack(spacing: 4) {
                ForEach(0..<3) { i in
                    let phase = ((t - Double(i) * 0.15).truncatingRemainder(dividingBy: 1.2)) / 1.2
                    Circle().frame(width: 4, height: 4).opacity(phase < 0.4 ? 0.35 + 0.65 * phase / 0.4 : 1 - 0.65 * (phase - 0.4) / 0.6)
                }
            }
        }
    }
}

/// SignInScreen.svelte: full-bleed sign-in over the loading art.
struct SignInScreen: View {
    @Environment(AppModel.self) private var app

    private static let shadow = Color.black.opacity(0.45)

    var body: some View {
        let signedOut = app.signedOutAccount
        ZStack {
            LoadingBackdrop()
            GeometryReader { geo in
                VStack(spacing: 0) {
                    Image("bolty-symbol").resizable().scaledToFit().frame(height: 24).opacity(0.9)
                    Text(signedOut == nil ? "Welcome to Bolty" : "Sign in again")
                        .font(BoltyFont.sans(22, .semibold)).tracking(-0.3)
                        .shadow(color: Self.shadow, radius: 6, y: 1)
                        .padding(.top, 20)
                    Text(signedOut.map { "\($0.email) was signed out. Sign in to keep your mail up to date." }
                        ?? "Connect Gmail to get started. Your mail stays on this device.")
                        .font(BoltyFont.sans(14)).lineSpacing(4).foregroundStyle(.white.opacity(0.75))
                        .shadow(color: Self.shadow, radius: 6, y: 1)
                        .frame(maxWidth: 340)
                        .padding(.top, 8)
                    Button { Task { await app.connectAccount(loginHint: signedOut?.email) } } label: {
                        Text(app.isConnecting ? "Waiting for Google…" : "Continue with Google")
                            .font(BoltyFont.sans(14, .semibold))
                            .foregroundStyle(Color(hex: 0x232529))
                            .frame(minWidth: 192)
                            .padding(.horizontal, 24)
                            .padding(.vertical, 10)
                            .background(.white, in: .capsule)
                            .opacity(app.isConnecting ? 0.7 : 1)
                    }
                    .buttonStyle(.pressable)
                    .disabled(app.isConnecting)
                    .padding(.top, 28)
                    Group {
                        if app.isConnecting {
                            Button("Cancel") { app.core?.cancelConnect() }
                        } else if let signedOut {
                            Button("Remove this account") { Task { await app.disconnect(signedOut.id) } }
                        }
                    }
                    .buttonStyle(.clickable).font(BoltyFont.sans(12.5)).foregroundStyle(.white.opacity(0.6))
                    .frame(height: 20)
                    .padding(.top, 12)
                    if let error = app.connectError {
                        Text(error).font(BoltyFont.sans(12.5)).foregroundStyle(Color(hex: 0xF5C0A6))
                            .frame(maxWidth: 340).padding(.top, 8)
                    }
                }
                .foregroundStyle(.white)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 24)
                .frame(maxWidth: .infinity)
                .position(x: geo.size.width / 2, y: geo.size.height * 0.82 - 80)
            }
        }
        .clipped()
        .ignoresSafeArea()
    }
}

/// HelpOverlay.svelte.
struct HelpOverlay: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    private var columns: [[HelpSection]] {
        let help = UI.spec.help
        let count = Int(help.map(\.column).max() ?? 0) + 1
        return (0..<count).map { column in help.filter { $0.column == column } }
    }

    var body: some View {
        ZStack {
            Color(hex: 0x1D1A17, opacity: 0.45)
                .contentShape(.rect)
                .onTapGesture { app.helpOpen = false }
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 6) {
                    Text("Shortcuts").font(BoltyFont.sans(15, .semibold)).foregroundStyle(p.ink)
                    Spacer()
                    KeyCap(char: "?")
                    Text("or")
                    KeyCap(char: "esc")
                    Text("to close")
                }
                .font(BoltyFont.sans(12)).foregroundStyle(p.ink4)
                .padding(.bottom, 16)
                .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }
                .padding(.bottom, 24)
                HStack(alignment: .top, spacing: 40) {
                    ForEach(columns.indices, id: \.self) { column in
                        VStack(alignment: .leading, spacing: 24) {
                            ForEach(columns[column], id: \.head) { section in
                                VStack(alignment: .leading, spacing: 0) {
                                    Text(section.head).font(BoltyFont.sans(11, .medium)).foregroundStyle(p.ink4)
                                        .padding(.bottom, 6)
                                    ForEach(section.rows, id: \.label) { row in
                                        HStack(spacing: 12) {
                                            Text(row.label).font(BoltyFont.sans(13)).foregroundStyle(p.ink2).lineLimit(1)
                                                .frame(maxWidth: .infinity, alignment: .leading)
                                            HStack(spacing: 6) {
                                                ForEach(row.keys.indices, id: \.self) { i in
                                                    if i > 0 { Text("/").font(BoltyFont.sans(11)).foregroundStyle(p.ink4) }
                                                    HStack(spacing: 3) { ForEach(row.keys[i].indices, id: \.self) { KeyCap(char: row.keys[i][$0]) } }
                                                }
                                            }
                                        }
                                        .frame(height: 28)
                                    }
                                }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                }
            }
            .padding(.horizontal, 32)
            .padding(.top, 24)
            .padding(.bottom, 28)
            .frame(width: 920)
            .background(p.panel, in: .rect(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(p.line))
            .compositingGroup()
            .shadow(color: Palette.shadow.opacity(0.25), radius: 30, y: 24)
        }
    }
}

/// WhenDialog.svelte's state: what's typed, what it reads as, and the highlighted row.
/// `KeyboardController` drives it with ↑/↓, Return and Esc.
@MainActor
@Observable
final class WhenPicker {
    enum Purpose { case sendLater, remind, snooze }

    struct Row: Identifiable {
        let id: String
        let label: String
        let at: Int64
    }

    let purpose: Purpose
    /// What a snooze does: back in the inbox then, or only if nobody replied.
    var kind: SnoozeKind = .snooze
    var typed = "" { didSet { read() } }
    var active = 0
    private(set) var parsed: Int64?
    /// The typed-time field; the arrows and Return drive the rows only while it has focus.
    @ObservationIgnored weak var field: NSTextView?
    private let presets: [SnoozeOption]
    @ObservationIgnored private let core: BoltyCore?

    init(_ purpose: Purpose, core: BoltyCore?) {
        self.purpose = purpose
        self.core = core
        presets = core?.snoozeOptions() ?? []
    }

    private var text: String { typed.trimmingCharacters(in: .whitespaces) }

    /// Typing replaces the presets with what it reads as.
    var rows: [Row] {
        if text.isEmpty { return presets.map { Row(id: $0.id, label: $0.label, at: $0.wakeAt) } }
        return parsed.map { [Row(id: "typed", label: text, at: $0)] } ?? []
    }

    var activeRow: Row? { rows.indices.contains(active) ? rows[active] : nil }

    func move(_ step: Int) {
        let count = rows.count
        if count > 0 { active = (active + step + count) % count }
    }

    private func read() {
        parsed = text.isEmpty ? nil : core?.parseWhen(text: text)
        active = 0
    }
}

/// Modal.svelte + WhenDialog.svelte.
struct WhenDialog: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var picker: WhenPicker
    @State private var custom = Date.now.addingTimeInterval(3600)
    @State private var customOpen = false

    private var icon: String { picker.purpose == .remind ? "alarm" : "clock" }
    private var title: String {
        switch picker.purpose {
        case .sendLater: "Send later"
        case .remind: "Remind me if no reply"
        case .snooze: "Remind me later"
        }
    }

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .top) {
                Color(hex: 0x1D1A17, opacity: 0.35)
                    .contentShape(.rect)
                    .onTapGesture { app.whenPicker = nil }
                VStack(spacing: 0) {
                    HStack(spacing: 12) {
                        Icon(icon, size: 16).foregroundStyle(p.ink3)
                        Text(title).font(BoltyFont.sans(13, .medium)).foregroundStyle(p.ink)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if picker.purpose == .snooze { kindToggle }
                        Button { app.whenPicker = nil } label: {
                            Icon("close", size: 13).frame(width: 24, height: 24).contentShape(.rect)
                        }
                        .buttonStyle(.clickable)
                        .hoverTint(p.ink4, p.ink)
                        .tooltip("Close  Esc")
                    }
                    .padding(.horizontal, 18)
                    .padding(.vertical, 14)
                    .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }

                    PlainTextField(
                        text: $picker.typed, placeholder: "Try: 8 am, 3 days, aug 7", font: BoltyFont.nsSans(15),
                        color: NSColor(p.ink), placeholderColor: NSColor(p.ink4), focused: true,
                        register: { picker.field = $0 }
                    )
                    .padding(.horizontal, 18)
                    .padding(.vertical, 14)
                    .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }

                    VStack(spacing: 0) {
                        ForEach(Array(picker.rows.enumerated()), id: \.element.id) { index, row in
                            Button { app.pickWhen(row.at) } label: {
                                HStack(spacing: 12) {
                                    Icon(icon, size: 14).foregroundStyle(p.ink3).frame(width: 20)
                                    Text(row.label).font(BoltyFont.sans(13, .medium)).foregroundStyle(p.ink).lineLimit(1)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Text(DateText.wake(Date(ms: row.at))).font(BoltyFont.mono(11.5)).foregroundStyle(p.ink3)
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .background(index == picker.active ? p.bg2 : .clear, in: .rect(cornerRadius: 7))
                                .contentShape(.rect)
                                .onHover { if $0 { picker.active = index } }
                            }
                            .buttonStyle(.clickable)
                        }
                        if picker.rows.isEmpty {
                            Text("Can’t read that as a time").font(BoltyFont.sans(13)).foregroundStyle(p.ink4)
                                .padding(.horizontal, 12).padding(.vertical, 10)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(6)

                    VStack(spacing: 12) {
                        HStack(spacing: 8) {
                            Button { customOpen.toggle() } label: {
                                HStack(spacing: 8) {
                                    Text("Custom").microLabel(11, .medium, tracking: 0.6, color: p.ink4)
                                    Text(custom.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute()))
                                        .font(BoltyFont.sans(12)).foregroundStyle(p.ink)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Icon("chevron", size: 12).foregroundStyle(p.ink4)
                                        .rotationEffect(.degrees(customOpen ? 90 : 0))
                                }
                                .padding(.horizontal, 8).padding(.vertical, 6)
                                .contentShape(.rect)
                                .hoverBackground(p.bg2, radius: 6)
                            }
                            .buttonStyle(.clickable)
                            .padding(.leading, -8)
                            Button { app.pickWhen(custom.ms) } label: {
                                Text(picker.purpose == .sendLater ? "Schedule" : "Set").font(BoltyFont.sans(12, .medium)).foregroundStyle(.white)
                                    .padding(.horizontal, 12).padding(.vertical, 6)
                                    .background(p.accent, in: .rect(cornerRadius: 6))
                            }
                            .buttonStyle(.pressable)
                            .disabled(custom <= .now)
                            .opacity(custom <= .now ? 0.4 : 1)
                        }
                        if customOpen {
                            DatePicker("", selection: $custom, in: Calendar.current.startOfDay(for: .now)..., displayedComponents: .date)
                                .labelsHidden()
                                .datePickerStyle(.graphical)
                                .frame(maxWidth: .infinity)
                            HStack {
                                Text("Time").font(BoltyFont.sans(12)).foregroundStyle(p.ink3)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                DatePicker("", selection: $custom, displayedComponents: .hourAndMinute)
                                    .labelsHidden()
                                    .datePickerStyle(.field)
                            }
                            .padding(.top, 12)
                            .overlay(alignment: .top) { Rectangle().fill(p.line).frame(height: 1) }
                        }
                        if custom <= .now {
                            Text("Pick a future date and time.").font(BoltyFont.sans(11)).foregroundStyle(p.warn)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(.horizontal, 18)
                    .padding(.vertical, 12)
                    .overlay(alignment: .top) { Rectangle().fill(p.line).frame(height: 1) }
                }
                .frame(width: 400)
                .background(p.panel, in: .rect(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(p.line))
                .compositingGroup()
                .shadow(color: Palette.shadow.opacity(0.2), radius: 30, y: 24)
                .padding(.top, geo.size.height * 0.16)
            }
        }
    }

    private var kindToggle: some View {
        HStack(spacing: 2) {
            ForEach([(SnoozeKind.snooze, "Snooze"), (.followUp, "Follow up")], id: \.1) { option, label in
                Button { picker.kind = option } label: {
                    Text(label).font(BoltyFont.sans(11, .medium))
                        .foregroundStyle(picker.kind == option ? p.ink : p.ink3)
                        .padding(.horizontal, 10).padding(.vertical, 4)
                        .background(picker.kind == option ? p.panel : .clear, in: .rect(cornerRadius: 5))
                        .shadow(color: .black.opacity(picker.kind == option ? 0.08 : 0), radius: 1, y: 1)
                }
                .buttonStyle(.clickable)
            }
        }
        .padding(2)
        .background(p.bg2, in: .rect(cornerRadius: 7))
    }
}
