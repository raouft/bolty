import AppKit
import BoltyCore
import Foundation
import Observation

/// The open draft in ComposerCard; autosaves through the core.
@MainActor
@Observable
final class ComposerModel {
    let mode: ComposeMode
    var accountId: String { didSet { scheduleSave() } }
    var to: String { didSet { scheduleSave() } }
    var cc: String { didSet { scheduleSave() } }
    var bcc: String { didSet { scheduleSave() } }
    var subject: String { didSet { scheduleSave() } }
    var body: NSAttributedString {
        didSet {
            bodyEdited = true
            scheduleSave()
        }
    }
    private(set) var attachments: [DraftAttachment] { didSet { scheduleSave() } }
    /// Brings the sent thread back if nobody has replied by then.
    var remindAt: Int64? { didSet { scheduleSave() } }
    /// Cc and Bcc stay folded until asked for (⌘⇧C, ⌘⇧B or the chevron), or until they hold an address.
    var ccOpen = false
    var bccOpen = false
    /// Set by the shortcuts; the card moves focus there and clears it.
    var focusRequest: CopyLine?
    enum CopyLine { case cc, bcc }
    let suggestions = RecipientSuggestions()
    /// The message's text view while it's on screen.
    @ObservationIgnored weak var editor: PlaceholderTextView?
    /// What the caret or selection is in, for the toolbar.
    var formats: Set<TextFormat> = []
    private var draft: Draft
    @ObservationIgnored private weak var app: AppModel?
    @ObservationIgnored private var saveTask: Task<Void, Never>?
    /// Sent, discarded or closed: nothing more to save.
    @ObservationIgnored private var finished = false
    /// Typed in since the last save, so closing must save it.
    @ObservationIgnored private var edited = false
    /// Until then the draft keeps its own HTML, which can hold more than the editor shows.
    @ObservationIgnored private var bodyEdited = false
    /// Files still being read; false if one couldn't be added. Sending and closing wait for it.
    @ObservationIgnored private var attaching: Task<Bool, Never>?
    /// Gmail takes 25 MB of encoded mail, about a third more than the files themselves.
    private static let attachmentLimit: UInt64 = 18 * 1024 * 1024

    init(draft: Draft, mode: ComposeMode, app: AppModel) {
        self.draft = draft
        self.mode = mode
        self.app = app
        accountId = draft.accountId
        to = draft.to.joined(separator: ", ")
        cc = draft.cc.joined(separator: ", ")
        bcc = draft.bcc.joined(separator: ", ")
        subject = draft.subject
        attachments = draft.attachments
        remindAt = draft.remindAt
        body = Self.attributed(draft.bodyHtml, fallback: draft.bodyText)
    }

    /// A saved or bounced draft: replies keep their thread, anything else reopens as new (actions.ts).
    convenience init(restoring draft: Draft, app: AppModel) {
        self.init(draft: draft, mode: draft.threadId == nil ? .new : .reply, app: app)
    }

    var isReply: Bool { mode == .reply || mode == .replyAll }
    /// "Intake Breathing, Alex" for the inline reply's "Draft to …" line.
    var recipientNames: String {
        splitRecipients(value: to).map { recipient in
            let parts = recipientParts(recipient: recipient)
            return parts.fullName.isEmpty ? parts.email : parts.fullName
        }.joined(separator: ", ")
    }

    var isThreaded: Bool { draft.threadId != nil }
    /// Replies and forwards render under this thread in the reader.
    var draftId: String { draft.id }
    var threadKey: ThreadKey? { draft.threadId.map { ThreadKey(accountId: draft.accountId, threadId: $0) } }

    private static func attributed(_ html: String, fallback: String) -> NSAttributedString {
        let font = BoltyFont.message
        let base: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: NSColor.textColor]
        let (marked, embeds) = Self.withMarkers(html)
        guard !html.isEmpty, let data = Self.withoutRemoteLoads(marked).data(using: .utf8),
              // Without an encoding the importer reads Windows-1252, which garbles every “’” and “é”.
              let parsed = NSMutableAttributedString(
                  html: data, options: [.characterEncoding: String.Encoding.utf8.rawValue], documentAttributes: nil
              )
        else { return NSAttributedString(string: fallback, attributes: base) }
        // The importer sets Times wherever the mail names no font; the editor's font keeps bold and italic.
        if parsed.string.hasSuffix("\n") { parsed.deleteCharacters(in: NSRange(location: parsed.length - 1, length: 1)) }
        let all = NSRange(location: 0, length: parsed.length)
        parsed.enumerateAttribute(.font, in: all) { value, range, _ in
            let traits = (value as? NSFont)?.fontDescriptor.symbolicTraits ?? []
            var styled = font
            if traits.contains(.bold) { styled = NSFontManager.shared.convert(styled, toHaveTrait: .boldFontMask) }
            if traits.contains(.italic) { styled = NSFontManager.shared.convert(styled, toHaveTrait: .italicFontMask) }
            parsed.addAttribute(.font, value: styled, range: range)
        }
        parsed.addAttribute(.foregroundColor, value: NSColor.textColor, range: all)
        parsed.openLines(at: parsed.paragraphGaps(in: all), base)
        parsed.enumerateAttribute(.paragraphStyle, in: NSRange(location: 0, length: parsed.length)) { value, range, _ in
            guard let style = (value as? NSParagraphStyle)?.mutableCopy() as? NSMutableParagraphStyle,
                  style.textLists.isEmpty else { return }
            style.paragraphSpacing = 0
            style.paragraphSpacingBefore = 0
            parsed.addAttribute(.paragraphStyle, value: style, range: range)
        }
        dotNumbers(parsed)
        for (index, embed) in embeds.enumerated() {
            let found = (parsed.string as NSString).range(of: marker(index))
            guard found.location != NSNotFound else { continue }
            let text = NSMutableAttributedString(attachment: EmbeddedHTML(embed))
            text.addAttributes(base, range: NSRange(location: 0, length: text.length))
            parsed.replaceCharacters(in: found, with: text)
        }
        return parsed
    }

    /// The importer numbers lists "1"; mail and the editor's own lists write "1.".
    private static func dotNumbers(_ text: NSMutableAttributedString) {
        var dotted: [ObjectIdentifier: NSTextList] = [:]
        var items: [NSRange] = []
        (text.string as NSString).enumerateSubstrings(
            in: NSRange(location: 0, length: text.length), options: [.byParagraphs, .substringNotRequired]
        ) { _, _, range, _ in items.append(range) }
        // From the end, so the dots don't move the lines still to do.
        for range in items.reversed() where range.length > 0 {
            guard let style = text.attribute(.paragraphStyle, at: range.location, effectiveRange: nil) as? NSParagraphStyle,
                  style.textLists.contains(where: { $0.markerFormat == .decimal }) else { continue }
            let next = style.mutableCopy() as! NSMutableParagraphStyle
            next.textLists = style.textLists.map { list in
                guard list.markerFormat == .decimal else { return list }
                if let known = dotted[ObjectIdentifier(list)] { return known }
                let made = NSTextList(markerFormat: .init("{decimal}."), options: 0)
                made.startingItemNumber = list.startingItemNumber
                dotted[ObjectIdentifier(list)] = made
                return made
            }
            text.addAttribute(.paragraphStyle, value: next, range: range)
            let number = (text.string as NSString).range(of: "^\\t[0-9]+(?=\\t)", options: .regularExpression, range: range)
            if style.textLists.last?.markerFormat == .decimal, number.location != NSNotFound {
                text.replaceCharacters(in: NSRange(location: NSMaxRange(number), length: 0), with: ".")
            }
        }
    }

    private static func marker(_ index: Int) -> String { "\u{E000}\(index)\u{E001}" }

    /// Pictures and tables, which the editor can't edit, swapped for markers it can find again.
    private static func withMarkers(_ html: String) -> (String, [String]) {
        var out = "", embeds: [String] = []
        var rest = html[...]
        var table: (start: String.Index, depth: Int)?
        let tag = /<(?:(img)\b[^>]*|(\/?)table\b[^>]*)>/.ignoresCase()
        while let match = rest.firstMatch(of: tag) {
            defer { rest = rest[match.range.upperBound...] }
            let closes = match.output.2 == "/"
            if let open = table {
                if match.output.1 != nil { continue }
                let depth = open.depth + (closes ? -1 : 1)
                table = depth == 0 ? nil : (open.start, depth)
                guard depth == 0 else { continue }
                out += marker(embeds.count)
                embeds.append(String(html[open.start..<match.range.upperBound]))
            } else {
                out += rest[..<match.range.lowerBound]
                if match.output.1 != nil {
                    out += marker(embeds.count)
                    embeds.append(String(match.output.0))
                } else if !closes {
                    table = (match.range.lowerBound, 1)
                }
            }
        }
        // A table left open runs to the end.
        if let table {
            out += marker(embeds.count)
            embeds.append(String(html[table.start...]))
        } else {
            out += rest
        }
        return (out, embeds)
    }

    /// Quoted mail is untrusted and the HTML importer fetches whatever it references, so drop everything that loads.
    private static func withoutRemoteLoads(_ html: String) -> String {
        let patterns = [
            "<(script|style|iframe|object|embed|video|audio|svg|picture)\\b[^>]*>.*?</\\1\\s*>",
            "<(img|link|source|base|meta)\\b[^>]*>",
            "\\s(background|src|srcset|poster)\\s*=\\s*(\"[^\"]*\"|'[^']*'|[^\\s>]+)",
            "url\\([^)]*\\)",
        ]
        return patterns.reduce(html) {
            $0.replacingOccurrences(of: $1, with: "", options: [.regularExpression, .caseInsensitive])
        }
    }

    private func current() -> Draft {
        var d = draft
        d.accountId = accountId
        d.to = splitRecipients(value: to)
        d.cc = splitRecipients(value: cc)
        d.bcc = splitRecipients(value: bcc)
        d.subject = subject
        if bodyEdited {
            d.bodyHtml = body.emailHTML
            d.bodyText = body.emailText
        }
        d.attachments = attachments
        d.remindAt = remindAt
        return d
    }

    private func scheduleSave() {
        guard !finished else { return }
        edited = true
        let previous = saveTask
        previous?.cancel()
        saveTask = Task {
            try? await Task.sleep(for: .milliseconds(800))
            guard !Task.isCancelled else { return }
            await previous?.value
            await save()
        }
    }

    private func save() async {
        guard let core = app?.core, !finished else { return }
        let snapshot = current()
        edited = false
        if let saved = try? await core.saveDraft(draft: snapshot) { draft = saved } else { edited = true }
    }

    /// Adds the snippet at the caret, filled in for the first recipient (actions.ts insertSnippet).
    func insert(_ snippet: Snippet) {
        let parts = recipientParts(recipient: splitRecipients(value: to).first ?? "")
        let text = renderSnippet(
            body: snippet.body,
            variables: SnippetVariables(firstName: parts.firstName, fullName: parts.fullName, email: parts.email, subject: subject)
        )
        if let editor {
            editor.takeFocus()
            let caret = editor.selectedRange()
            // Text already at the top keeps its own line.
            let joins = caret == NSRange(location: 0, length: 0) && editor.string.first.map { !$0.isNewline } ?? false
            return editor.insertText(joins ? text + "\n" : text, replacementRange: caret)
        }
        let attributes: [NSAttributedString.Key: Any] = [.font: BoltyFont.message, .foregroundColor: NSColor.textColor]
        let next = NSMutableAttributedString(attributedString: body)
        if next.length > 0 { next.append(NSAttributedString(string: "\n\n", attributes: attributes)) }
        next.append(NSAttributedString(string: text, attributes: attributes))
        body = next
    }

    func reveal(_ line: CopyLine) {
        if line == .cc { ccOpen = true } else { bccOpen = true }
        focusRequest = line
    }

    /// Leaving the draft: the core keeps it if anything's written in it and drops it otherwise.
    func close() {
        guard !finished else { return }
        finished = true
        let previous = saveTask
        previous?.cancel()
        guard let core = app?.core else { return }
        Task {
            _ = await attaching?.value
            await previous?.value
            do {
                _ = try await core.closeDraft(draft: current(), edited: edited)
            } catch where edited {
                app?.showToast(AppModel.Toast(message: "Couldn’t save draft: \(AppModel.userFacing(error.localizedDescription))"))
            } catch {}
        }
    }

    /// Saves what the autosave hasn't yet, before the app quits.
    func flush() async {
        _ = await attaching?.value
        saveTask?.cancel()
        await saveTask?.value
        if edited { await save() }
    }

    /// Sends after the undo window, or at `at` for send later. A save already in the core goes first,
    /// or it would turn the send back into a draft.
    func send(at: Int64? = nil) {
        guard !finished else { return }
        if let attaching {
            Task {
                // A file that couldn't be added keeps the draft open, so it isn't sent without it.
                if await attaching.value { send(at: at) }
            }
            return
        }
        finished = true
        let pending = saveTask
        pending?.cancel()
        app?.send(current(), at: at, after: pending)
    }

    /// Waits out any save already in the core, which would otherwise recreate the deleted draft.
    func discard() {
        finished = true
        let pending = saveTask
        pending?.cancel()
        guard let core = app?.core else { return }
        Task {
            await pending?.value
            try? await core.deleteDraft(draftId: draft.id)
        }
    }

    func addAttachments(_ urls: [URL]) {
        guard let core = app?.core else { return }
        edited = true
        let previous = attaching
        let task = Task {
            var ok = await previous?.value ?? true
            for url in urls {
                @MainActor func fail(_ reason: String) {
                    ok = false
                    app?.showToast(AppModel.Toast(message: "Couldn’t attach \(url.lastPathComponent): \(reason)"), duration: .seconds(5))
                }
                let type = (try? url.resourceValues(forKeys: [.contentTypeKey]).contentType)?.preferredMIMEType
                let limit = Self.attachmentLimit
                let read = Task.detached { () -> Data? in
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                    // Checked first, so a huge file isn't read into memory.
                    let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
                    return UInt64(size) > limit ? nil : try Data(contentsOf: url)
                }
                do {
                    guard let data = try await read.value, attachments.reduce(UInt64(data.count), { $0 + $1.size }) <= limit else {
                        fail("attachments can’t be over 18 MB in total")
                        continue
                    }
                    attachments.append(try await core.addAttachment(
                        filename: url.lastPathComponent, mimeType: type ?? "application/octet-stream", data: data
                    ))
                } catch {
                    fail(AppModel.userFacing(error.localizedDescription))
                }
            }
            return ok
        }
        attaching = task
        Task {
            _ = await task.value
            if attaching == task { attaching = nil }
        }
    }

    func removeAttachment(at index: Int) {
        guard attachments.indices.contains(index) else { return }
        attachments.remove(at: index)
    }
}
