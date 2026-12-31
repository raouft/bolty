import AppKit
import BoltyCore
import QuickLookUI
import WebKit

/// workspace/shortcuts.ts on an NSEvent monitor. Single-letter keys are ignored while a
/// text field has focus; ⌘K and the overlays' own keys always work.
@MainActor
final class KeyboardController {
    private weak var app: AppModel?
    private var monitors: [Any] = []
    /// First key of a sequence, waiting for the second.
    private var armed: String?
    private var armTimer: Task<Void, Never>?
    /// Keys typed before the field they're meant for took the keyboard.
    private var held: [NSEvent] = []

    init(app: AppModel) {
        self.app = app
        monitors.append(NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self else { return event }
            nonisolated(unsafe) let unsafeEvent = event
            let consumed = MainActor.assumeIsolated { self.handle(unsafeEvent) }
            return consumed ? nil : event
        } as Any)
        monitors.append(NSEvent.addLocalMonitorForEvents(matching: .mouseMoved) { [weak self] event in
            MainActor.assumeIsolated { self?.app?.list.mouseMoved = true }
            return event
        } as Any)
    }

    private var isTyping: Bool {
        NSApp.keyWindow?.firstResponder is NSTextView
    }

    /// Returns true when the event was consumed.
    private func handle(_ event: NSEvent) -> Bool {
        // Quick Look closes itself with Esc and Space, and moves between files with the arrows.
        guard let app, event.window?.isKeyWindow == true, !(event.window is QLPreviewPanel), app.hasAccounts else { return false }
        if let pending = app.pendingField {
            // The field may have had the keyboard and closed again with no key typed.
            if held.isEmpty, pending.expired || TextFocus.moved(from: pending.previous) {
                app.pendingField = nil
            } else {
                held.append(event)
                if held.count == 1 { releaseHeld(app) }
                return true
            }
        }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let command = flags.contains(.command) || flags.contains(.control)
        let key = event.charactersIgnoringModifiers ?? ""
        let lower = key.lowercased()

        if event.keyCode == KeyCode.escape && app.cancelRailDrag() { return true }

        // The box for a link's address keeps its own keys.
        if LinkPrompt.current != nil {
            if event.keyCode == KeyCode.escape { LinkPrompt.current?.close(); return true }
            return false
        }

        if command, !app.paletteOpen, app.composer != nil,
           let body = NSApp.keyWindow?.firstResponder as? PlaceholderTextView, body.isRichText, body.format(event) { return true }

        if command && lower == "k" {
            app.paletteOpen.toggle()
            return true
        }

        if app.paletteOpen {
            return handlePalette(event, model: app.paletteModel, actions: app.paletteActions,
                                 run: app.runPaletteAction, close: { app.paletteOpen = false })
        }
        if app.labelPickerOpen {
            return handlePalette(event, model: app.labelModel, actions: app.labelActions,
                                 run: app.runLabelAction, close: { app.labelPickerOpen = false })
        }
        if app.searchOpen && app.searchModel.fieldFocused { return handleSearch(event, app: app) }

        if let picker = app.whenPicker {
            if event.keyCode == KeyCode.escape { app.whenPicker = nil; return true }
            // The custom date picker keeps its own arrows and Return.
            guard let field = picker.field, NSApp.keyWindow?.firstResponder === field else { return false }
            switch event.keyCode {
            case KeyCode.down: picker.move(1)
            case KeyCode.up: picker.move(-1)
            case KeyCode.returnKey: if let row = picker.activeRow { app.pickWhen(row.at) }
            default: return false
            }
            return true
        }

        if app.surface == .settings { return handleSettings(event, app: app) }

        if let handled = handleFind(event, app: app) { return handled }

        if let composer = app.composer {
            // An open suggestion list owns the arrows, Return, Tab and Esc (RecipientInput.svelte).
            let suggestions = composer.suggestions
            if suggestions.isOpen && !command {
                switch event.keyCode {
                case KeyCode.down: suggestions.move(1); return true
                case KeyCode.up: suggestions.move(-1); return true
                case KeyCode.returnKey, KeyCode.tab: suggestions.acceptActive(); return true
                case KeyCode.escape: suggestions.dismiss(); return true
                default: break
                }
            }
            if event.keyCode == KeyCode.escape {
                // The send menu closes first, not the draft.
                if app.openMenu != nil { app.openMenu = nil; return true }
                if let body = NSApp.keyWindow?.firstResponder as? PlaceholderTextView, body.dismissSuggestion() { return true }
                // From a reply, straight to the list, as from any thread; its × closes only the reply.
                if app.surface == .focus { app.backToList() } else { app.closeComposer() }
                return true
            }
            if command && event.keyCode == KeyCode.returnKey { composer.send(); return true }
            if command && flags.contains(.shift) && event.keyCode == KeyCode.comma { app.discardComposer(); return true }
            if command && flags.contains(.shift) && event.keyCode == KeyCode.c { composer.reveal(.cc); return true }
            if command && flags.contains(.shift) && event.keyCode == KeyCode.b { composer.reveal(.bcc); return true }
            return false
        }

        if isTyping { return false }

        if command && !flags.contains(.option) && !flags.contains(.shift) && event.keyCode == KeyCode.v {
            app.pasteAsDraft()
            return true
        }

        if command || flags.contains(.option) {
            // ⌥ changes the typed character ("å"), so match the physical A key.
            let physical = flags.contains(.option) && event.keyCode == KeyCode.a ? "a" : lower
            guard let bound = UI.command(key: physical, shift: false, command: command, option: flags.contains(.option), after: nil)
            else { return false }
            // Selected text copies as usual; with nothing selected, ⌘C copies the message.
            if bound == .copyMessage, let web = EmailBody.focused {
                web.evaluateJavaScript("getSelection().toString()") { [weak app] selected, _ in
                    if let text = selected as? String, !text.isEmpty {
                        NSApp.sendAction(#selector(NSText.copy(_:)), to: web, from: nil)
                    } else {
                        app?.copyMessage()
                    }
                }
                return true
            }
            // Selected header text too. SwiftUI doesn't say what's selected, only whether a copy took anything.
            if bound == .copyMessage {
                let board = NSPasteboard.general
                let before = board.changeCount
                if NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil), board.changeCount != before { return true }
            }
            app.run(bound)
            return true
        }

        if event.keyCode == KeyCode.escape {
            if app.helpOpen { app.helpOpen = false }
            else if app.openMenu != nil { app.openMenu = nil }
            else if app.surface == .focus { app.backToList() }
            else if app.list.selecting { app.list.clearSelection() }
            else if app.search != nil { app.selectView(.inbox) }
            else if app.searchOpen { app.searchOpen = false }
            return true
        }

        if app.helpOpen {
            if key == "?" { app.helpOpen = false }
            return true
        }

        let first = armed
        armed = nil
        armTimer?.cancel()
        let named: String? = switch event.keyCode {
        case KeyCode.tab: "Tab"
        case KeyCode.returnKey: "Enter"
        case KeyCode.down: "ArrowDown"
        case KeyCode.up: "ArrowUp"
        default: nil
        }
        let shift = flags.contains(.shift)
        let lookup = { (after: String?) in
            UI.command(key: named ?? key, shift: shift, command: false, option: false, after: after)
        }
        guard let command = first.flatMap(lookup) ?? lookup(nil) else {
            guard UI.sequenceKeys.contains(key) else { return false }
            arm(key)
            return true
        }
        app.run(command)
        return true
    }

    /// Types the held keys into the field once it has the keyboard. If it never does, they go nowhere.
    private func releaseHeld(_ app: AppModel) {
        Task {
            while let pending = app.pendingField, !TextFocus.moved(from: pending.previous), !pending.expired {
                try? await Task.sleep(for: .milliseconds(5))
            }
            let ready = app.pendingField.map { TextFocus.moved(from: $0.previous) } ?? false
            app.pendingField = nil
            let events = held
            held = []
            guard ready else { return }
            // Straight to the window: through the app, they'd pass the monitor twice.
            for event in events where !handle(event) { event.window?.sendEvent(event) }
        }
    }

    /// Settings keeps only ⌘K (above), ? and Esc; its own controls own every other key.
    /// ⌘N is consumed so the New Message menu shortcut can't replace the page.
    private func handleSettings(_ event: NSEvent, app: AppModel) -> Bool {
        if event.modifierFlags.contains(.command) && event.charactersIgnoringModifiers?.lowercased() == "n" { return true }
        if event.keyCode == KeyCode.escape {
            if app.helpOpen { app.helpOpen = false }
            else if app.openMenu != nil { app.openMenu = nil }
            else if isTyping { AppModel.resignTextFocus() }
            else { app.closeSettings() }
            return true
        }
        if !isTyping && event.charactersIgnoringModifiers == "?" {
            app.helpOpen.toggle()
            return true
        }
        return false
    }

    private func arm(_ key: String) {
        armed = key
        armTimer?.cancel()
        armTimer = Task {
            try? await Task.sleep(for: .milliseconds(900))
            guard !Task.isCancelled else { return }
            armed = nil
        }
    }

    private func handleSearch(_ event: NSEvent, app: AppModel) -> Bool {
        let model = app.searchModel
        switch event.keyCode {
        case KeyCode.escape:
            if app.openMenu != nil { app.openMenu = nil } else { app.closeSearch() }
        case KeyCode.down:
            model.index = min(model.rows.count - 1, model.index + 1)
        case KeyCode.up:
            model.index = max(-1, model.index - 1)
        case KeyCode.returnKey:
            let rows = model.rows
            app.runSearch(rows.indices.contains(model.index) ? rows[model.index] : model.query)
        default:
            return false
        }
        return true
    }

    /// ⌘F over a reply too, and the find bar's own keys. Nil leaves the key to the thread (shortcuts.ts, FindBar.svelte).
    private func handleFind(_ event: NSEvent, app: AppModel) -> Bool? {
        guard app.surface == .focus, let find = app.focus?.find else { return nil }
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let key = event.charactersIgnoringModifiers?.lowercased()
        if flags == .command && key == "f" {
            app.run(.findInThread)
            return true
        }
        guard find.isOpen, !app.helpOpen, app.openMenu == nil else { return nil }
        // Return and Esc belong to a character still being composed.
        if find.fieldFocused, (NSApp.keyWindow?.firstResponder as? NSTextView)?.hasMarkedText() == true { return false }
        if event.keyCode == KeyCode.escape {
            app.closeFind()
            return true
        }
        if flags.subtracting(.shift) == .command && key == "g" {
            find.step(flags.contains(.shift) ? -1 : 1)
            return true
        }
        guard find.fieldFocused else { return nil }
        guard event.keyCode == KeyCode.returnKey else { return false }
        find.step(flags.contains(.shift) ? -1 : 1)
        return true
    }

    private func handlePalette(
        _ event: NSEvent, model: PaletteModel, actions all: [PaletteAction],
        run: (PaletteAction) -> Void, close: () -> Void
    ) -> Bool {
        let actions = model.filtered(all)
        switch event.keyCode {
        case KeyCode.escape:
            close()
        case KeyCode.down:
            model.move(to: min(max(actions.count - 1, 0), model.index + 1))
        case KeyCode.up:
            model.move(to: max(0, model.index - 1))
        case KeyCode.returnKey:
            if actions.indices.contains(model.index) { run(actions[model.index]) }
        default:
            return false
        }
        return true
    }
}

/// The text view with the keyboard. A window's fields share one editor, so its delegate tells them apart.
@MainActor
enum TextFocus {
    struct Field: Equatable {
        let view: ObjectIdentifier
        let owner: ObjectIdentifier?
    }

    static var current: Field? {
        guard let view = NSApp.keyWindow?.firstResponder as? NSTextView else { return nil }
        return Field(view: ObjectIdentifier(view), owner: view.delegate.map { ObjectIdentifier($0) })
    }

    static func moved(from previous: Field?) -> Bool {
        current != nil && current != previous
    }
}

private enum KeyCode {
    static let a: UInt16 = 0
    static let b: UInt16 = 11
    static let c: UInt16 = 8
    static let v: UInt16 = 9
    static let returnKey: UInt16 = 36
    static let comma: UInt16 = 43
    static let tab: UInt16 = 48
    static let escape: UInt16 = 53
    static let down: UInt16 = 125
    static let up: UInt16 = 126
}
