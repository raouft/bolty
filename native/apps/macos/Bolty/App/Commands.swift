import AppKit
import BoltyCore

/// Runs the shared `Command`s (bolty_model::ui) from keys and the palette; packages/ui does the same.
extension AppModel {
    func run(_ command: Command) {
        // An open thread covers the list, so nothing in the list gets selected from there.
        if surface == .focus {
            switch command {
            case .selectAll: return selectEmailText()
            case .invertSelection, .extendDown, .extendUp, .toggleSelect, .selectRange, .selectSameSender: return
            default: break
            }
        }
        switch command {
        case .openPalette: paletteOpen = true
        case .openSearch:
            openMenu = nil
            searchOpen = true
            searchFocus += 1
        case .openHelp: helpOpen = true
        case .openSettings: openSettings()
        case .undo: undoLast()
        case .selectAll: list.selectAll()
        case .invertSelection: list.invertSelection()
        case .open:
            if surface == .focus { startReply(.reply) } else if list.current != nil { openThread(at: list.cursor) }
        case .down: step(1)
        case .up: step(-1)
        case .top: list.cursor = 0
        case .bottom: list.cursor = max(0, list.threads.count - 1)
        case .extendDown: list.extend(1)
        case .extendUp: list.extend(-1)
        case .toggleSelect: if let current = list.current { list.toggle(current.key, index: list.cursor) }
        case .selectRange: if let anchor = list.lastAnchor { list.selectRange(from: anchor, to: list.cursor) }
        case .selectSameSender: if let current = list.current { list.selectSameSender(as: current) }
        case .goTo(let view):
            guard !showingList(of: view) else { return }
            selectView(view)
            showToast(Toast(message: view.label))
        case .showAccounts(let slot): showRailSlot(Int(slot))
        case .archive: act(.archive)
        case .snooze: if !targetKeys().isEmpty { whenPicker = WhenPicker(.snooze, core: core) }
        case .label: if !targetKeys().isEmpty { labelPickerOpen = true }
        case .star: act(.star)
        case .trash: act(activeView == .trash ? .restore : .delete)
        case .markRead: act(.read)
        case .markUnread: act(.unread)
        case .reply: startReply(.reply)
        case .replyAll: startReply(.replyAll)
        case .forward: startReply(.forward)
        case .copyMessage: copyMessage()
        case .openInGmail: openInGmail()
        case .findInThread: if surface == .focus { openFind() } else { run(.openSearch) }
        case .compose: compose()
        case .toggleTheme: toggleTheme()
        case .toggleAvatars: updateSettings { $0.senderAvatars.toggle() }
        case .toggleAutocomplete: updateSettings { $0.autocomplete.toggle() }
        case .connectAccount: Task { await connectAccount() }
        case .signOut: if let id = activeAccount?.id { Task { await disconnect(id) } }
        }
    }

    /// Selects the email with the keyboard, else the thread's newest.
    private func selectEmailText() {
        guard let web = EmailBody.focused ?? focus?.newestBody?.webView else { return }
        web.window?.makeFirstResponder(web)
        web.selectAll(nil)
    }

    /// The open thread, else the cursor row, in the browser (shortcuts.ts).
    private func openInGmail() {
        guard let thread = currentThread, thread.draftId == nil,
              let email = accounts.first(where: { $0.id == thread.accountId })?.email,
              let url = UI.gmailThreadURL(email: email, threadId: thread.id) else { return }
        NSWorkspace.shared.open(url)
    }

    private func step(_ direction: Int) {
        if surface == .focus {
            focusStep(direction)
        } else if !list.threads.isEmpty {
            list.cursor = min(max(list.cursor + direction, 0), list.threads.count - 1)
        }
    }
}

extension AppModel {
    var paletteActions: [PaletteAction] {
        let current = currentThread
        // Read/unread: only the one that applies to what it would act on, like the bulk bar.
        let allRead = targetThreads().allSatisfy { !$0.unread }
        var actions: [PaletteAction] = []
        for entry in UI.spec.palette {
            if entry.scope == .thread && current == nil { continue }
            if entry.action == .findInThread && surface != .focus { continue }
            if entry.action == (allRead ? .markRead : .markUnread) { continue }
            if entry.scope == .account && activeAccount == nil { continue }
            let on = (entry.action == .toggleTheme && dark) || (entry.action == .toggleAvatars && settings.senderAvatars)
                || (entry.action == .toggleAutocomplete && settings.autocomplete)
            actions.append(PaletteAction(
                id: entry.id,
                label: on ? entry.labelOn ?? entry.label : entry.label,
                group: entry.group.isEmpty ? "On “\(current?.subject.prefix(42) ?? "")”" : entry.group,
                keywords: entry.keywords,
                shortcut: entry.keys.isEmpty ? nil : entry.keys,
                command: entry.action
            ))
        }
        return actions
    }

    func runPaletteAction(_ action: PaletteAction) {
        paletteOpen = false
        if let command = action.command {
            run(command)
            return
        }
        guard let sep = action.id.firstIndex(of: ":") else { return }
        let kind = action.id[..<sep]
        let arg = String(action.id[action.id.index(after: sep)...])
        switch kind {
        case "thread":
            let parts = arg.split(separator: "\u{1F}", maxSplits: 1).map(String.init)
            if parts.count == 2 { open(ThreadKey(accountId: parts[0], threadId: parts[1])) }
        case "search":
            selectView(.all, search: arg.removingPercentEncoding ?? arg)
        default:
            break
        }
    }
}
