import AppKit
import SwiftUI

/// AppKit rich text: Format menu support (bold, italic, lists, links) and HTML export.
struct RichTextEditor: NSViewRepresentable {
    @Binding var text: NSAttributedString
    var font: NSFont
    var color: NSColor
    var linkColor: NSColor = .linkColor
    /// Of the font's size, like CSS line-height.
    var lineHeightMultiple: CGFloat = 1.6
    var placeholder = ""
    var placeholderColor: NSColor = .placeholderTextColor
    /// Sizes to its text instead of scrolling, for the reply card inside the reader's scroll view.
    var growsWithContent = false
    /// With `growsWithContent`, stops at the height on offer and scrolls itself past it, following the caret.
    var scrollsPastFit = false
    /// Floor for `growsWithContent`, so the empty editor is one tall click target.
    var minHeight: CGFloat = 0
    /// Ghost text to offer after the caret, given the text before it.
    var complete: ((String) async -> String?)?
    /// Takes the keyboard when this turns true; `focusChanged` reports clicks in and out.
    var focused = false
    var focusChanged: (Bool) -> Void = { _ in }
    /// Shift-Tab, back to the field before this one.
    var backtab: (() -> Void)?
    /// Hands over the text view, so a `FocusRing` can move the keyboard to it.
    var register: (NSTextView) -> Void = { _ in }
    /// What the caret or selection is in; nothing while the keyboard is elsewhere.
    var formatsChanged: (Set<TextFormat>) -> Void = { _ in }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll: NSScrollView
        if growsWithContent && !scrollsPastFit {
            scroll = PassthroughScrollView()
            let text = PlaceholderTextView()
            text.autoresizingMask = [.width, .height]
            text.isVerticallyResizable = true
            text.textContainer?.widthTracksTextView = true
            scroll.documentView = text
        } else {
            scroll = PlaceholderTextView.scrollableTextView()
        }
        let view = scroll.documentView as! NSTextView
        view.delegate = context.coordinator
        view.isRichText = true
        view.allowsUndo = true
        view.importsGraphics = false
        view.writingToolsBehavior = .none
        view.usesFontPanel = true
        view.usesRuler = false
        view.isAutomaticLinkDetectionEnabled = true
        view.isAutomaticQuoteSubstitutionEnabled = true
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isContinuousSpellCheckingEnabled = true
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        view.drawsBackground = false
        // AppKit no longer clips by default, so a selection would spill into the card's padding.
        view.clipsToBounds = true
        scroll.clipsToBounds = true
        scroll.drawsBackground = false
        scroll.scrollerStyle = .overlay
        view.font = font
        view.typingAttributes = base
        apply(to: view, context)
        show(text, in: view, context.coordinator)
        (view as? PlaceholderTextView)?.focusChanged = focusChanged
        register(view)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let view = scroll.documentView as? NSTextView else { return }
        apply(to: view, context)
        if !context.coordinator.isEditing, text !== context.coordinator.shown {
            show(text, in: view, context.coordinator)
        }
        (view as? PlaceholderTextView)?.focusChanged = focusChanged
        (view as? PlaceholderTextView)?.formatsChanged = formatsChanged
        if focused { (view as? PlaceholderTextView)?.takeFocus() }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView scroll: NSScrollView, context: Context) -> CGSize? {
        guard growsWithContent, let width = proposal.width, width.isFinite,
              let view = scroll.documentView as? NSTextView, let container = view.textContainer
        else { return nil }
        container.containerSize = NSSize(width: width, height: .greatestFiniteMagnitude)
        let height: CGFloat
        if let layout = view.textLayoutManager {
            layout.ensureLayout(for: layout.documentRange)
            height = layout.usageBoundsForTextContainer.height
        } else if let layout = view.layoutManager {
            // AppKit moved this view to TextKit 1 (some content needs it), so measure that way.
            layout.ensureLayout(for: container)
            height = layout.usedRect(for: container).height
        } else {
            height = 0
        }
        let fit = max(minHeight, ceil(height))
        return CGSize(width: width, height: scrollsPastFit ? min(fit, max(minHeight, proposal.height ?? fit)) : fit)
    }

    /// Every line one height with its text centred, like CSS line-height. Spacing below each line
    /// instead would make TextKit 2 draw carets, selections and spelling marks into it, on every
    /// line but the last.
    private var lineHeight: CGFloat { font.pointSize * lineHeightMultiple }
    private var lift: CGFloat { (lineHeight - NSLayoutManager().defaultLineHeight(for: font)) / 2 }

    private var lineStyle: NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = lineHeight
        style.maximumLineHeight = lineHeight
        return style
    }

    private var base: [NSAttributedString.Key: Any] {
        [.font: font, .foregroundColor: color, .paragraphStyle: lineStyle, .baselineOffset: lift]
    }

    /// Leaves the text's own styling alone: this runs on every keystroke.
    private func apply(to view: NSTextView, _ context: Context) {
        if context.coordinator.color != color {
            context.coordinator.color = color
            view.textColor = color
            view.insertionPointColor = color
            view.linkTextAttributes = [
                .foregroundColor: linkColor, .underlineStyle: NSUnderlineStyle.single.rawValue, .cursor: NSCursor.pointingHand,
            ]
        }
        view.defaultParagraphStyle = lineStyle
        if let view = view as? PlaceholderTextView {
            view.base = base
            view.palette = context.environment.palette
        }
        if let view = view as? PlaceholderTextView {
            view.placeholder = NSAttributedString(string: placeholder, attributes: [.font: font, .foregroundColor: placeholderColor])
            view.ghostColor = placeholderColor
            view.lift = lift
        }
    }

    /// Puts `text` in the view in the editor's look, keeping its lists and alignment.
    private func show(_ text: NSAttributedString, in view: NSTextView, _ coordinator: Coordinator) {
        coordinator.shown = text
        view.textStorage?.setAttributedString(text)
        (view as? PlaceholderTextView)?.adopt(NSRange(location: 0, length: (view.string as NSString).length))
        // The view picks up the text's own look for typing, from before it was adopted.
        if view.string.isEmpty { view.typingAttributes = base }
        (view as? PlaceholderTextView)?.levelLine()
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: RichTextEditor
        var isEditing = false
        /// The text colour last applied, which changes with the theme.
        var color: NSColor?
        /// The text last put in or read out of the view, so only a new one replaces it.
        var shown: NSAttributedString?
        /// The text before the caret that the ghost follows.
        private var anchor = ""
        private var task: Task<Void, Never>?

        init(_ parent: RichTextEditor) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            isEditing = true
            (view as? PlaceholderTextView)?.levelLine()
            let text = view.attributedString().copy() as! NSAttributedString
            shown = text
            parent.text = text
            isEditing = false
            view.needsDisplay = true
            if let view = view as? PlaceholderTextView {
                view.readFormats()
                suggest(in: view)
            }
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            guard let view = notification.object as? PlaceholderTextView else { return }
            // Typing moves the caret before textDidChange catches the anchor up. Moving drops the
            // suggestion, pending ones too, which would land at the old caret; asks again at a line end.
            DispatchQueue.main.async { [weak self, weak view] in
                guard let self, let view else { return }
                view.readFormats()
                let before = Self.textBefore(view)
                guard before != self.anchor else { return }
                self.dismiss(view)
                self.anchor = before ?? ""
                if before != nil { self.suggest(in: view) }
            }
        }

        func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard let view = textView as? PlaceholderTextView else { return false }
            if selector == #selector(NSResponder.insertBacktab(_:)) {
                if view.inList { view.moveItems(.out) } else if let backtab = parent.backtab { backtab() } else { return false }
                return true
            }
            if !view.ghost.isEmpty, Self.textBefore(view) != anchor { dismiss(view) }
            guard !view.ghost.isEmpty else {
                guard selector == #selector(NSResponder.insertTab(_:)), view.inList else { return false }
                view.moveItems(.in)
                return true
            }
            switch selector {
            case #selector(NSResponder.insertTab(_:)), #selector(NSResponder.moveRight(_:)):
                view.insertText(view.ghost, replacementRange: view.selectedRange())
            case #selector(NSResponder.moveWordRight(_:)):
                let word = view.ghost.firstMatch(of: /^\s*\S+/).map { String($0.output) } ?? view.ghost
                view.insertText(word, replacementRange: view.selectedRange())
            default:
                return false
            }
            return true
        }

        func suggest(in view: PlaceholderTextView) {
            task?.cancel()
            guard let complete = parent.complete, view.window?.firstResponder === view,
                  let before = Self.textBefore(view)
            else { return dismiss(view) }
            // Typing what the ghost shows keeps the rest in place instead of flickering.
            if before.hasPrefix(anchor), view.ghost.hasPrefix(before.dropFirst(anchor.count)) {
                view.ghost.removeFirst(before.count - anchor.count)
            } else {
                view.ghost = ""
            }
            anchor = before
            task = Task { [weak view] in
                try? await Task.sleep(for: .milliseconds(40))
                guard !Task.isCancelled else { return }
                let text = await complete(before)
                // No answer keeps what's left of the last suggestion, which still matches.
                guard !Task.isCancelled, let view, let text, !text.isEmpty else { return }
                view.ghost = text
            }
        }

        func dismiss(_ view: PlaceholderTextView) {
            task?.cancel()
            view.ghost = ""
        }

        /// The text before the caret, when the caret ends its line.
        private static func textBefore(_ view: NSTextView) -> String? {
            let caret = view.selectedRange()
            guard caret.length == 0 else { return nil }
            let text = view.string as NSString
            let line = text.lineRange(for: caret)
            let rest = text.substring(with: NSRange(location: caret.location, length: NSMaxRange(line) - caret.location))
            guard rest.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            return text.substring(to: caret.location)
        }
    }
}

/// Hands wheel scrolling to the enclosing scroll view, since a growing editor never scrolls itself.
private final class PassthroughScrollView: NSScrollView {
    override func scrollWheel(with event: NSEvent) { nextResponder?.scrollWheel(with: event) }
}

final class PlaceholderTextView: NSTextView {
    var placeholder: NSAttributedString?
    /// The suggestion drawn after the caret; Tab or → accepts it.
    var ghost = "" {
        didSet { if ghost != oldValue { needsDisplay = true } }
    }
    var ghostColor: NSColor = .placeholderTextColor
    var focusChanged: (Bool) -> Void = { _ in }
    var formatsChanged: (Set<TextFormat>) -> Void = { _ in }
    private var wantsFocus = false
    /// Where the caret was put by a list that typed text just started; Backspace there brings the text back.
    var autoformatted: Int?
    /// How far text sits above the bottom of its line, so drawing lines up with it.
    var lift: CGFloat = 0
    /// How plain text in the editor looks.
    var base: [NSAttributedString.Key: Any] = [:]
    var palette: Palette = .light

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        if string.isEmpty, ghost.isEmpty, let placeholder {
            placeholder.draw(at: NSPoint(x: textContainerInset.width, y: textContainerInset.height + lift))
        }
        if !ghost.isEmpty, let caret = caretRect().map(textBand) {
            let attributes: [NSAttributedString.Key: Any] = [.font: base[.font] ?? font ?? NSFont.systemFont(ofSize: 15), .foregroundColor: ghostColor]
            let width = max(0, bounds.width - textContainerInset.width - caret.minX)
            NSAttributedString(string: ghost, attributes: attributes).draw(
                with: NSRect(x: caret.minX, y: caret.minY, width: width, height: caret.height),
                options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine]
            )
        }
    }

    /// Lines sit at fractions of a pixel, and AppKit clears a pixel less than a selection painted there,
    /// which leaves a thin line of it behind.
    override func setNeedsDisplay(_ rect: NSRect, avoidAdditionalLayout flag: Bool) {
        super.setNeedsDisplay(rect.insetBy(dx: -1, dy: -1), avoidAdditionalLayout: flag)
    }

    override func insertText(_ string: Any, replacementRange: NSRange) {
        super.insertText(string, replacementRange: replacementRange)
        if isRichText, string as? String == " " { autoformat() }
    }

    override func didChangeText() {
        autoformatted = nil
        super.didChangeText()
    }

    override func deleteBackward(_ sender: Any?) {
        if let caret = autoformatted, selectedRange() == NSRange(location: caret, length: 0) {
            autoformatted = nil
            undoManager?.undo()
        } else if atItemStart {
            moveItems(.out)
        } else {
            super.deleteBackward(sender)
        }
    }

    /// Pasted and dropped text takes on the editor's look.
    override func readSelection(from pboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        let start = selectedRange().location
        let read = super.readSelection(from: pboard, type: type)
        let end = selectedRange().upperBound
        if read, isRichText, end > start {
            var pasted = NSRange(location: start, length: end - start)
            flattenTables(pasted)
            pasted = openGaps(pasted)
            adopt(pasted)
            // What's typed next looks like the pasted text it follows, without extending a link.
            if let look = textStorage?.attributes(at: pasted.upperBound - 1, effectiveRange: nil) {
                typingAttributes = look.filter { $0.key != .link && $0.key != .attachment }
            }
            didChangeText()
        }
        return read
    }

    /// The caret is as tall as the text, not its whole line.
    override func drawInsertionPoint(in rect: NSRect, color: NSColor, turnedOn flag: Bool) {
        super.drawInsertionPoint(in: textBand(rect), color: color, turnedOn: flag)
    }

    /// The part of a line's `rect` its text fills, centred as `lift` places it.
    private func textBand(_ rect: NSRect) -> NSRect {
        guard let font else { return rect }
        let height = ceil(font.ascender - font.descender + font.leading)
        guard rect.height > height else { return rect }
        return NSRect(x: rect.minX, y: rect.midY - height / 2, width: rect.width, height: height)
    }

    /// Where the caret sits, with its line's height. Avoids `layoutManager`, whose first use switches
    /// the view to TextKit 1 for good, which draws the caret over the line spacing too.
    private func caretRect() -> NSRect? {
        guard let window else { return nil }
        let caret = NSRange(location: selectedRange().location, length: 0)
        let screen = firstRect(forCharacterRange: caret, actualRange: nil)
        guard screen.height > 0 else { return nil }
        return convert(window.convertFromScreen(screen), from: nil)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil, wantsFocus else { return }
        wantsFocus = false
        DispatchQueue.main.async { [weak self] in
            if let self, window != nil { takeFocus() }
        }
    }

    /// Becomes first responder, unless it already is, once it's in a window: a reply's box gets there late while
    /// its thread is still being laid out. Right away otherwise, so keys typed straight after Tab land here.
    func takeFocus() {
        guard let window else { return wantsFocus = true }
        if window.firstResponder !== self { window.makeFirstResponder(self) }
    }

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()
        // The window names its new first responder only after this returns.
        if became {
            focusChanged(true)
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                readFormats()
                (delegate as? RichTextEditor.Coordinator)?.suggest(in: self)
            }
        }
        return became
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        // Cancels a pending suggestion too, which dismissSuggestion skips when none is shown yet.
        if resigned {
            (delegate as? RichTextEditor.Coordinator)?.dismiss(self)
            focusChanged(false)
            formatsChanged([])
        }
        return resigned
    }

    /// Hides the suggestion; false when there was none.
    @discardableResult
    func dismissSuggestion() -> Bool {
        guard !ghost.isEmpty else { return false }
        (delegate as? RichTextEditor.Coordinator)?.dismiss(self)
        return true
    }
}

/// A form's text views by field. Tab moves the keyboard through it at once: waiting for SwiftUI to
/// apply a focus change would send a key typed straight after Tab to the old field.
@MainActor
final class FocusRing<Field: Hashable> {
    private var views: [Field: () -> NSView?] = [:]

    func register(_ view: NSView, as field: Field) {
        views[field] = { [weak view] in view }
    }

    func focus(_ field: Field) {
        guard let view = views[field]?(), let window = view.window, window.firstResponder !== view else { return }
        window.makeFirstResponder(view)
    }
}

/// A one-line plain text field on the same text view as the message, so its caret, placeholder and
/// typing match (a SwiftUI TextField draws AppKit's wide system caret instead).
struct PlainTextField: NSViewRepresentable {
    @Binding var text: String
    var placeholder = ""
    var font: NSFont
    var color: NSColor
    var placeholderColor: NSColor
    var spellChecks = false
    var focused = false
    var focusChanged: (Bool) -> Void = { _ in }
    var tab: (() -> Void)?
    var backtab: (() -> Void)?
    var submit: (() -> Void)?
    /// Backspace with nothing left to delete.
    var deleteEmpty: (() -> Void)?
    /// ↑ (-1) and ↓ (1), for a list under the field.
    var arrow: ((Int) -> Void)?
    var register: (NSTextView) -> Void = { _ in }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = PassthroughScrollView()
        scroll.drawsBackground = false
        scroll.hasHorizontalScroller = false
        scroll.hasVerticalScroller = false
        let view = PlaceholderTextView()
        view.delegate = context.coordinator
        view.isRichText = false
        view.allowsUndo = true
        view.importsGraphics = false
        view.writingToolsBehavior = .none
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isContinuousSpellCheckingEnabled = spellChecks
        view.drawsBackground = false
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        // One line that scrolls sideways with the caret.
        view.isHorizontallyResizable = true
        view.isVerticallyResizable = false
        view.autoresizingMask = [.height]
        view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        view.textContainer?.widthTracksTextView = false
        view.textContainer?.containerSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        view.clipsToBounds = true
        scroll.clipsToBounds = true
        scroll.documentView = view
        view.string = text
        register(view)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let view = scroll.documentView as? PlaceholderTextView else { return }
        view.font = font
        view.textColor = color
        view.insertionPointColor = color
        view.typingAttributes = [.font: font, .foregroundColor: color]
        view.placeholder = NSAttributedString(string: placeholder, attributes: [.font: font, .foregroundColor: placeholderColor])
        view.focusChanged = focusChanged
        // Wide enough that a click anywhere on the line lands in it.
        view.minSize = NSSize(width: scroll.contentSize.width, height: scroll.contentSize.height)
        if view.string != text { view.string = text }
        if focused { view.takeFocus() }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView scroll: NSScrollView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 200, height: ceil(NSLayoutManager().defaultLineHeight(for: font)))
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: PlainTextField

        init(_ parent: PlainTextField) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            // Pasted line breaks would make a second line nobody can see.
            if view.string.contains(where: \.isNewline) {
                view.string = view.string.split(whereSeparator: \.isNewline).joined(separator: " ")
            }
            parent.text = view.string
            view.needsDisplay = true
        }

        func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            // Without a ring of its own, Tab moves along the window's controls.
            case #selector(NSResponder.insertTab(_:)):
                if let tab = parent.tab { tab() } else { textView.window?.selectNextKeyView(nil) }
            case #selector(NSResponder.insertBacktab(_:)):
                if let backtab = parent.backtab { backtab() } else { textView.window?.selectPreviousKeyView(nil) }
            case #selector(NSResponder.insertNewline(_:)), #selector(NSResponder.insertLineBreak(_:)): parent.submit?()
            case #selector(NSResponder.deleteBackward(_:)) where textView.string.isEmpty: parent.deleteEmpty?()
            case #selector(NSResponder.moveUp(_:)) where parent.arrow != nil: parent.arrow?(-1)
            case #selector(NSResponder.moveDown(_:)) where parent.arrow != nil: parent.arrow?(1)
            default: return false
            }
            return true
        }
    }
}

/// A picture or table from a draft written elsewhere: shown as a chip, sent as it was.
final class EmbeddedHTML: NSTextAttachment {
    let html: String

    init(_ html: String) {
        self.html = html
        super.init(data: nil, ofType: nil)
        let alt = html.firstMatch(of: /^<img\b[^>]*?\salt\s*=\s*["']([^"']+)["']/.ignoresCase()).map { String($0.output.1) }
        let label = alt ?? (html.lowercased().hasPrefix("<img") ? "Image" : "Table")
        let text = NSAttributedString(string: label, attributes: [
            .font: BoltyFont.nsSans(12, .medium), .foregroundColor: NSColor.secondaryLabelColor,
        ])
        let size = NSSize(width: min(ceil(text.size().width), 240) + 16, height: 20)
        image = NSImage(size: size, flipped: false) { rect in
            NSColor.quaternaryLabelColor.setFill()
            NSBezierPath(roundedRect: rect, xRadius: 5, yRadius: 5).fill()
            text.draw(with: rect.insetBy(dx: 8, dy: 2), options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
            return true
        }
        bounds = NSRect(x: 0, y: -5, width: size.width, height: size.height)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
}

extension NSAttributedString {
    /// The plain-text part: a Shift-Return is a line break, and embeds have no text.
    var emailText: String {
        string.replacingOccurrences(of: "\u{2028}", with: "\n").replacingOccurrences(of: "\u{FFFC}", with: "")
    }

    /// Body fragment for email in Gmail's own shape: a div per line, lists as lists, and only
    /// bold, italic, underline, strikethrough and links inline. No fonts or colours, so each
    /// reader's mail client styles it like the rest of its mail.
    var emailHTML: String {
        guard length > 0 else { return "" }
        let text = string as NSString
        var html = ""
        // The lists open around the current line; each has its last item open for a list nested in it.
        var open: [NSTextList] = []
        func close(to depth: Int) {
            while open.count > depth { html += open.removeLast().isOrdered ? "</li></ol>" : "</li></ul>" }
        }
        text.enumerateSubstrings(in: NSRange(location: 0, length: length), options: .byParagraphs) { _, range, _, _ in
            let style = range.location < self.length
                ? self.attribute(.paragraphStyle, at: range.location, effectiveRange: nil) as? NSParagraphStyle
                : nil
            let lists = style?.textLists ?? []
            guard !lists.isEmpty else {
                close(to: 0)
                let inline = self.inlineHTML(range)
                let align = switch style?.alignment {
                case .center: " style=\"text-align:center\""
                case .right: " style=\"text-align:right\""
                default: ""
                }
                html += "<div\(align)>\(inline.isEmpty ? "<br>" : inline)</div>"
                return
            }
            var content = range
            // AppKit keeps each item's marker in the text, as "\t•\t".
            let marker = (text.substring(with: range) as NSString).range(of: "^\t[^\t]*\t", options: .regularExpression)
            if marker.location != NSNotFound {
                content = NSRange(location: range.location + marker.length, length: range.length - marker.length)
            }
            close(to: zip(open, lists).prefix { $0 == $1 }.count)
            if open.count == lists.count { html += "</li><li>" }
            for list in lists.dropFirst(open.count) {
                let start = list.isOrdered && list.startingItemNumber > 1 ? " start=\"\(list.startingItemNumber)\"" : ""
                html += list.isOrdered ? "<ol\(start)><li>" : "<ul><li>"
                open.append(list)
            }
            html += self.inlineHTML(content)
        }
        close(to: 0)
        return html
    }

    private func inlineHTML(_ range: NSRange) -> String {
        var html = ""
        enumerateAttributes(in: range) { attrs, run, _ in
            if let embed = attrs[.attachment] as? EmbeddedHTML {
                html += embed.html
                return
            }
            var s = (string as NSString).substring(with: run)
                .replacingOccurrences(of: "\u{FFFC}", with: "")
                .replacingOccurrences(of: "&", with: "&amp;")
                .replacingOccurrences(of: "<", with: "&lt;")
                .replacingOccurrences(of: ">", with: "&gt;")
                .replacingOccurrences(of: "  ", with: " &nbsp;")
                .replacingOccurrences(of: "\u{2028}", with: "<br>")
                .replacingOccurrences(of: "\t", with: "<span style=\"white-space:pre\">\t</span>")
            guard !s.isEmpty else { return }
            let traits = (attrs[.font] as? NSFont)?.fontDescriptor.symbolicTraits ?? []
            let link = (attrs[.link] as? URL)?.absoluteString ?? attrs[.link] as? String
            if traits.contains(.bold) { s = "<b>\(s)</b>" }
            if traits.contains(.italic) { s = "<i>\(s)</i>" }
            if link == nil, (attrs[.underlineStyle] as? Int ?? 0) != 0 { s = "<u>\(s)</u>" }
            if (attrs[.strikethroughStyle] as? Int ?? 0) != 0 { s = "<s>\(s)</s>" }
            if let link {
                let href = link.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "\"", with: "&quot;")
                s = "<a href=\"\(href)\">\(s)</a>"
            }
            html += s
        }
        // HTML drops a plain space at either end of a line.
        if html.hasSuffix(" ") { html = html.dropLast() + "&nbsp;" }
        if html.hasPrefix(" ") { html = "&nbsp;" + html.dropFirst() }
        return html
    }
}
