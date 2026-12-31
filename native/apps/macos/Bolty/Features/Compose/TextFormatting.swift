import AppKit
import SwiftUI

/// Formatting in the message body, on the same keys as the extension's (BodyField.svelte).
extension PlaceholderTextView {
    /// Runs the ⌘ shortcut `event` stands for; false when it isn't one.
    func format(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let key = event.charactersIgnoringModifiers?.lowercased() ?? ""
        if flags == .command {
            switch key {
            case "b": run(.bold)
            case "i": run(.italic)
            case "u": run(.underline)
            case "k": run(.link)
            default: return false
            }
            return true
        }
        guard flags == [.command, .shift] else { return false }
        // Digits by position, since Shift changes them.
        switch event.keyCode {
        case 26: run(.numbered)
        case 28: run(.bulleted)
        default:
            switch key {
            case "x": run(.strike)
            case "v": pasteAsPlainText(nil)
            default: return false
            }
        }
        return true
    }

    /// Runs a toolbar button or shortcut on the selection.
    func run(_ format: TextFormat) {
        takeFocus()
        switch format {
        case .bold: toggle(.boldFontMask)
        case .italic: toggle(.italicFontMask)
        case .underline: toggle(.underlineStyle)
        case .strike: toggle(.strikethroughStyle)
        case .bulleted: toggleList(ordered: false)
        case .numbered: toggleList(ordered: true)
        case .link: LinkPrompt.show(for: self)
        case .clearformat: clearFormatting()
        }
        readFormats()
    }

    /// Reports what the caret or selection is in, for the toolbar.
    func readFormats() {
        guard isRichText, window?.firstResponder === self, let storage = textStorage else { return }
        let range = selectedRange()
        var formats: Set<TextFormat> = [.bold, .italic, .underline, .strike]
        func keep(_ attributes: [NSAttributedString.Key: Any]) {
            let traits = (attributes[.font] as? NSFont)?.fontDescriptor.symbolicTraits ?? []
            if !traits.contains(.bold) { formats.remove(.bold) }
            if !traits.contains(.italic) { formats.remove(.italic) }
            if (attributes[.underlineStyle] as? Int ?? 0) == 0 || attributes[.link] != nil { formats.remove(.underline) }
            if (attributes[.strikethroughStyle] as? Int ?? 0) == 0 { formats.remove(.strike) }
        }
        if range.length > 0 {
            storage.enumerateAttributes(in: range) { attributes, _, _ in keep(attributes) }
        } else {
            keep(typingAttributes)
        }
        if range.location < storage.length, storage.attribute(.link, at: range.location, effectiveRange: nil) != nil { formats.insert(.link) }
        if let list = paragraphStyle(at: (string as NSString).paragraphRange(for: range)).textLists.last {
            formats.insert(list.isOrdered ? .numbered : .bulleted)
        }
        formatsChanged(formats)
    }

    /// Back to plain text; lists stay.
    private func clearFormatting() {
        let range = selectedRange()
        guard range.length > 0, let plain = base[.font] else {
            typingAttributes = base.merging([.paragraphStyle: typingAttributes[.paragraphStyle] as Any]) { _, new in new }
            return
        }
        edit(range) { storage in
            storage.addAttribute(.font, value: plain, range: range)
            for key in [NSAttributedString.Key.underlineStyle, .strikethroughStyle, .link] { storage.removeAttribute(key, range: range) }
        }
    }

    /// Changes the attributes of `range` as one undoable edit.
    private func edit(_ range: NSRange, _ change: (NSTextStorage) -> Void) {
        guard let storage = textStorage, shouldChangeText(in: range, replacementString: nil) else { return }
        storage.beginEditing()
        change(storage)
        storage.endEditing()
        didChangeText()
    }

    private func toggle(_ trait: NSFontTraitMask) {
        let manager = NSFontManager.shared
        let has = { (font: NSFont) in manager.traits(of: font).contains(trait) }
        let flip = { (font: NSFont, on: Bool) in
            on ? manager.convert(font, toHaveTrait: trait) : manager.convert(font, toNotHaveTrait: trait)
        }
        guard let plain = base[.font] as? NSFont else { return }
        let range = selectedRange()
        guard range.length > 0 else {
            let font = typingAttributes[.font] as? NSFont ?? plain
            typingAttributes[.font] = flip(font, !has(font))
            return
        }
        edit(range) { storage in
            var on = false
            storage.enumerateAttribute(.font, in: range) { value, _, _ in
                if !has(value as? NSFont ?? plain) { on = true }
            }
            storage.enumerateAttribute(.font, in: range) { value, run, _ in
                storage.addAttribute(.font, value: flip(value as? NSFont ?? plain, on), range: run)
            }
        }
    }

    private func toggle(_ line: NSAttributedString.Key) {
        let single = NSUnderlineStyle.single.rawValue
        let range = selectedRange()
        guard range.length > 0 else {
            let on = (typingAttributes[line] as? Int ?? 0) == 0
            typingAttributes[line] = on ? single : nil
            return
        }
        edit(range) { storage in
            var on = false
            storage.enumerateAttribute(line, in: range) { value, _, _ in
                if (value as? Int ?? 0) == 0 { on = true }
            }
            if on { storage.addAttribute(line, value: single, range: range) } else { storage.removeAttribute(line, range: range) }
        }
    }

    // MARK: Lists

    private func paragraphStyle(at line: NSRange) -> NSParagraphStyle {
        let found = line.length > 0
            ? textStorage?.attribute(.paragraphStyle, at: line.location, effectiveRange: nil)
            : typingAttributes[.paragraphStyle]
        return found as? NSParagraphStyle ?? base[.paragraphStyle] as? NSParagraphStyle ?? .default
    }

    /// AppKit keeps each item's marker in the text, as "\t•\t".
    private func markerLength(_ line: NSRange) -> Int {
        guard !paragraphStyle(at: line).textLists.isEmpty else { return 0 }
        let marker = (string as NSString).range(of: "^\t[^\t\n]*\t", options: .regularExpression, range: line)
        return marker.location == NSNotFound ? 0 : marker.length
    }

    var inList: Bool {
        isRichText && !paragraphStyle(at: (string as NSString).paragraphRange(for: selectedRange())).textLists.isEmpty
    }

    /// Whether the caret is right after an item's marker.
    var atItemStart: Bool {
        let caret = selectedRange()
        let line = (string as NSString).paragraphRange(for: caret)
        return inList && caret.length == 0 && caret.location <= line.location + markerLength(line)
    }

    /// Bullets change with depth, as mail shows them.
    private static func list(ordered: Bool, depth: Int) -> NSTextList {
        NSTextList(markerFormat: ordered ? .init("{decimal}.") : [.disc, .circle, .square][min(depth, 3) - 1], options: 0)
    }

    /// After a space: "- " or "1. " at the start of a line starts a list (`listMarker` in rich-text.ts).
    func autoformat() {
        let caret = selectedRange()
        let line = (string as NSString).paragraphRange(for: caret)
        let typed = (string as NSString).substring(with: NSRange(location: line.location, length: caret.location - line.location))
        guard !inList, typed.contains(/^([-*]|1[.)]) $/) else { return }
        // An undo of its own, which leaves what was typed.
        breakUndoCoalescing()
        if let undoManager, undoManager.groupsByEvent, undoManager.groupingLevel == 1 {
            undoManager.endUndoGrouping()
            undoManager.beginUndoGrouping()
        }
        startList(ordered: typed.hasPrefix("1"), dropping: caret.location - line.location)
        autoformatted = selectedRange().location
    }

    /// Turns the selected lines into a list, or back into lines when they already are one of this kind.
    private func toggleList(ordered: Bool) {
        var all = true
        (string as NSString).enumerateSubstrings(
            in: (string as NSString).paragraphRange(for: selectedRange()), options: [.byParagraphs, .substringNotRequired]
        ) { _, _, line, _ in
            if self.paragraphStyle(at: line).textLists.last?.isOrdered != ordered { all = false }
        }
        if all, inList { relist { _, _ in [] } } else { startList(ordered: ordered) }
    }

    private func startList(ordered: Bool, dropping: Int = 0) {
        relist(dropping: dropping) { lists, above in
            if lists.last?.isOrdered == ordered { return lists }
            let depth = max(lists.count, 1)
            // The next item of the list it follows, if that's of this kind.
            if above.count >= depth, above[depth - 1].isOrdered == ordered { return Array(above.prefix(depth)) }
            return lists.dropLast() + [Self.list(ordered: ordered, depth: depth)]
        }
    }

    /// Undo and redo leave everything they bring back selected. Called before an edit this sets the selection undo ends
    /// with, and after it the one redo does.
    private func rememberSelection(_ range: NSRange) {
        undoManager?.registerUndo(withTarget: self) {
            $0.setSelectedRange(range)
            $0.rememberSelection(range)
        }
    }

    enum ItemMove { case `in`, out }

    /// Nests the selected items a level deeper, or steps them out, into plain lines from the first level.
    func moveItems(_ move: ItemMove) {
        relist { lists, above in
            guard let last = lists.last else { return [] }
            if move == .out { return lists.dropLast() }
            // The first item has none to go under.
            if above.count < lists.count { return lists }
            if above.count > lists.count { return Array(above.prefix(lists.count + 1)) }
            return lists + [Self.list(ordered: last.isOrdered, depth: lists.count + 1)]
        }
    }

    /// Gives each selected line the lists `change` returns from its own and those of the line above, less the first
    /// `dropping` characters, and numbers the items around them again. One undoable edit.
    private func relist(dropping: Int = 0, _ change: ([NSTextList], [NSTextList]) -> [NSTextList]) {
        guard let storage = textStorage, let plain = base[.paragraphStyle] as? NSParagraphStyle else { return }
        let text = string as NSString
        let selection = selectedRange()
        let lines = text.paragraphRange(for: selection)
        var region = lines
        while region.location > 0 {
            let line = text.paragraphRange(for: NSRange(location: region.location - 1, length: 0))
            if paragraphStyle(at: line).textLists.isEmpty { break }
            region = NSUnionRange(line, region)
        }
        while region.upperBound < text.length {
            let line = text.paragraphRange(for: NSRange(location: region.upperBound, length: 0))
            if paragraphStyle(at: line).textLists.isEmpty { break }
            region = NSUnionRange(region, line)
        }
        var paragraphs: [NSRange] = []
        text.enumerateSubstrings(in: region, options: [.byParagraphs, .substringNotRequired]) { _, _, whole, _ in paragraphs.append(whole) }
        // The empty last line isn't one to AppKit.
        if lines.length == 0 { paragraphs.append(lines) }

        let next = NSMutableAttributedString()
        var open: [(list: NSTextList, item: Int)] = []
        var above: [NSTextList] = []
        var dropped: [NSTextList] = []
        var raised: [(from: NSTextList, to: NSTextList)] = []
        var ends = [selection.location, selection.upperBound]
        var typing = plain
        for line in paragraphs {
            let changing = line == lines || NSIntersectionRange(line, lines).length > 0
            let style = paragraphStyle(at: line)
            var lists = changing ? change(style.textLists, above) : style.textLists
            // An item is at most a level below the line above it; those with it come along.
            if let last = lists.last {
                lists = lists.dropLast().filter { !dropped.contains($0) } + [last]
                lists = lists.map { list in raised.first { $0.from == list }?.to ?? list }
                if lists.count > above.count + 1 {
                    let to = Self.list(ordered: last.isOrdered, depth: above.count + 1)
                    raised.append((last, to))
                    dropped += lists[above.count..<lists.count - 1]
                    lists = lists.prefix(above.count) + [to]
                }
            }
            above = lists

            let removed = markerLength(line) + (changing ? dropping : 0)
            let content = NSMutableAttributedString(attributedString: storage.attributedSubstring(from: line))
            content.deleteCharacters(in: NSRange(location: 0, length: removed))
            var marker = ""
            if let list = lists.last {
                open = Array(open.prefix(zip(open, lists).prefix { $0.list == $1 }.count))
                if open.count == lists.count { open[open.count - 1].item += 1 }
                for list in lists.dropFirst(open.count) { open.append((list, list.startingItemNumber)) }
                marker = "\t\(list.marker(forItemNumber: open[open.count - 1].item))\t"
                content.insert(NSAttributedString(string: marker, attributes: base), at: 0)
            } else {
                open = []
            }
            let look = (changing ? plain : style).mutableCopy() as! NSMutableParagraphStyle
            look.textLists = lists
            look.alignment = style.alignment
            look.indentList()
            content.addAttribute(.paragraphStyle, value: look, range: NSRange(location: 0, length: content.length))
            for (index, end) in [selection.location, selection.upperBound].enumerated()
                where end >= line.location && (end < line.upperBound || line == paragraphs.last) {
                let kept = max(0, end - line.location - removed)
                ends[index] = region.location + next.length + (marker as NSString).length + kept
                if index == 1 { typing = look }
            }
            next.append(content)
        }

        if region.length > 0 || next.length > 0 {
            rememberSelection(selection)
            guard shouldChangeText(in: region, replacementString: next.string) else { return }
            storage.replaceCharacters(in: region, with: next)
            didChangeText()
            setSelectedRange(NSRange(location: ends[0], length: max(0, ends[1] - ends[0])))
            rememberSelection(selectedRange())
        }
        typingAttributes[.paragraphStyle] = typing
        levelLine()
    }

    /// Turns tables in `range` into a line per row with spaces between cells, as in rich-text.ts `pasteHtml`:
    /// in a table's last cell there would be no way to type below it. The length stays, so undo still fits.
    func flattenTables(_ range: NSRange) {
        guard let storage = textStorage else { return }
        let cell = { (index: Int) -> NSTextTableBlock? in
            let style = storage.attribute(.paragraphStyle, at: index, effectiveRange: nil) as? NSParagraphStyle
            return style?.textBlocks.last as? NSTextTableBlock
        }
        var breaks: [Int] = []
        for index in range.location..<max(range.location, range.upperBound - 1)
            where (storage.string as NSString).character(at: index) == 10 {
            guard let next = cell(index + 1) else { continue }
            if let here = cell(index) {
                guard here.table === next.table, here.startingRow == next.startingRow,
                      here.startingColumn != next.startingColumn else { continue }
            } else {
                // A first cell pasted into the middle of a line takes on that line's style.
                let line = (storage.string as NSString).paragraphRange(for: NSRange(location: index, length: 0))
                guard line.location < range.location, next.startingColumn > 0 else { continue }
            }
            breaks.append(index)
        }
        storage.beginEditing()
        for index in breaks { storage.replaceCharacters(in: NSRange(location: index, length: 1), with: " ") }
        storage.enumerateAttribute(.paragraphStyle, in: range) { value, run, _ in
            guard let style = value as? NSParagraphStyle, !style.textBlocks.isEmpty else { return }
            let plain = style.mutableCopy() as! NSMutableParagraphStyle
            plain.textBlocks = []
            storage.addAttribute(.paragraphStyle, value: plain, range: run)
        }
        storage.endEditing()
    }

    /// Turns the space between pasted paragraphs into empty lines, and returns `range` with them in it.
    func openGaps(_ range: NSRange) -> NSRange {
        guard let storage = textStorage else { return range }
        let spots = storage.paragraphGaps(in: range).map { NSRange(location: $0, length: 0) }
        guard !spots.isEmpty, shouldChangeText(
            inRanges: spots.map { NSValue(range: $0) }, replacementStrings: spots.map { _ in "\n" }
        ) else { return range }
        storage.openLines(at: spots.map(\.location), base)
        didChangeText()
        let opened = NSRange(location: range.location, length: range.length + spots.count)
        setSelectedRange(NSRange(location: opened.upperBound, length: 0))
        return opened
    }

    /// Gives text from elsewhere the editor's font, colour and line grid. Bold, italic, links and lists stay.
    func adopt(_ range: NSRange) {
        guard let storage = textStorage, range.length > 0, let plain = base[.font] as? NSFont,
              let line = base[.paragraphStyle] as? NSParagraphStyle else { return }
        storage.beginEditing()
        storage.enumerateAttribute(.font, in: range) { value, run, _ in
            let traits = (value as? NSFont)?.fontDescriptor.symbolicTraits ?? []
            var font = plain
            if traits.contains(.bold) { font = NSFontManager.shared.convert(font, toHaveTrait: .boldFontMask) }
            if traits.contains(.italic) { font = NSFontManager.shared.convert(font, toHaveTrait: .italicFontMask) }
            storage.addAttribute(.font, value: font, range: run)
        }
        storage.enumerateAttribute(.paragraphStyle, in: range) { value, run, _ in
            let style = ((value as? NSParagraphStyle) ?? line).mutableCopy() as! NSMutableParagraphStyle
            style.minimumLineHeight = line.minimumLineHeight
            style.maximumLineHeight = line.maximumLineHeight
            style.lineSpacing = 0
            style.paragraphSpacing = 0
            style.paragraphSpacingBefore = 0
            style.indentList()
            storage.addAttribute(.paragraphStyle, value: style, range: run)
        }
        storage.removeAttribute(.backgroundColor, range: range)
        for key in [NSAttributedString.Key.foregroundColor, .baselineOffset] {
            if let value = base[key] { storage.addAttribute(key, value: value, range: range) }
        }
        storage.endEditing()
    }

    /// Puts the caret's line back on the editor's line grid. The lines AppKit adds to a list lose the lift that
    /// centres their text, Tab nests with AppKit's own indents, and the line after a list keeps its gap.
    func levelLine() {
        guard let storage = textStorage, let lift = base[.baselineOffset] as? CGFloat,
              let plain = base[.paragraphStyle] as? NSParagraphStyle else { return }
        let line = (string as NSString).paragraphRange(for: selectedRange())
        var level = true
        storage.enumerateAttribute(.baselineOffset, in: line) { value, _, _ in
            if value as? CGFloat != lift { level = false }
        }
        if !level { storage.addAttribute(.baselineOffset, value: lift, range: line) }
        typingAttributes[.baselineOffset] = lift

        let found = line.length > 0
            ? storage.attribute(.paragraphStyle, at: line.location, effectiveRange: nil)
            : typingAttributes[.paragraphStyle]
        let style = found as? NSParagraphStyle ?? plain
        let next = style.mutableCopy() as! NSMutableParagraphStyle
        next.minimumLineHeight = plain.minimumLineHeight
        next.maximumLineHeight = plain.maximumLineHeight
        next.indentList()
        if next != style { storage.addAttribute(.paragraphStyle, value: next, range: line) }
        spaceLists()
        if line.length > 0 {
            typingAttributes[.paragraphStyle] = storage.attribute(.paragraphStyle, at: line.location, effectiveRange: nil)
        } else {
            let above = line.location > 0
                ? storage.attribute(.paragraphStyle, at: line.location - 1, effectiveRange: nil) as? NSParagraphStyle : nil
            if next.textLists.isEmpty { next.paragraphSpacingBefore = above?.textLists.isEmpty == false ? .afterList : 0 }
            typingAttributes[.paragraphStyle] = next
        }
    }

    /// Keeps the space sent mail shows under a list on the line that follows one, and off every other line.
    private func spaceLists() {
        guard let storage = textStorage else { return }
        let text = string as NSString
        var changes: [(NSRange, NSParagraphStyle)] = []
        var afterList = false
        storage.enumerateAttribute(.paragraphStyle, in: NSRange(location: 0, length: storage.length)) { value, run, _ in
            guard let style = value as? NSParagraphStyle, style.textLists.isEmpty else {
                afterList = value != nil
                return
            }
            let first = NSIntersectionRange(text.paragraphRange(for: NSRange(location: run.location, length: 0)), run)
            let rest = NSRange(location: first.upperBound, length: run.upperBound - first.upperBound)
            for (range, gap) in [(first, afterList), (rest, false)]
                where range.length > 0 && (style.paragraphSpacingBefore == .afterList) != gap {
                let next = style.mutableCopy() as! NSMutableParagraphStyle
                next.paragraphSpacingBefore = gap ? .afterList : 0
                changes.append((range, next))
            }
            afterList = false
        }
        for (range, style) in changes { storage.addAttribute(.paragraphStyle, value: style, range: range) }
    }

    /// Points `range` at `url`, or stops it being a link. A caret gets the address as its text.
    fileprivate func link(_ range: NSRange, to url: URL?) {
        if range.length == 0 {
            guard let url else { return }
            let shown = url.absoluteString.replacingOccurrences(of: "^mailto:", with: "", options: [.regularExpression, .caseInsensitive])
            let start = range.location
            insertText(shown, replacementRange: range)
            edit(NSRange(location: start, length: (shown as NSString).length)) { storage in
                storage.addAttribute(.link, value: url, range: NSRange(location: start, length: (shown as NSString).length))
            }
        } else {
            edit(range) { storage in
                if let url { storage.addAttribute(.link, value: url, range: range) } else { storage.removeAttribute(.link, range: range) }
            }
        }
        setSelectedRange(NSRange(location: selectedRange().upperBound, length: 0))
        // What's typed next isn't part of the link.
        typingAttributes[.link] = nil
    }
}

private extension CGFloat {
    /// Above a list's items, and above the line after a list, as in sent mail (email_render.rs).
    static let listItem: CGFloat = 4
    static let afterList: CGFloat = 14
}

extension NSMutableParagraphStyle {
    /// Sets a list line the way sent mail shows it: 22pt a level, the marker right before the text, 4pt between items.
    /// A line that has left its list gives up the gap.
    func indentList() {
        guard !textLists.isEmpty else {
            if paragraphSpacingBefore == .listItem { paragraphSpacingBefore = 0 }
            return
        }
        let indent = CGFloat(textLists.count) * 22
        tabStops = [NSTextTab(textAlignment: .right, location: indent - 6), NSTextTab(textAlignment: .left, location: indent)]
        firstLineHeadIndent = 0
        headIndent = indent
        paragraphSpacing = 0
        paragraphSpacingBefore = .listItem
    }
}

/// Mail gets a div per line, so space between paragraphs has to be an empty line to be sent
/// (rich-text.ts `pasteHtml`).
extension NSAttributedString {
    /// Where paragraphs in `range` start that only spacing sets apart from the one above.
    func paragraphGaps(in range: NSRange) -> [Int] {
        let text = string as NSString
        var spots: [Int] = []
        var above: NSParagraphStyle?
        var first = true
        text.enumerateSubstrings(in: range, options: [.byParagraphs, .substringNotRequired]) { _, line, _, _ in
            let blank = text.substring(with: line).allSatisfy(\.isWhitespace)
            let style = blank ? nil : self.attribute(.paragraphStyle, at: line.location, effectiveRange: nil) as? NSParagraphStyle
            // Lists keep their own space.
            guard let style, style.textLists.isEmpty else {
                above = nil
                first = false
                return
            }
            if let above {
                // Text pasted into a line has that line's style, so the paragraph below stands in for it.
                let below = first ? style.paragraphSpacing : style.paragraphSpacingBefore
                if max(above.paragraphSpacing, below) >= 6 { spots.append(line.location) }
                first = false
            }
            above = style
        }
        return spots
    }
}

extension NSMutableAttributedString {
    func openLines(at spots: [Int], _ attributes: [NSAttributedString.Key: Any]) {
        beginEditing()
        for spot in spots.reversed() { insert(NSAttributedString(string: "\n", attributes: attributes), at: spot) }
        endEditing()
    }
}

/// The box for a link's address, under the caret.
@MainActor
final class LinkPrompt: NSObject, NSWindowDelegate {
    private(set) static var current: LinkPrompt?
    private let panel = LinkPanel(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: false)
    private weak var view: PlaceholderTextView?
    private let range: NSRange

    static func show(for view: PlaceholderTextView) {
        current?.close()
        current = LinkPrompt(view)
    }

    private init?(_ view: PlaceholderTextView) {
        guard let window = view.window, let storage = view.textStorage else { return nil }
        self.view = view
        var range = view.selectedRange()
        var url: String?
        if range.location < storage.length {
            var whole = NSRange()
            let all = NSRange(location: 0, length: storage.length)
            if let link = storage.attribute(.link, at: range.location, longestEffectiveRange: &whole, in: all) {
                url = (link as? URL)?.absoluteString ?? link as? String
                // With the caret in a link, the whole link changes.
                if range.length == 0 { range = whole }
            }
        }
        self.range = range
        super.init()
        view.dismissSuggestion()
        let form = LinkForm(url: url ?? "", editing: url != nil) { [weak self] in self?.apply($0) }
        let content = NSHostingView(rootView: form.environment(\.palette, view.palette))
        panel.contentView = content
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.delegate = self
        let caret = view.firstRect(forCharacterRange: view.selectedRange(), actualRange: nil)
        let editor = window.convertToScreen(view.convert(view.visibleRect, to: nil))
        let size = content.fittingSize
        // The shadow is drawn inside the panel, around the box.
        let left = max(editor.minX, min(caret.minX, editor.maxX - size.width + 2 * LinkForm.margin))
        panel.setFrame(NSRect(
            x: left - LinkForm.margin, y: caret.minY - 6 - size.height + LinkForm.margin, width: size.width, height: size.height
        ), display: false)
        window.addChildWindow(panel, ordered: .above)
        panel.makeKeyAndOrderFront(nil)
    }

    func close() {
        guard Self.current === self else { return }
        Self.current = nil
        let parent = view?.window
        parent?.removeChildWindow(panel)
        panel.orderOut(nil)
        // Clicking another app or window keeps the keyboard there.
        if NSApp.isActive, NSApp.keyWindow == nil || NSApp.keyWindow === panel { parent?.makeKey() }
        view?.takeFocus()
    }

    func windowDidResignKey(_ notification: Notification) { close() }

    private func apply(_ url: URL?) {
        close()
        guard let view, NSMaxRange(range) <= (view.string as NSString).length else { return }
        view.link(range, to: url)
    }

    /// The address typed, made whole; nil when it isn't one (rich-text.ts linkUrl).
    static func address(_ input: String) -> URL? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty || text.contains(where: \.isWhitespace) { return nil }
        if text.contains(/^(https?:\/\/|mailto:|tel:)./.ignoresCase()) { return URL(string: text) }
        if text.contains(/^[^@\/:]+@[^@\/:]+\.[^@\/:]+$/) { return URL(string: "mailto:\(text)") }
        return text.contains(/^[^\s\/:@]+\.[^\s\/:@]{2,}(:\d+)?([\/?#]|$)/) ? URL(string: "https://\(text)") : nil
    }
}

/// Borderless windows don't take the keyboard by default.
private final class LinkPanel: NSPanel {
    override var canBecomeKey: Bool { true }
}

private struct LinkForm: View {
    /// Room for the shadow.
    static let margin: CGFloat = 40
    @Environment(\.palette) private var p
    @State var url: String
    let editing: Bool
    let apply: (URL?) -> Void
    @State private var invalid = false
    @FocusState private var focused: Bool

    private var blank: Bool { url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        HStack(spacing: 4) {
            TextField("Paste or type a link", text: $url)
                .textFieldStyle(.plain)
                .font(BoltyFont.sans(13))
                .foregroundStyle(invalid ? p.warn : p.ink)
                .focused($focused)
                .onChange(of: url) { invalid = false }
                .onSubmit(submit)
                .padding(.horizontal, 8)
                .accessibilityLabel("Link address")
            Button(editing && blank ? "Remove" : "Link", action: submit)
                .font(BoltyFont.sans(13, .medium))
                .foregroundStyle(p.ink2)
                .buttonStyle(.pressable)
                .padding(.horizontal, 8)
        }
        .frame(width: 300, height: 44)
        .background(p.bg2, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(p.line2))
        .shadow(color: .black.opacity(0.16), radius: 20, y: 10)
        .padding(Self.margin)
        .onAppear { DispatchQueue.main.async { focused = true } }
    }

    private func submit() {
        let address = LinkPrompt.address(url)
        if address == nil && !blank { return invalid = true }
        apply(address)
    }
}
