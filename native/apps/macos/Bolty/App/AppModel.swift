import AppKit
import BoltyCore
import Foundation
import Network
import Observation
import UserNotifications

/// The workspace: what BoltyApp.svelte's WorkspaceState owns, backed by the Rust core.
@MainActor
@Observable
final class AppModel {
    enum Phase: Equatable {
        case starting
        case ready
        case failed(String)
    }

    enum Surface { case list, focus, compose, settings }
    private enum Page { case thread(ThreadKey), search(String), settings }

    struct Toast: Equatable {
        enum Affordance { case none, undoButton, commandZ }

        let id = UUID()
        let message: String
        var affordance: Affordance = .none
    }

    struct UndoEntry {
        let id = UUID()
        let label: String
        let at = Date.now
        let run: @MainActor () async -> Void
    }

    struct CopyRecord {
        let key: ThreadKey
        let whole: Bool
        let at: Date
        var mail: CopiedMail?
    }

    /// How long the copy toast stays, and so how long a second ⌘C copies the conversation.
    static let copyToastSeconds: Double = 5

    struct UndoSend: Equatable {
        let draftId: String
        let at = Date.now
        var secondsLeft: Int
    }

    // MARK: State

    private(set) var phase: Phase = .starting
    private(set) var core: BoltyCore?
    private(set) var accounts: [AccountSummary] = [] {
        didSet { if railDrag.isActive { railDrag = railDrag.reduced(.accountsChanged(ids: accounts.map(\.id))) } }
    }
    private(set) var mailboxes: [Mailbox] = []
    private(set) var syncStates: [String: SyncState] = [:]
    /// Problems the user closed; each may show again once it has cleared.
    private var dismissedProblems: Set<String> = []
    private(set) var drafts: [Draft] = []
    /// New mail being written, shown at the top of the inbox.
    /// `accountId:labelId` → user label name, for the row chip.
    private(set) var accountsError: String?
    private(set) var offline = false
    private(set) var isConnecting = false
    var connectError: String?

    private(set) var activeView: ViewId = .inbox
    private(set) var search: String?
    var surface: Surface = .list
    /// The two-finger swipe under way.
    var swipe: NavigationGestures.Swipe?
    /// Pages left by going back, the last one first in line for going forward. Opening anything else clears them.
    @ObservationIgnored private var forward: [Page] = []
    /// Only the list surfaces (lists and search results) carry the account rail.
    var showsRail: Bool { surface != .settings && !(surface == .focus && focus != nil) && !(surface == .compose && composer != nil) }
    /// The open email, the new message and Settings put their own title where the top bar would be.
    var showsTopBar: Bool { showsRail }
    let list = ListModel()
    private(set) var focus: FocusModel? {
        // Its emails stay cached, so they mustn't keep their marks.
        didSet { if oldValue !== focus { oldValue?.find.close() } }
    }
    @ObservationIgnored private(set) var reader: ReaderCache?
    /// Whatever replaces or clears the open draft, it's kept if written in and dropped if not.
    private(set) var composer: ComposerModel? {
        didSet { if oldValue !== composer { oldValue?.close() } }
    }
    @ObservationIgnored private var surfaceBeforeCompose: Surface = .list
    @ObservationIgnored private var lastCopy: CopyRecord?

    var paletteOpen = false {
        didSet {
            if paletteOpen && !oldValue {
                paletteModel.reset()
                awaitField()
            }
            if !paletteOpen && oldValue {
                pendingField = nil
                Self.resignTextFocus()
            }
        }
    }
    let paletteModel = PaletteModel()
    var labelPickerOpen = false {
        didSet {
            if labelPickerOpen && !oldValue {
                labelModel.reset()
                awaitField()
            }
            if !labelPickerOpen && oldValue {
                pendingField = nil
                Self.resignTextFocus()
            }
        }
    }
    let labelModel = PaletteModel(searchesMail: false)
    var searchOpen = false {
        didSet {
            if searchOpen && !oldValue { searchModel.open(query: search ?? "") }
            if !searchOpen && oldValue { Self.resignTextFocus() }
        }
    }
    /// Bumped to put the cursor in the search field.
    var searchFocus = 0 {
        didSet { if !searchModel.fieldFocused { awaitField() } }
    }
    let searchModel = SearchModel()
    let logos = LogoStore()
    var helpOpen = false
    var openMenu: MenuId?
    /// The rail's account drag (AccountRail.swift); a state machine, never scattered flags.
    var railDrag: RailDrag = .idle
    @ObservationIgnored var railSwallowClickUntil = Date.distantPast
    /// The time picker: when to send the open draft, when to be reminded, or when a conversation comes back.
    var whenPicker: WhenPicker? {
        didSet {
            if whenPicker != nil && oldValue == nil { awaitField() }
            if whenPicker == nil && oldValue != nil {
                pendingField = nil
                Self.resignTextFocus()
            }
        }
    }

    /// A field is about to take the keyboard. Keys typed before it does wait for it
    /// (KeyboardController), or they'd run as shortcuts or get lost.
    @MainActor
    struct PendingField {
        let since = Date.now
        /// What has the keyboard until then.
        let previous = TextFocus.current
        var expired: Bool { -since.timeIntervalSinceNow >= 1.5 }
    }

    @ObservationIgnored var pendingField: PendingField?
    func awaitField() { pendingField = PendingField() }

    /// A closed overlay's field editor would otherwise keep swallowing shortcuts.
    static func resignTextFocus() {
        DispatchQueue.main.async { NSApp.keyWindow?.makeFirstResponder(nil) }
    }

    /// The core's preferences. Defaults until `loadSettings` returns, which happens before the first account read.
    private(set) var settings = AppModel.defaultSettings {
        didSet {
            if settings.theme != oldValue.theme { applyTheme() }
            reader?.setOptions(dark: dark, blockTrackers: settings.blockTrackers)
        }
    }
    /// Bumped on every external SettingsChanged so open editors re-read what lives outside `settings` (signatures).
    private(set) var settingsRevision = 0
    var dark: Bool { settings.theme == .dark }
    var palette: Palette { dark ? .dark : .light }
    private(set) var snippets: [Snippet] = []

    private(set) var toast: Toast?
    private(set) var undoStack: [UndoEntry] = []
    private(set) var undoSend: UndoSend?
    /// Accounts the list is narrowed to, as chosen; empty shows every account merged.
    private(set) var accountFilter: [String] {
        didSet { UserDefaults.standard.set(accountFilter, forKey: "accountFilter") }
    }
    /// The filter as query ids: unknown accounts drop out, and all-selected means none (merged).
    var filteredAccountIds: [String] {
        let ids = accounts.map(\.id).filter(accountFilter.contains)
        return ids.count == accounts.count ? [] : ids
    }

    @ObservationIgnored private var eventTask: Task<Void, Never>?
    @ObservationIgnored private var metaReload: Task<Void, Never>?
    @ObservationIgnored private var toastTask: Task<Void, Never>?
    @ObservationIgnored private var undoSendTask: Task<Void, Never>?
    @ObservationIgnored private let settingsSync = SettingsSync()
    @ObservationIgnored private(set) var surfaceBeforeSettings: Surface = .list
    @ObservationIgnored private let pathMonitor = NWPathMonitor()
    @ObservationIgnored private(set) var keyboard: KeyboardController?
    @ObservationIgnored private var gestures: NavigationGestures?

    static let defaultSettings = Settings(
        theme: .dark, senderAvatars: true, autocomplete: true, notifications: true, undoSend: .ten,
        blockTrackers: true, trackOpens: false
    )
    /// Only paints the window in the right theme before the core has answered; `settings` stays the source of truth.
    private static let themeMirrorKey = "themeMirror"

    init() {
        accountFilter = UserDefaults.standard.stringArray(forKey: "accountFilter") ?? []
        paletteModel.app = self
        searchModel.app = self
        if UserDefaults.standard.string(forKey: Self.themeMirrorKey) == "light" { settings.theme = .light }
        NSApplication.shared.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
    }

    private func applyTheme() {
        UserDefaults.standard.set(dark ? "dark" : "light", forKey: Self.themeMirrorKey)
        // Runs from `init` too, before SwiftUI has made the app that `NSApp` points to.
        NSApplication.shared.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
    }

    var signedOutAccount: AccountSummary? { accounts.first(where: \.needsSignIn) }
    /// One signed-in account opens the workspace; signed-out ones get a warning on their rail tile instead of the sign-in screen.
    var hasAccounts: Bool { accounts.contains { !$0.needsSignIn } }
    /// The first account in the user's order sends new mail from All.
    var activeAccount: AccountSummary? { accounts.first }

    /// InboxLoading: an account's first sync (including one just added) is still fetching its inbox.
    var showBootstrapLoading: Bool {
        guard hasAccounts, activeView == .inbox, surface == .list else { return false }
        return syncStates.values.contains { ($0.bootstrap.map { $0.phase != .backfilling }) ?? false }
    }

    var syncNotice: (tone: SyncNoticeBar.Tone, message: String)? {
        if offline {
            return (.info, "You’re offline. Changes will sync when you’re back online.")
        }
        return nil
    }

    /// What is wrong with one account; `id` stays the same for as long as the problem does.
    struct AccountProblem: Equatable, Identifiable {
        let id: String
        let message: String
        /// Set when the account has to sign in again.
        var signIn: String?
    }

    /// Accounts that aren't syncing, in the user's order (sync-status.ts).
    /// With every account signed out, the sign-in screen says so instead.
    private var accountProblems: [AccountProblem] {
        guard hasAccounts else { return [] }
        return accounts.compactMap { account in
            // The core stops syncing a signed-out account, so any error still held for it is old.
            if account.needsSignIn {
                return AccountProblem(
                    id: "\(account.id):sign-in",
                    message: "\(account.email) is signed out and isn’t syncing.",
                    signIn: account.email
                )
            }
            guard let error = syncStates[account.id]?.lastError else { return nil }
            let message = Self.userFacing(error)
            return AccountProblem(id: "\(account.id):\(error)", message: accounts.count > 1 ? "\(account.email): \(message)" : message)
        }
    }

    /// The first problem the user hasn't closed.
    var accountProblem: AccountProblem? {
        offline ? nil : accountProblems.first { !dismissedProblems.contains($0.id) }
    }

    func dismissProblem(_ problem: AccountProblem) { dismissedProblems.insert(problem.id) }

    private func forgetSolvedProblems() {
        dismissedProblems.formIntersection(accountProblems.map(\.id))
    }

    // MARK: Lifecycle

    func start() async {
        guard core == nil else { return }
        let bridge = EventBridge()
        do {
            let core = try BoltyCore(
                config: CoreConfig(
                    dataDir: AppConfig.dataDirectory.path(percentEncoded: false),
                    relayUrl: AppConfig.relayURL,
                    googleClientId: AppConfig.googleClientID,
                    googleClientSecret: AppConfig.googleClientSecret,
                    secrets: AppConfig.secrets,
                    backfillTarget: 2000
                ),
                listener: bridge
            )
            self.core = core
            logos.core = core
            reader = ReaderCache(core: core, dark: dark, blockTrackers: settings.blockTrackers)
            list.onCursorMove = { [weak self] in self?.prefetchAroundCursor() }
            list.onLoadError = { [weak self] message in
                guard let self, !self.list.threads.isEmpty else { return }
                self.showToast(Toast(message: "Couldn’t refresh mail: \(Self.userFacing(message))"))
            }
            eventTask = Task { [weak self] in
                for await event in bridge.stream { self?.handle(event) }
            }
            await loadSettings()
            try await core.start()
            await reloadAccounts()
            await reloadSnippets()
            await reloadMeta()
            reloadList(reset: true)
            phase = .ready
            if let key = threadToOpen {
                threadToOpen = nil
                openFromNotification(key)
            }
            if keyboard == nil {
                keyboard = KeyboardController(app: self)
                gestures = NavigationGestures(app: self)
                observeSystem()
            }
        } catch {
            phase = .failed(error.localizedDescription)
        }
    }

    /// "Restart Bolty" on the start-failure screen: drops the engine and opens a fresh one.
    func restart() async {
        eventTask?.cancel()
        eventTask = nil
        reader = nil
        logos.core = nil
        core = nil
        phase = .starting
        await start()
    }

    private func observeSystem() {
        let center = NSWorkspace.shared.notificationCenter
        center.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.core?.refresh() }
        }
        NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.core?.refresh() }
        }
        pathMonitor.pathUpdateHandler = { [weak self] path in
            Task { @MainActor in self?.offline = path.status != .satisfied }
        }
        pathMonitor.start(queue: .main)
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
    }

    private func handle(_ event: CoreEvent) {
        switch event {
        case .accountsChanged:
            Task { await reloadAccounts() }
        case .mailboxesChanged:
            scheduleMetaReload()
        case .threadsChanged(let accountId, let threadIds):
            list.scheduleReload(core: core, view: activeView, search: search, accountIds: filteredAccountIds)
            scheduleMetaReload()
            reader?.invalidate(accountId: accountId, threadIds: threadIds)
            focus?.refreshIfShowing(accountId: accountId, threadIds: threadIds)
        case .syncStateChanged(let state):
            syncStates[state.accountId] = state
            forgetSolvedProblems()
        case .draftsChanged:
            Task { await reloadDrafts() }
            // Drafts of new mail are rows in the inbox.
            if activeView == .inbox { list.scheduleReload(core: core, view: activeView, search: search, accountIds: filteredAccountIds) }
        // Followed by accountsChanged, which brings up the sign-in gate.
        case .authExpired:
            notify(id: "auth", title: "Bolty", subtitle: "", body: "Gmail sign-in expired. Open Bolty to reconnect.")
        case .newMail(let accountId, let threadId, let from, let subject, let snippet):
            guard settings.notifications else { return }
            notify(id: threadId, title: Sender.displayName(from), subtitle: subject, body: snippet, thread: ThreadKey(accountId: accountId, threadId: threadId))
        case .snoozeWoke(let accountId, let threadId, let subject):
            guard settings.notifications else { return }
            notify(id: threadId, title: "Back in your inbox", subtitle: subject, body: "", thread: ThreadKey(accountId: accountId, threadId: threadId))
        case .settingsChanged:
            settingsRevision += 1
            Task { await loadSettings() }
        case .sendFailed(_, let draftId, let error):
            notify(id: draftId, title: "Message not sent", subtitle: "", body: Self.userFacing(error))
            showToast(Toast(message: "Couldn’t send: \(Self.userFacing(error))"))
        }
    }

    /// The thread of a notification clicked before the app was ready.
    @ObservationIgnored private var threadToOpen: ThreadKey?

    /// Clicking it opens `thread` (AppDelegate).
    private func notify(id: String, title: String, subtitle: String, body: String, thread: ThreadKey? = nil) {
        guard !NSApp.isActive else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.subtitle = subtitle
        content.body = body
        content.sound = .default
        if let thread { content.userInfo = ["account": thread.accountId, "thread": thread.threadId] }
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
    }

    // MARK: Settings

    func loadSettings() async {
        let read = settingsSync.beginRead()
        guard let core, let loaded = try? await core.settings(), settingsSync.accepts(read) else { return }
        settings = loaded
    }

    /// Applies at once, then persists in order; the core echoes SettingsChanged to every other open UI.
    func updateSettings(_ change: (inout Settings) -> Void) {
        var next = settings
        change(&next)
        guard next != settings else { return }
        settingsSync.edit()
        settings = next
        guard let core else { return }
        settingsSync.enqueue(write: { [weak self] in
            do {
                try await core.setSettings(settings: next)
            } catch {
                self?.showToast(Toast(message: "Couldn’t save settings: \(Self.userFacing(error.localizedDescription))"))
            }
        }, settled: { [weak self] in await self?.loadSettings() })
    }

    func toggleTheme() { updateSettings { $0.theme = $0.theme == .dark ? .light : .dark } }

    func reloadSnippets() async {
        guard let core else { return }
        snippets = (try? await core.snippets(accountIds: [])) ?? snippets
    }

    /// Creates the snippet under the default account, or updates `existing` in place.
    func saveSnippet(_ existing: Snippet?, name: String, body: String) async {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = body.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let core, let accountId = existing?.accountId ?? activeAccount?.id, !name.isEmpty, !body.isEmpty else { return }
        do {
            _ = try await core.saveSnippet(id: existing?.id, accountId: accountId, name: name, body: body)
        } catch {
            showToast(Toast(message: "Couldn’t save snippet: \(Self.userFacing(error.localizedDescription))"))
        }
        await reloadSnippets()
    }

    func deleteSnippet(_ id: String) async {
        guard let core else { return }
        do {
            try await core.deleteSnippet(id: id)
        } catch {
            showToast(Toast(message: "Couldn’t delete snippet: \(Self.userFacing(error.localizedDescription))"))
        }
        await reloadSnippets()
    }

    // MARK: Loading

    func reloadAccounts() async {
        guard let core else { return }
        do {
            accounts = try await core.accounts()
            accountsError = nil
            pruneAccountFilter()
            await reloadSnippets()
        } catch {
            if accounts.isEmpty {
                accountsError = error.localizedDescription
            } else {
                showToast(Toast(message: "Couldn’t refresh accounts: \(Self.userFacing(error.localizedDescription))"))
            }
        }
        if !hasAccounts && surface == .settings { surface = .list }
        syncStates = Dictionary(core.syncStates().map { ($0.accountId, $0) }) { $1 }
        forgetSolvedProblems()
        let unread = accounts.reduce(0) { $0 + Int($1.unreadCount) }
        NSApp.dockTile.badgeLabel = unread > 0 ? "\(unread)" : nil
    }

    private func scheduleMetaReload() {
        metaReload?.cancel()
        metaReload = Task {
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled else { return }
            await reloadMeta()
        }
    }

    /// Folder counts.
    func reloadMeta() async {
        guard let core else { return }
        async let boxes = try? core.mailboxes(accountIds: filteredAccountIds)
        if let boxes = await boxes {
            mailboxes = boxes
        }
    }

    func reloadDrafts() async {
        drafts = (try? await core?.drafts(accountIds: filteredAccountIds)) ?? drafts
    }

    /// Keeps the stored filter equal to the effective one, so a removed account can't leave a hidden selection behind.
    private func pruneAccountFilter() {
        guard !accounts.isEmpty, filteredAccountIds != accountFilter else { return }
        accountFilter = filteredAccountIds
    }

    /// The one way to switch accounts (rail, ⌘-click, g digits, All): always stores `ids`, and when the
    /// visible accounts change, behaves like any view change (clears the selection, leaves the reader and composer).
    func setAccountFilter(_ ids: [String]) {
        let before = filteredAccountIds
        accountFilter = ids
        guard filteredAccountIds != before else { return }
        openMenu = nil
        forward = []
        list.clearSelection()
        focus = nil
        composer = nil
        surface = .list
        reloadList(reset: true)
        Task {
            await reloadMeta()
            await reloadDrafts()
        }
    }

    func reloadList(reset: Bool) {
        if reset {
            list.reset(core: core, view: activeView, search: search, accountIds: filteredAccountIds)
        } else {
            list.scheduleReload(core: core, view: activeView, search: search, accountIds: filteredAccountIds)
        }
        if activeView == .drafts { Task { await reloadDrafts() } }
    }

    func loadMore() {
        list.loadMore(core: core, view: activeView, search: search, accountIds: filteredAccountIds)
    }

    func count(for view: ViewId) -> UInt32 {
        guard let box = mailboxes.first(where: { $0.id == view.mailbox }) else { return 0 }
        return box.totalCount
    }

    // MARK: Navigation

    /// Picking the folder whose list is already showing does nothing, so it doesn't reload and flicker.
    func showingList(of view: ViewId) -> Bool {
        activeView == view && search == nil && surface == .list
    }

    func selectView(_ view: ViewId, search: String? = nil) {
        openMenu = nil
        forward = []
        list.clearSelection()
        activeView = view
        self.search = search
        // Results keep the search field in place of the top bar.
        searchOpen = search != nil
        focus = nil
        composer = nil
        surface = .list
        reloadList(reset: true)
    }

    func openThread(at index: Int) {
        guard list.threads.indices.contains(index) else { return }
        list.cursor = index
        let row = list.threads[index]
        if let draftId = row.draftId {
            Task { if let draft = try? await core?.draft(draftId: draftId) { openDraft(draft) } }
            return
        }
        open(row.key)
    }

    func open(_ key: ThreadKey) {
        guard let reader else { return }
        forward = []
        focus = FocusModel(key: key, reader: reader, onUnread: { [weak self] key in
            self?.markRead(key)
        }, onLoadFailed: { [weak self] key, error in
            guard let self, self.focus?.key == key else { return }
            self.backToList()
            self.showToast(Toast(message: Self.userFacing(error.localizedDescription)))
        })
        show(.focus)
        prefetchAroundCursor()
        guard composer == nil, let core else { return }
        // A reply left unsent here reopens under the thread.
        Task {
            guard let draft = try? await core.threadDraft(accountId: key.accountId, threadId: key.threadId),
                  focus?.key == key, composer == nil else { return }
            composer = ComposerModel(restoring: draft, app: self)
        }
    }

    /// From a notification: over whatever is open, keeping a draft being written.
    func openFromNotification(_ key: ThreadKey) {
        guard phase == .ready, hasAccounts else { return threadToOpen = key }
        paletteOpen = false
        labelPickerOpen = false
        whenPicker = nil
        helpOpen = false
        openMenu = nil
        if composer != nil, focus?.key != key { closeComposer() }
        open(key)
    }

    /// Readies the cursor row and its neighbours so opening or j/k is instant.
    func prefetchAroundCursor() {
        guard let reader, !list.threads.isEmpty else { return }
        let c = list.cursor
        let keys = [c, c + 1, c - 1].filter(list.threads.indices.contains)
            .map { list.threads[$0] }.filter { $0.draftId == nil }.map(\.key)
        reader.prefetch(keys)
    }

    func openSettings() {
        guard hasAccounts, surface != .settings else { return }
        surfaceBeforeSettings = surface
        openMenu = nil
        forward = []
        Self.resignTextFocus()
        surface = .settings
    }

    /// Back to where Settings was opened from; the list keeps its scroll because it stays mounted underneath.
    /// Mail surfaces never pull the user out of Settings; they change where Settings returns to.
    private func show(_ target: Surface) {
        if surface == .settings { surfaceBeforeSettings = target } else { surface = target }
    }

    func closeSettings() {
        guard surface == .settings else { return }
        openMenu = nil
        Self.resignTextFocus()
        switch surfaceBeforeSettings {
        case .focus where focus != nil: surface = .focus
        case .compose where composer != nil: surface = .compose
        default: surface = .list
        }
    }

    func backToList() {
        if composer != nil { closeComposer() }
        show(.list)
        focus = nil
    }

    /// Dialogs over the page keep it where it is.
    private var canNavigate: Bool {
        phase == .ready && hasAccounts && !paletteOpen && !labelPickerOpen && !helpOpen && whenPicker == nil && LinkPrompt.current == nil
    }
    var canGoBack: Bool { canNavigate && (surface != .list || search != nil) }
    var canGoForward: Bool { canNavigate && surface != .compose && !forward.isEmpty }

    /// Leaves the open page for the one under it, as Esc does.
    func goBack() {
        guard canGoBack else { return }
        openMenu = nil
        var ahead = forward
        switch surface {
        case .settings:
            closeSettings()
            ahead.append(.settings)
        case .compose:
            closeComposer()
            ahead = []
        case .focus:
            let key = focus?.key
            backToList()
            if let key { ahead.append(.thread(key)) }
        case .list:
            let query = search
            closeSearch()
            if let query { ahead.append(.search(query)) }
        }
        forward = ahead
    }

    func goForward() {
        guard canGoForward, let page = forward.last else { return }
        openMenu = nil
        let ahead = Array(forward.dropLast())
        switch page {
        case .thread(let key): reopen(key)
        case .search(let query): selectView(.all, search: query)
        case .settings: openSettings()
        }
        forward = ahead
    }

    /// j/k inside the reader jumps straight to the neighbouring conversation.
    func focusStep(_ direction: Int) {
        guard let next = readerStep(from: list.cursor, direction) else { return }
        let target = list.threads[next]
        guard target.key != focus?.key else { return }
        list.cursor = next
        open(target.key)
    }

    /// Draft rows open the composer, not the reader, so the reader steps past them.
    private func readerStep(from index: Int, _ direction: Int) -> Int? {
        var next = index + direction
        while list.threads.indices.contains(next), list.threads[next].draftId != nil { next += direction }
        return list.threads.indices.contains(next) ? next : nil
    }

    // MARK: Targets

    var currentThread: ThreadSummary? {
        if surface == .focus, let thread = focus?.detail?.thread { return thread }
        return list.current
    }

    /// Action keys hit the open thread in focus, else the selection, else the cursor row.
    /// Draft rows aren't threads: they can only be trashed, so other actions pass them by.
    func targetKeys(drafts: Bool = false) -> [ThreadKey] {
        if surface == .focus, let key = focus?.key { return [key] }
        let rows = list.selecting ? list.threads.filter { list.selection.contains($0.key) } : list.current.map { [$0] } ?? []
        return rows.filter { drafts || $0.draftId == nil }.map(\.key)
    }

    func targetThreads() -> [ThreadSummary] {
        let keys = Set(targetKeys())
        let visible = list.threads.filter { keys.contains($0.key) }
        if !visible.isEmpty { return visible }
        if let open = focus?.detail?.thread, keys.contains(open.key) { return [open] }
        return []
    }

    // MARK: Mutations

    enum RowAction { case archive, star, delete, restore, read, unread }

    func act(_ action: RowAction, commandZ: Bool = false) {
        let keys = targetKeys(drafts: action == .delete || action == .restore)
        guard !keys.isEmpty else { return }
        Task { await run(action, keys: keys, commandZ: commandZ) }
    }

    private func run(_ action: RowAction, keys: [ThreadKey], commandZ: Bool) async {
        switch action {
        case .archive:
            await mutate(keys, .archive, label: "Archived", inverse: .moveToInbox, commandZ: commandZ)
        case .star:
            let rows = targetThreads()
            let starred = !(!rows.isEmpty && rows.allSatisfy(\.starred))
            await mutate(keys, starred ? .star : .unstar, label: starred ? "Starred" : "Unstarred",
                   inverse: starred ? .unstar : .star, commandZ: commandZ)
        case .delete:
            await mutate(keys, .trash, label: "Moved to Trash", inverse: .restore, commandZ: commandZ)
        case .restore:
            await mutate(keys, .restore, label: "Restored to Inbox", inverse: .trash, commandZ: commandZ)
        case .read:
            await mutate(keys, .markRead, label: "Marked read", inverse: .markUnread, commandZ: commandZ)
        case .unread:
            if await mutate(keys, .markUnread, label: "Marked unread", inverse: .markRead, commandZ: commandZ), surface == .focus {
                backToList()
            }
        }
    }

    /// Applies the action first; undo and the toast only appear once it succeeded.
    @discardableResult
    private func mutate(
        _ keys: [ThreadKey], _ action: ThreadAction, label: String, inverse: ThreadAction,
        commandZ: Bool
    ) async -> Bool {
        let reopen = leavesView(action: action, view: activeView) ? leaveFocusForRemoval() : nil
        guard await perform(action, on: keys) else {
            if let reopen { self.reopen(reopen) }
            return false
        }
        pushUndo(label) { [weak self] in
            guard await self?.perform(inverse, on: keys) == true else { return }
            if let reopen { self?.reopen(reopen) }
        }
        showToast(Toast(
            message: keys.count > 1 ? "\(label) · \(keys.count) conversations" : label,
            affordance: commandZ ? .commandZ : .undoButton
        ))
        if surface != .focus { list.clearSelection() }
        return true
    }

    /// The open thread is leaving this view, so the reader moves to the next one (or back to the list); undo brings it back.
    private func leaveFocusForRemoval() -> ThreadKey? {
        guard surface == .focus, let key = focus?.key else { return nil }
        let threads = list.threads
        guard let index = threads.firstIndex(where: { $0.key == key }),
              let next = readerStep(from: index, 1) ?? readerStep(from: index, -1)
        else {
            backToList()
            return key
        }
        // The cursor indexes the list after the removed row is gone.
        list.cursor = next > index ? next - 1 : next
        open(threads[next].key)
        return key
    }

    private func reopen(_ key: ThreadKey) {
        if let index = list.threads.firstIndex(where: { $0.key == key }) { list.cursor = index }
        open(key)
    }

    /// Rolls the optimistic change back and toasts on failure; false then.
    @discardableResult
    func perform(_ action: ThreadAction, on keys: [ThreadKey]) async -> Bool {
        guard let core, !keys.isEmpty else { return true }
        list.applyOptimistic(Set(keys), action: action, view: activeView)
        do {
            try await withThrowingTaskGroup(of: Void.self) { group in
                for (accountId, ids) in Dictionary(grouping: keys, by: \.accountId).mapValues({ $0.map(\.threadId) }) {
                    group.addTask { try await core.perform(accountId: accountId, threadIds: ids, action: action) }
                }
                try await group.waitForAll()
            }
            return true
        } catch {
            showToast(Toast(message: "Couldn’t apply: \(Self.userFacing(error.localizedDescription))"))
            reloadList(reset: false)
            return false
        }
    }

    private func markRead(_ key: ThreadKey) {
        Task { await perform(.markRead, on: [key]) }
    }



    func snooze(until wakeAt: Int64, kind: SnoozeKind) {
        let keys = targetKeys()
        guard let core, !keys.isEmpty else { return }
        list.clearSelection()
        let reopen = leaveFocusForRemoval()
        list.remove(Set(keys))
        let label = kind == .snooze ? "Snoozed" : "Follow-up set"
        Task {
            do {
                for key in keys {
                    try await core.snooze(accountId: key.accountId, threadId: key.threadId, wakeAt: wakeAt, kind: kind)
                }
            } catch {
                showToast(Toast(message: "Couldn’t snooze: \(Self.userFacing(error.localizedDescription))"))
                reloadList(reset: false)
                if let reopen { self.reopen(reopen) }
                return
            }
            pushUndo(label) { [weak self] in
                do {
                    for key in keys { try await core.unsnooze(accountId: key.accountId, threadId: key.threadId) }
                } catch {
                    self?.showToast(Toast(message: "Couldn’t undo: \(Self.userFacing(error.localizedDescription))"))
                    return
                }
                if let reopen { self?.reopen(reopen) }
            }
            showToast(Toast(message: label, affordance: .undoButton))
        }
    }

    /// User labels on the targets' accounts; checked when every target that can take it has it.
    /// A name no label has yet adds a row to create it; the query as its keywords keeps it through the filter.
    var labelActions: [PaletteAction] {
        let targets = targetThreads()
        let labels = mailboxes.compactMap { box -> PaletteAction? in
            guard box.system == nil else { return nil }
            let has = targets.compactMap { thread in
                box.labelRefs.first { $0.accountId == thread.accountId }.map { thread.labelIds.contains($0.labelId) }
            }
            guard !has.isEmpty else { return nil }
            return PaletteAction(id: box.id, label: box.name, group: "", checked: has.allSatisfy { $0 })
        }
        let name = labelModel.query.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty, !labels.contains(where: { $0.label.lowercased() == name.lowercased() }) else { return labels }
        return labels + [PaletteAction(id: "create:\(name)", label: "Create label “\(name)”", group: "", keywords: labelModel.query)]
    }

    func runLabelAction(_ action: PaletteAction) {
        labelPickerOpen = false
        if action.id.hasPrefix("create:") {
            let name = String(action.id.dropFirst("create:".count))
            Task { await createLabel(name) }
            return
        }
        guard let box = mailboxes.first(where: { $0.id == action.id }) else { return }
        Task { await toggleLabel(name: box.name, refs: box.labelRefs) }
    }

    /// Creates the label on each target's account, then adds it to the targets.
    private func createLabel(_ name: String) async {
        let accountIds = Set(targetThreads().map(\.accountId))
        guard let core, !accountIds.isEmpty else { return }
        do {
            var refs: [LabelRef] = []
            var created = name
            for accountId in accountIds {
                let label = try await core.createLabel(accountId: accountId, name: name)
                refs.append(LabelRef(accountId: label.accountId, labelId: label.id))
                created = label.name
            }
            await toggleLabel(name: created, refs: refs, adding: true)
        } catch {
            showToast(Toast(message: "Couldn’t create label: \(Self.userFacing(error.localizedDescription))"))
        }
    }

    /// Adds the label to the targets, or removes it when they all have it. Each account has its own id for the label.
    private func toggleLabel(name: String, refs: [LabelRef], adding: Bool = false) async {
        let id = { (thread: ThreadSummary) in refs.first { $0.accountId == thread.accountId }?.labelId }
        let rows = targetThreads().filter { id($0) != nil }
        guard !rows.isEmpty else { return }
        let has = { (thread: ThreadSummary) in thread.labelIds.contains(id(thread)!) }
        let removing = !adding && rows.allSatisfy(has)
        let byLabelId = Dictionary(grouping: removing ? rows : rows.filter { !has($0) }) { id($0)! }.mapValues { $0.map(\.key) }
        let apply = { [weak self] (add: Bool) async -> Bool in
            guard let self else { return false }
            var ok = true
            for (labelId, keys) in byLabelId {
                let action: ThreadAction = add ? .addLabels(labelIds: [labelId]) : .removeLabels(labelIds: [labelId])
                if !(await perform(action, on: keys)) { ok = false }
            }
            return ok
        }
        guard await apply(!removing) else { return }
        let message = "\(removing ? "Removed" : "Added") “\(name)”"
        pushUndo(message) { _ = await apply(removing) }
        showToast(Toast(
            message: rows.count > 1 ? "\(message) · \(rows.count) conversations" : message,
            affordance: .undoButton
        ))
        if surface != .focus { list.clearSelection() }
    }

    // MARK: Undo + toast

    @discardableResult
    private func pushUndo(_ label: String, run: @escaping @MainActor () async -> Void) -> UUID {
        let entry = UndoEntry(label: label, run: run)
        undoStack = Array(undoStack.suffix(9)) + [entry]
        return entry.id
    }

    func runUndo() {
        guard let entry = undoStack.popLast() else { return }
        list.expectRestoredRows()
        // The restored rows are the confirmation; the action's toast goes with them.
        dismissToast()
        Task { await entry.run() }
    }

    /// ⌘Z. A send still in its undo window is the last action, unless something was done since.
    func undoLast() {
        if let undoSend, undoSend.at >= undoStack.last?.at ?? .distantPast {
            cancelSend()
        } else {
            runUndo()
        }
    }

    func showToast(_ toast: Toast, duration: Duration = .milliseconds(2200)) {
        self.toast = toast
        toastTask?.cancel()
        toastTask = Task {
            try? await Task.sleep(for: duration)
            guard !Task.isCancelled, self.toast?.id == toast.id else { return }
            self.toast = nil
        }
    }

    func dismissToast() {
        toastTask?.cancel()
        toast = nil
    }

    // MARK: Compose

    func compose() {
        guard let core, let account = composeAccount else { return }
        awaitField()
        Task {
            guard let draft = try? await core.compose(accountId: account.id, mode: .new, threadId: nil) else { return pendingField = nil }
            presentComposer(ComposerModel(draft: draft, mode: .new, app: self))
        }
    }

    /// New mail from a `mailto:` link in an email, from the account reading it.
    func compose(mailto url: String, from accountId: String) {
        guard let core else { return }
        Task {
            guard let draft = try? await core.composeMailto(accountId: accountId, url: url) else { return }
            presentComposer(ComposerModel(draft: draft, mode: .new, app: self))
        }
    }

    /// The open thread, else the cursor row; ⌘C again within the toast copies the whole conversation (shortcuts.ts).
    func copyMessage() {
        guard let core, let thread = currentThread, thread.draftId == nil else { return }
        let key = thread.key
        let whole = lastCopy.map { $0.key == key && !$0.whole && Date.now.timeIntervalSince($0.at) < Self.copyToastSeconds } == true
            && thread.messageCount > 1
        let at = Date.now
        lastCopy = CopyRecord(key: key, whole: whole, at: at)
        Task {
            do {
                let mail = try await core.copyThread(accountId: key.accountId, threadId: key.threadId, whole: whole)
                let board = NSPasteboard.general
                board.clearContents()
                board.setString(mail.html, forType: .html)
                board.setString(mail.text, forType: .string)
                if lastCopy?.at == at { lastCopy?.mail = mail }
                let message = whole
                    ? "Conversation copied to clipboard. Hit ⌘V to use as new draft."
                    : thread.messageCount > 1
                        ? "Message copied to clipboard. Hit ⌘V to use as new draft. Hit ⌘C again to copy conversation."
                        : "Message copied to clipboard. Hit ⌘V to use as new draft."
                showToast(Toast(message: message), duration: .seconds(Self.copyToastSeconds))
            } catch {
                if lastCopy?.at == at { lastCopy = nil }
                showToast(Toast(message: "Couldn’t copy: \(Self.userFacing(error.localizedDescription))"))
            }
        }
    }

    /// Pasting outside a text field starts new mail; Bolty's own copy brings its subject.
    func pasteAsDraft() {
        guard let core, let account = composeAccount,
              let text = NSPasteboard.general.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !text.isEmpty
        else { return }
        let mail = lastCopy?.mail
        let ours = mail?.text.trimmingCharacters(in: .whitespacesAndNewlines) == text
        Task {
            guard let draft = try? await core.composePasted(
                accountId: account.id, subject: ours ? mail!.subject : "", text: ours ? mail!.draftText : text
            ) else { return }
            presentComposer(ComposerModel(draft: draft, mode: .new, app: self))
        }
    }

    func startReply(_ mode: ComposeMode) {
        guard let core else { return }
        let key: ThreadKey
        if surface == .focus, let focused = focus?.key {
            key = focused
        } else if let current = list.current {
            key = current.key
            open(key)
        } else {
            return
        }
        awaitField()
        Task {
            guard let draft = try? await core.compose(accountId: key.accountId, mode: mode, threadId: key.threadId) else { return pendingField = nil }
            presentComposer(ComposerModel(draft: draft, mode: mode, app: self))
        }
    }

    func openDraft(_ draft: Draft) {
        presentComposer(ComposerModel(restoring: draft, app: self))
    }

    /// Replies and forwards open under their thread in the reader; new mail gets its own page (actions.ts).
    private func presentComposer(_ model: ComposerModel) {
        if surface != .compose { surfaceBeforeCompose = surface }
        forward = []
        // The draft already open keeps its unsaved edits, readdressed for this reply mode.
        if let open = composer, open.draftId == model.draftId {
            open.to = model.to
            open.cc = model.cc
        } else {
            composer = model
        }
        if let key = model.threadKey {
            if focus?.key != key { open(key) }
            show(.focus)
        } else {
            show(.compose)
        }
    }

    /// An inline reply leaves the reader where it is; the new-message page returns to where compose started.
    private func leaveComposer() {
        composer = nil
        if surface == .compose { surface = surfaceBeforeCompose == .focus && focus != nil ? .focus : .list }
    }

    /// The draft stays in the inbox or on its thread if anything's written.
    func closeComposer() {
        Self.resignTextFocus()
        leaveComposer()
    }

    func discardComposer() {
        Self.resignTextFocus()
        composer?.discard()
        leaveComposer()
    }

    /// Applies the picked time.
    func pickWhen(_ at: Int64) {
        guard let picker = whenPicker, at > Date.now.ms else { return }
        whenPicker = nil
        switch picker.purpose {
        case .sendLater: composer?.send(at: at)
        case .remind: composer?.remindAt = at
        case .snooze: snooze(until: at, kind: picker.kind)
        }
    }

    /// Sends after the undo window, or at `at` for send later, once `pending` has finished.
    func send(_ draft: Draft, at: Int64? = nil, after pending: Task<Void, Never>? = nil) {
        guard let core else { return }
        Self.resignTextFocus()
        leaveComposer()
        Task {
            await pending?.value
            do {
                let delay = at.map { max(0, $0 - Date.now.ms) } ?? settings.undoSend.ms
                let queued = try await core.sendDraft(draft: draft, delayMs: delay)
                if let at {
                    showToast(Toast(message: "Send scheduled for \(DateText.dateTime(Date(ms: at)))"))
                } else {
                    startUndoSendCountdown(queued.id, delayMs: delay)
                }
            } catch {
                showToast(Toast(message: "Couldn’t send: \(Self.userFacing(error.localizedDescription))"))
                presentComposer(ComposerModel(restoring: draft, app: self))
            }
        }
    }

    private func startUndoSendCountdown(_ draftId: String, delayMs: Int64) {
        undoSendTask?.cancel()
        undoSend = UndoSend(draftId: draftId, secondsLeft: Int(delayMs / 1000))
        undoSendTask = Task {
            while let state = undoSend, state.secondsLeft > 0 {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled else { return }
                undoSend?.secondsLeft -= 1
            }
            undoSend = nil
        }
    }

    func cancelSend() {
        guard let core, let state = undoSend else { return }
        undoSendTask?.cancel()
        undoSend = nil
        Task {
            do {
                guard let draft = try await core.cancelSend(draftId: state.draftId) else {
                    return showToast(Toast(message: "Already sent"))
                }
                presentComposer(ComposerModel(restoring: draft, app: self))
            } catch {
                showToast(Toast(message: "Couldn’t undo: \(Self.userFacing(error.localizedDescription))"))
            }
        }
    }

    // MARK: Accounts

    /// Shows the new order at once, then persists it; a failed write reloads the stored order.
    func reorderAccounts(_ ids: [String]) {
        let byId = Dictionary(uniqueKeysWithValues: accounts.map { ($0.id, $0) })
        accounts = ids.compactMap { byId[$0] }
        guard let core else { return }
        Task {
            do {
                try await core.setAccountOrder(ids: ids)
            } catch {
                showToast(Toast(message: "Couldn’t reorder accounts: \(Self.userFacing(error.localizedDescription))"))
                await reloadAccounts()
            }
        }
    }

    /// `loginHint` preselects that Google account, to sign a signed-out account in again.
    func connectAccount(loginHint: String? = nil) async {
        guard let core, !isConnecting else { return }
        openMenu = nil
        isConnecting = true
        connectError = nil
        defer { isConnecting = false }
        do {
            _ = try await core.connectAccount(opener: BrowserOpener(), loginHint: loginHint)
            NSApp.activate()
            await reloadAccounts()
            await reloadMeta()
            reloadList(reset: true)
        } catch CoreError.Cancelled {
            return
        } catch {
            connectError = error.localizedDescription
            if hasAccounts {
                showToast(Toast(message: "Couldn’t sign in: \(Self.userFacing(error.localizedDescription))"), duration: .seconds(5))
            }
        }
    }

    func disconnect(_ accountId: String) async {
        guard let core else { return }
        openMenu = nil
        do {
            try await core.disconnectAccount(accountId: accountId)
        } catch {
            showToast(Toast(message: "Couldn’t remove account: \(Self.userFacing(error.localizedDescription))"))
            return
        }
        dropNavigation(of: accountId)
        await reloadAccounts()
        await reloadMeta()
        reloadList(reset: true)
    }

    /// Clears the reader and composer that belong to a removed account, and any return surface that pointed at them.
    private func dropNavigation(of accountId: String) {
        forward = []
        if let open = composer, open.accountId == accountId || open.threadKey?.accountId == accountId {
            open.discard()
            composer = nil
            if surface == .compose { surface = .list }
            if surfaceBeforeSettings == .compose { surfaceBeforeSettings = .list }
        }
        if focus?.key.accountId == accountId {
            focus = nil
            if surface == .focus { surface = .list }
            if surfaceBeforeSettings == .focus { surfaceBeforeSettings = .list }
            if surfaceBeforeCompose == .focus { surfaceBeforeCompose = .list }
        }
    }

    static func userFacing(_ message: String) -> String {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.count > 160 ? String(trimmed.prefix(157)) + "…" : trimmed
    }
}

/// Orders settings writes and decides when a read of the core may overwrite what is on screen.
@MainActor
final class SettingsSync {
    struct Read { let seq: Int; let edits: Int; let duringWrite: Bool }

    private var edits = 0
    private var reads = 0
    private var inFlight = 0
    private var tail: Task<Void, Never>?

    /// Marks a local edit; reads that started earlier are now stale.
    func edit() { edits += 1 }

    /// Call before reading the core.
    func beginRead() -> Read {
        reads += 1
        return Read(seq: reads, edits: edits, duringWrite: inFlight > 0)
    }

    /// A read applies only if it began with no write pending, no edit or write happened since, and no newer read began.
    func accepts(_ read: Read) -> Bool {
        !read.duringWrite && read.edits == edits && read.seq == reads && inFlight == 0
    }

    /// Runs `write` after earlier writes; `settled` runs once the queue drains.
    func enqueue(write: @escaping @MainActor () async -> Void, settled: @escaping @MainActor () async -> Void) {
        inFlight += 1
        let previous = tail
        tail = Task {
            await previous?.value
            await write()
            inFlight -= 1
            if inFlight == 0 { Task { await settled() } }
        }
    }
}
