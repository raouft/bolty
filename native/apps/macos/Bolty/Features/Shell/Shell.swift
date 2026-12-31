import BoltyCore
import SwiftUI

/// WorkspaceShell.svelte (rail + top bar + surface) + BoltyApp.svelte's surface switch and overlay layer.
struct Shell: View {
    @Environment(AppModel.self) private var app
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let p = app.palette
        GeometryReader { geo in
            content
                .tooltipHost()
                .environment(\.palette, p)
                .environment(\.gutter, min(max(geo.size.width * 0.07, 32), 120))
        }
        .background(p.bg)
        .foregroundStyle(p.ink)
        .ignoresSafeArea()
        .preferredColorScheme(app.dark ? .dark : .light)
        .background(WindowChrome())
    }

    @ViewBuilder private var content: some View {
        switch app.phase {
        case .starting:
            InboxLoading(label: "Opening Bolty", contained: true)
        case .failed(let message):
            startFailed(message)
        case .ready:
            if app.hasAccounts {
                workspace
            } else if let error = app.accountsError {
                // Accounts are read from the local database, so failing here means the engine itself is broken.
                startFailed(error)
            } else {
                SignInScreen().gesture(WindowDragGesture())
            }
        }
    }

    private func startFailed(_ message: String) -> some View {
        EmptyStateView(
            title: "Bolty couldn’t start", message: AppModel.userFacing(message),
            action: ("Restart Bolty", { Task { await app.restart() } })
        )
        .gesture(WindowDragGesture())
    }

    private var workspace: some View {
        ZStack {
            Group {
                // Pages of their own: opened inside the layout below, they kept the offset of the rail and
                // top bar that left with it, and a saved reply under the thread drew blank.
                if app.surface == .compose, let composer = app.composer {
                    ComposerPane(model: composer)
                } else if app.surface == .focus, let focus = app.focus {
                    FocusView(model: focus)
                } else {
                    HStack(spacing: 0) {
                        if app.showsRail { AccountRail() }
                        VStack(spacing: 0) {
                            if app.showsTopBar {
                                if app.searchOpen { SearchBar() } else { TopBar() }
                            }
                            surface
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .background(app.palette.panel)
                                .overlay {
                                    if app.searchOpen && app.surface == .list && app.searchModel.editing { SearchSuggestions() }
                                }
                        }
                    }
                }
            }
            .dropdownHost { app.openMenu = nil }
            if app.showBootstrapLoading {
                InboxLoading(phase: app.syncStates.values.compactMap(\.bootstrap).first { $0.phase != .backfilling }?.phase)
                    .transition(.opacity)
            }
            overlays
            SwipeIndicator().zIndex(2)
        }
        .animation(.easeOut(duration: 0.16), value: app.toast)
    }

    private var settingsOpen: Bool { app.surface == .settings }
    private var selectionAllRead: Bool {
        app.list.threads.allSatisfy { !$0.unread || !app.list.selection.contains($0.key) }
    }

    /// The list stays mounted under Settings, so it comes back at the same scroll position.
    private var listUnderSettings: Bool { settingsOpen && app.surfaceBeforeSettings == .list }

    /// Scaled from its top edge, so the field barely moves. Short: it opens many times a day.
    private var paletteTransition: AnyTransition {
        .settle(from: reduceMotion ? 1 : 0.96, enter: 0.2, leave: 0.12, anchor: UnitPoint(x: 0.5, y: CommandPalette.top))
    }

    @ViewBuilder private var surface: some View {
        ZStack {
            if !settingsOpen || listUnderSettings {
                base
                    .opacity(settingsOpen ? 0 : 1)
                    .allowsHitTesting(!settingsOpen)
                    .accessibilityHidden(settingsOpen)
            }
            if settingsOpen { SettingsView() }
        }
    }

    @ViewBuilder private var base: some View {
        if app.activeView == .drafts {
            DraftsSurface()
        } else {
            ListSurface()
        }
    }

    @ViewBuilder private var overlays: some View {
        VStack(spacing: 16) {
            Spacer()
            if app.undoSend != nil {
                UndoSendPill()
            }
            if let toast = app.toast {
                ToastView(toast: toast)
                    .id(toast.id)
                    .transition(.opacity.combined(with: .offset(y: 4)))
            }
            // Always the bar's height, so revealing it doesn't shift what's above.
            Color.clear.frame(height: 44).overlay {
                if app.list.selecting && app.surface == .list {
                    BulkBar(count: app.list.selection.count, allRead: selectionAllRead)
                        .fixedSize()
                        .transition(.settle(from: reduceMotion ? 1 : 0.92, enter: 0.28, leave: 0.15))
                }
            }
            if let notice = app.syncNotice {
                SyncNoticeBar(tone: notice.tone, message: notice.message)
            } else if let problem = app.accountProblem {
                SyncNoticeBar(
                    tone: .error,
                    message: problem.message,
                    signIn: problem.signIn.map { email in { Task { await app.connectAccount(loginHint: email) } } },
                    dismiss: { app.dismissProblem(problem) }
                )
            }
        }
        .padding(.bottom, 20)
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity)
        .allowsHitTesting(app.toast != nil || app.undoSend != nil || app.list.selecting || app.syncNotice != nil || app.accountProblem != nil)

        // Pinned on top: a view on its way out otherwise drops behind the list, and its exit never shows.
        if app.paletteOpen {
            CommandPalette(model: app.paletteModel, actions: app.paletteActions,
                           onRun: app.runPaletteAction, onClose: { app.paletteOpen = false })
                .id(app.paletteModel.openings)
                .transition(paletteTransition)
                .zIndex(1)
        }
        if app.labelPickerOpen {
            CommandPalette(model: app.labelModel, actions: app.labelActions,
                           title: ("label", "Add or remove label"), placeholder: "Find a label…",
                           hints: ["↑↓ choose", "↵ add or remove"],
                           onRun: app.runLabelAction, onClose: { app.labelPickerOpen = false })
                .id(app.labelModel.openings)
                .transition(paletteTransition)
                .zIndex(1)
        }
        if app.helpOpen { HelpOverlay().transition(.opacity) }
        if let picker = app.whenPicker { WhenDialog(picker: picker) }
    }
}
