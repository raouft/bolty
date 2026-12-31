import AppKit
import BoltyCore
import Observation
import UniformTypeIdentifiers
import WebKit

/// Keeps recent and about-to-open threads fully prepared — detail, rendered documents and
/// laid-out web views — so the reader opens at final height without fetching or reflowing.
@MainActor
final class ReaderCache {
    struct Entry {
        let detail: ThreadDetail
        let bodies: [String: EmailBody]
        /// Gmail's copy of a reply sent from here → the id it was shown under while going out.
        var sentAs: [String: String] = [:]
    }

    private let core: BoltyCore
    private var options: RenderOptions
    /// Width of the reader's body column; preloaded bodies lay out at it.
    var width: CGFloat = 624
    private var entries: [ThreadKey: Entry] = [:]
    private var stale: Set<ThreadKey> = []
    private var recent: [ThreadKey] = []
    private var inflight: [ThreadKey: Task<Entry?, Error>] = [:]
    private var latest: [ThreadKey: Int] = [:]
    private var fetchCount = 0
    private var prefetchTask: Task<Void, Never>?
    private static let capacity = 12

    init(core: BoltyCore, dark: Bool, blockTrackers: Bool) {
        self.core = core
        options = Self.options(dark: dark, blockTrackers: blockTrackers)
    }

    private static func options(dark: Bool, blockTrackers: Bool) -> RenderOptions {
        RenderOptions(appearance: dark ? .dark : .light, fontBaseUrl: EmailBody.fontBaseURL, blockTrackers: blockTrackers)
    }

    func entry(_ key: ThreadKey) -> Entry? { entries[key] }
    func isStale(_ key: ThreadKey) -> Bool { stale.contains(key) }

    /// Cached entry unless missing or stale; concurrent callers share one load.
    func load(_ key: ThreadKey) async throws -> Entry? {
        if let entry = entries[key], !stale.contains(key) {
            touch(key)
            return entry
        }
        // A load that started before an invalidation can't serve callers after it.
        if let task = inflight[key], !stale.contains(key) { return try await task.value }
        stale.remove(key)
        fetchCount += 1
        let token = fetchCount
        latest[key] = token
        let task = Task { try await fetch(key, token: token) }
        inflight[key] = task
        defer {
            if latest[key] == token {
                inflight[key] = nil
                latest[key] = nil
            }
        }
        return try await task.value
    }

    /// Prepares the threads around the cursor once it settles, so fast j/k skims don't hydrate every row.
    func prefetch(_ keys: [ThreadKey]) {
        prefetchTask?.cancel()
        prefetchTask = Task {
            try? await Task.sleep(for: .milliseconds(120))
            for key in keys where !Task.isCancelled {
                _ = try? await load(key)
            }
        }
    }

    func invalidate(accountId: String, threadIds: [String]) {
        for id in threadIds {
            let key = ThreadKey(accountId: accountId, threadId: id)
            if entries[key] != nil || inflight[key] != nil { stale.insert(key) }
        }
    }

    /// Shows prepared bodies again when a setting they were rendered with changes.
    func setOptions(dark: Bool, blockTrackers: Bool) {
        let next = Self.options(dark: dark, blockTrackers: blockTrackers)
        guard next != options else { return }
        options = next
        for (key, entry) in entries {
            Task { await renderBodies(entry.detail.messages, into: entry.bodies, key: key) }
        }
    }

    private func fetch(_ key: ThreadKey, token: Int) async throws -> Entry? {
        let loaded: ThreadDetail?
        do {
            loaded = try await core.thread(accountId: key.accountId, threadId: key.threadId)
        } catch {
            if let cached = entries[key] { return cached }
            throw error
        }
        guard let detail = loaded else { return entries[key] }
        guard latest[key] == token else { return entries[key] }
        // A message re-read with other content needs a new body.
        let cached = entries[key]
        var existing = (cached?.bodies ?? [:]).filter { id, _ in
            guard let old = cached?.detail.messages.first(where: { $0.id == id }),
                  let new = detail.messages.first(where: { $0.id == id }) else { return true }
            return old.bodyHtml == new.bodyHtml && old.bodyText == new.bodyText && old.attachments == new.attachments
        }
        // Gmail's copy of a sent reply has a new id; in the reply's own row and web view it updates in place
        // (message-folds.svelte.ts `keyOf`).
        var sentAs = cached?.sentAs ?? [:]
        if let old = cached?.detail.messages, let reply = old.last(where: \.isSending), !detail.messages.contains(where: { $0.id == reply.id }),
           let sent = detail.messages.first(where: { m in m.labelIds.contains("SENT") && !old.contains { $0.id == m.id } }),
           let body = existing.removeValue(forKey: reply.id) {
            body.reuse(attachments: sent.attachments)
            existing[sent.id] = body
            sentAs[sent.id] = reply.id
        }
        // Only open messages get a web view up front; a long thread's collapsed ones load when expanded.
        let open = Set(detail.openMessageIds)
        var bodies: [String: EmailBody] = [:]
        for message in detail.messages where open.contains(message.id) || cached?.bodies[message.id] != nil {
            bodies[message.id] = existing[message.id] ?? makeBody(message)
        }
        await renderBodies(detail.messages, into: bodies, key: key)
        guard latest[key] == token else { return entries[key] }
        let entry = Entry(detail: detail, bodies: bodies, sentAs: sentAs)
        entries[key] = entry
        touch(key)
        return entry
    }

    /// The body for a message expanded after the thread opened.
    func body(for message: Message, key: ThreadKey) async -> EmailBody {
        if let body = entries[key]?.bodies[message.id] { return body }
        let body = makeBody(message)
        await renderBodies([message], into: [message.id: body], key: key)
        if let entry = entries[key] {
            entries[key] = Entry(detail: entry.detail, bodies: entry.bodies.merging([message.id: body]) { old, _ in old }, sentAs: entry.sentAs)
        }
        return entries[key]?.bodies[message.id] ?? body
    }

    private func makeBody(_ message: Message) -> EmailBody {
        EmailBody(attachments: message.attachments, width: width, loadAttachment: { [core] in try await Self.data(core, $0) })
    }

    private func renderBodies(_ messages: [Message], into bodies: [String: EmailBody], key: ThreadKey) async {
        let options = options
        let inputs = messages.filter { bodies[$0.id].map { $0.renderedWith != options } ?? false }
        guard !inputs.isEmpty else { return }
        let documents = await Self.render(inputs, options)
        // The settings changed meanwhile; only the newest rendering may show.
        guard options == self.options else { return await renderBodies(messages, into: bodies, key: key) }
        for (id, rendered) in documents { bodies[id]?.show(rendered, options: options) }
    }

    /// Every message as it would show, by id.
    func documents(_ messages: [Message]) async -> [String: String] {
        Dictionary(await Self.render(messages, options).map { ($0, $1.document) }) { first, _ in first }
    }

    private static func render(_ messages: [Message], _ options: RenderOptions) async -> [(String, RenderedEmail)] {
        let inputs = messages.map { ($0.id, $0.bodyHtml, $0.bodyText, $0.hasHtml) }
        return await Task.detached(priority: .userInitiated) {
            inputs.map { id, html, text, hasHtml in
                (id, renderEmail(html: html, text: text, hasHtml: hasHtml, options: options))
            }
        }.value
    }

    private func touch(_ key: ThreadKey) {
        recent.removeAll { $0 == key }
        recent.append(key)
        while recent.count > Self.capacity {
            let evicted = recent.removeFirst()
            entries[evicted] = nil
            stale.remove(evicted)
        }
    }

    private static func data(_ core: BoltyCore, _ attachment: Attachment) async throws -> Data {
        guard let id = attachment.attachmentId else { throw CocoaError(.fileNoSuchFile) }
        return try await core.attachment(accountId: attachment.accountId, messageId: attachment.messageId, attachmentId: id)
    }

    func attachmentData(_ attachment: Attachment) async throws -> Data {
        try await Self.data(core, attachment)
    }
}

/// One message body: a long-lived web view showing a `render_email` document. Page scripts
/// are off, links open in the browser, `cid:` images resolve through the core, bundled fonts
/// load from `bolty-asset:`, and `height` tracks content so the thread scrolls as one page.
@MainActor
@Observable
final class EmailBody: NSObject, WKNavigationDelegate, WKDownloadDelegate {
    static let fontBaseURL = "bolty-asset://fonts/"

    /// The email body with keyboard focus, which it takes when a thread opens.
    static var focused: WKWebView? {
        var view = NSApp.keyWindow?.firstResponder as? NSView
        while let current = view {
            if let web = current as? WKWebView { return web }
            view = current.superview
        }
        return nil
    }

    /// The system text selection colour; WebKit's `Highlight` keyword is a fixed slate.
    private static func selectionColour(dark: Bool) -> String {
        var colour = ""
        NSAppearance(named: dark ? .darkAqua : .aqua)?.performAsCurrentDrawingAppearance { colour = hex(.selectedTextBackgroundColor) }
        return colour
    }

    private static func hex(_ colour: NSColor) -> String {
        let c = colour.usingColorSpace(.sRGB) ?? colour
        return String(format: "#%02x%02x%02x", Int((c.redComponent * 255).rounded()), Int((c.greenComponent * 255).rounded()), Int((c.blueComponent * 255).rounded()))
    }

    private static let tightSelection = #"""
    (() => {
      // WebKit can skip the CSS custom highlight on some text runs. Paint the whole
      // line in one layer and blend it with the text so glyphs stay visible.
      const style = document.createElement("style");
      style.textContent = "::selection { background: transparent; }"
        + " #bolty-selection { position: absolute; inset: 0; pointer-events: none; z-index: 2147483647; mix-blend-mode: var(--bolty-selection-blend, multiply); }"
        + " #bolty-selection div { position: absolute; background: var(--bolty-selection); }";
      document.head.appendChild(style);
      const layer = document.createElement("div");
      layer.id = "bolty-selection";
      document.documentElement.appendChild(layer);

      // Each text box also carries its line box (half the leading above and below), which the bands fill.
      const collect = (range) => {
        const rects = [], images = [];
        const root = range.commonAncestorContainer;
        const walker = document.createTreeWalker(root.nodeType === 3 ? root.parentNode : root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          if (!range.intersectsNode(node)) continue;
          if (node.nodeType === 1) {
            if (node.tagName === "IMG" && range.isPointInRange(node, 0)) images.push(node.getBoundingClientRect());
            continue;
          }
          // A selection's ends drop whitespace, so one starting past a line's last word doesn't band that line.
          let start = 0, end = node.length;
          if (node === range.startContainer) for (start = range.startOffset; start < end && /\s/.test(node.data[start]); ) start++;
          if (node === range.endContainer) for (end = range.endOffset; end > start && /\s/.test(node.data[end - 1]); ) end--;
          if (!node.data.slice(start, end).trim()) continue;
          const part = document.createRange();
          part.setStart(node, start);
          part.setEnd(node, end);
          const lineHeight = parseFloat(getComputedStyle(node.parentElement).lineHeight);
          for (const r of part.getClientRects()) {
            if (r.width < 0.5 || r.height <= 0) continue;
            const leading = lineHeight > r.height ? (lineHeight - r.height) / 2 : 0;
            rects.push({ left: r.left, right: r.right, top: r.top, bottom: r.bottom, lineTop: r.top - leading, lineBottom: r.bottom + leading });
          }
        }
        return { rects, images };
      };

      const paint = () => {
        layer.replaceChildren();
        const selection = getSelection();
        if (!selection.rangeCount || selection.isCollapsed) return;
        const { rects, images } = collect(selection.getRangeAt(0));
        // Boxes sharing a line merge into one band as tall as its tallest line box.
        const rows = [];
        for (const r of rects.sort((a, b) => a.top - b.top || a.left - b.left)) {
          const row = rows.find((row) => Math.min(row.bottom, r.bottom) - Math.max(row.top, r.top) > Math.min(row.bottom - row.top, r.bottom - r.top) / 2);
          if (row) {
            row.top = Math.min(row.top, r.top);
            row.bottom = Math.max(row.bottom, r.bottom);
            row.lineTop = Math.min(row.lineTop, r.lineTop);
            row.lineBottom = Math.max(row.lineBottom, r.lineBottom);
            row.rects.push(r);
          } else rows.push({ top: r.top, bottom: r.bottom, lineTop: r.lineTop, lineBottom: r.lineBottom, rects: [r] });
        }
        rows.sort((a, b) => a.top - b.top);
        // Overlapping bands meet halfway, never over the neighbouring line's text.
        for (let i = 1; i < rows.length; i++) {
          const above = rows[i - 1], row = rows[i];
          if (above.lineBottom <= row.lineTop) continue;
          const middle = Math.min(Math.max((above.lineBottom + row.lineTop) / 2, above.bottom), row.top);
          above.lineBottom = Math.min(above.lineBottom, middle);
          row.lineTop = Math.max(row.lineTop, middle);
        }
        const fill = (left, top, right, bottom, opacity = 1) => {
          if (right - left < 0.5 || bottom - top < 0.5) return;
          const box = document.createElement("div");
          box.style.cssText = `left:${left + scrollX}px;top:${top + scrollY}px;width:${right - left}px;height:${bottom - top}px;opacity:${opacity}`;
          layer.appendChild(box);
        };
        for (const r of images) fill(r.left, r.top, r.right, r.bottom, 0.45);
        // Join small gaps between inline runs, but leave separate columns apart.
        for (const row of rows) {
          row.rects.sort((a, b) => a.left - b.left);
          let { left, right } = row.rects[0];
          for (const r of row.rects) {
            if (r.left - right >= 6) {
              fill(left, row.lineTop, right, row.lineBottom);
              left = r.left;
            }
            right = Math.max(right, r.right);
          }
          fill(left, row.lineTop, right, row.lineBottom);
        }
      };

      let frame = 0;
      const schedule = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(paint); };
      document.addEventListener("selectionchange", schedule);
      window.addEventListener("resize", schedule);
    })();
    """#

    struct Search: Equatable {
        let query: String
        /// Folded quotes too.
        let quotes: Bool
    }

    /// An email's text, compacted, without its folded quotes and with them.
    struct PlainText {
        let text: String
        let all: String
    }

    /// find-in-email.ts, except that matches are painted in a layer like the selection above.
    private static let findBridge = #"""
    (() => {
      const fold = (value) => value.normalize("NFD").replace(/[\p{M}\p{Cf}]/gu, "").toLowerCase();
      const compact = (value) => fold(value).replace(/\s+/g, "");

      const plainText = (html) => {
        const { body } = new DOMParser().parseFromString(html, "text/html");
        for (const hidden of body.querySelectorAll('style, script, title, summary, [hidden], [style*="display:none"], [style*="display: none"]')) hidden.remove();
        const all = compact(body.textContent);
        for (const quote of body.querySelectorAll("details.bolty-quote")) quote.remove();
        return [compact(body.textContent), all];
      };

      // Kept between keystrokes, until what shows changes.
      let cached = null;
      document.addEventListener("toggle", () => { cached = null; }, true);
      window.addEventListener("resize", () => { cached = null; });
      const visibleText = () => {
        const body = document.body;
        const boxes = new Map();
        const boxOf = (element) => {
          let box = boxes.get(element);
          if (!box) {
            let block = element;
            while (block !== body && block.parentElement && /^(inline|contents)$/.test(getComputedStyle(block).display)) block = block.parentElement;
            const visible = element.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && !element.closest("summary, details:not([open])");
            boxes.set(element, (box = { block, visible }));
          }
          return box;
        };

        // The folded text, and where each of its characters came from.
        let text = "", block = null, last = null;
        const nodes = [], starts = [], ends = [];
        const push = (value, node, start, end) => {
          for (const char of value.split("")) {
            if (char === " " && (!text || /\s$/.test(text))) continue;
            text += char;
            nodes.push(node);
            starts.push(start);
            ends.push(end);
          }
        };
        const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          if (node.nodeType === 1) {
            if (node.tagName === "BR" && last) push(" ", last, last.length, last.length);
            continue;
          }
          const box = boxOf(node.parentElement);
          if (!box.visible) continue;
          if (box.block !== block && last) push("\n", last, last.length, last.length);
          block = box.block;
          last = node;
          let offset = 0;
          for (const char of node.data) {
            const end = offset + char.length;
            push(/\s/.test(char) ? " " : char < "\x80" ? char.toLowerCase() : fold(char), node, offset, end);
            offset = end;
          }
        }
        return { text, nodes, starts, ends };
      };

      const find = (query, quotes) => {
        const needle = fold(query).replace(/\s+/g, " ").trim();
        if (!needle || !document.body) return [];

        const opened = quotes ? [...document.querySelectorAll("details.bolty-quote:not([open])")] : [];
        for (const quote of opened) quote.open = true;
        if (opened.length) cached = null;
        const { text, nodes, starts, ends } = (cached ??= visibleText());

        const found = [];
        for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
          const range = document.createRange();
          const end = at + needle.length - 1;
          range.setStart(nodes[at], starts[at]);
          range.setEnd(nodes[end], ends[end]);
          found.push(range);
        }
        for (const quote of opened) if (!found.some((range) => range.intersectsNode(quote))) {
          quote.open = false;
          cached = null;
        }
        return found;
      };

      const style = document.createElement("style");
      style.textContent = "#bolty-find { position: absolute; inset: 0; pointer-events: none; z-index: 2147483646; mix-blend-mode: var(--bolty-selection-blend, multiply); }"
        + " #bolty-find div { position: absolute; border-radius: 2px; background: var(--bolty-find); }"
        + " #bolty-find .current { background: var(--bolty-find-current); }";
      document.head.appendChild(style);
      const layer = document.createElement("div");
      layer.id = "bolty-find";
      document.documentElement.appendChild(layer);

      let ranges = [], current = -1;
      const paint = () => {
        const marks = [];
        ranges.forEach((range, index) => {
          for (const r of range.getClientRects()) {
            if (r.width < 0.5 || r.height <= 0) continue;
            const mark = document.createElement("div");
            if (index === current) mark.className = "current";
            mark.style.cssText = `left:${r.left + scrollX}px;top:${r.top + scrollY}px;width:${r.width}px;height:${r.height}px`;
            marks.push(mark);
          }
        });
        layer.replaceChildren(...marks);
      };
      window.addEventListener("resize", () => ranges.length && paint());

      window.__boltyFind = {
        plainText,
        paint,
        search(query, quotes, index) {
          ranges = find(query, quotes);
          current = index;
          paint();
          return ranges.length;
        },
        mark(index) {
          current = index;
          paint();
        },
        /** Where a match is in the email. */
        place(index) {
          const r = ranges[index]?.getBoundingClientRect();
          return r ? [r.top + scrollY, r.height] : null;
        },
      };
      webkit.messageHandlers.ready.postMessage(null);
    })();
    """#

    /// Text to mark; nil for none.
    @ObservationIgnored private(set) var search: Search?
    @ObservationIgnored private var marked = -1
    /// How many matches the last search found.
    private(set) var matches: (search: Search, count: Int)?
    @ObservationIgnored private var ready = false

    /// Content height once laid out; 0 until the first measurement.
    private(set) var height: CGFloat = 0
    @ObservationIgnored private(set) var renderedWith: RenderOptions?
    /// The services whose tracking images were removed.
    private(set) var trackers: [String] = []
    /// The email renders on a light page, so its card uses the light palette (FocusView.svelte `canvases`).
    private(set) var lightCanvas = false
    @ObservationIgnored let webView: PassthroughWebView
    @ObservationIgnored var onDownloadError: ((String) -> Void)?
    @ObservationIgnored var onMailto: ((String) -> Void)?
    /// Reports the address of the link under the pointer, and nil once it leaves.
    @ObservationIgnored var onHoverLink: ((String?) -> Void)?
    @ObservationIgnored private var hoveringLink = false
    @ObservationIgnored private var attachments: [Attachment]
    @ObservationIgnored private let loadAttachment: @MainActor (Attachment) async throws -> Data
    @ObservationIgnored private var document = ""
    @ObservationIgnored private var tasks: [ObjectIdentifier: Task<Void, Never>] = [:]
    @ObservationIgnored private var activeDownloads: [ObjectIdentifier: WKDownload] = [:]
    @ObservationIgnored private var downloadTargets: [ObjectIdentifier: URL] = [:]

    private static let bodyBridge = #"""
    (() => {
      document.addEventListener("toggle", () => webkit.messageHandlers.resize.postMessage(null), true);
      document.addEventListener("load", (e) => {
        if (e.target && e.target.tagName === "IMG") webkit.messageHandlers.resize.postMessage(null);
      }, true);
      // The view is as tall as its email, so the reader around it scrolls to a link within the email.
      document.addEventListener("click", (e) => {
        const href = e.target instanceof Element && e.target.closest("a[href], area[href]")?.getAttribute("href")?.trim();
        if (!href || !href.startsWith("#")) return;
        e.preventDefault();
        let name = href.slice(1);
        try { name = decodeURIComponent(name); } catch {}
        const target = name && (document.getElementById(name) || document.getElementsByName(name)[0]);
        if (target) webkit.messageHandlers.resize.postMessage(target.getBoundingClientRect().top + scrollY);
      });
      // Mirrors email-body-frame.svelte `hoverLink`.
      window.__boltyLink = "";
      const hover = (target) => {
        const link = target instanceof Element && target.closest("a[href], area[href]");
        let url = link && !link.getAttribute("href").trim().startsWith("#") ? String(link.href) : "";
        try {
          // A name before the @ can pose as the site.
          const parsed = new URL(url);
          if (/^https?:$/.test(parsed.protocol)) parsed.username = parsed.password = "";
          url = parsed.href;
        } catch {}
        url = url.slice(0, 500);
        if (url === window.__boltyLink) return;
        window.__boltyLink = url;
        webkit.messageHandlers.link.postMessage(url);
      };
      document.addEventListener("mousemove", (e) => hover(e.target));
      document.documentElement.addEventListener("mouseleave", () => hover(null));
      document.addEventListener("contextmenu", (e) => {
        const img = (e.target instanceof Element && e.target.closest("img"))
          || document.elementsFromPoint(e.clientX, e.clientY).find((el) => el.tagName === "IMG");
        window.__boltyContextImage = img
          ? { src: img.currentSrc || img.getAttribute("src") || "", alt: img.getAttribute("alt") || "" }
          : null;
      }, true);
    })();
    """#

    init(attachments: [Attachment], width: CGFloat, loadAttachment: @escaping @MainActor (Attachment) async throws -> Data) {
        self.attachments = attachments
        self.loadAttachment = loadAttachment
        let config = WKWebViewConfiguration()
        config.writingToolsBehavior = .none
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        config.setURLSchemeHandler(AssetSchemeHandler.shared, forURLScheme: "bolty-asset")
        config.websiteDataStore = .nonPersistent()
        let handler = SchemeProxy()
        config.setURLSchemeHandler(handler, forURLScheme: "cid")
        // Page scripts are off; this isolated script reports folded-quote toggles and late image
        // loads for re-measurement, scrolls to links within the email, names the hovered link, and records the right-clicked image for "Download Image".
        let resize = ResizeProxy()
        config.userContentController.addUserScript(WKUserScript(
            source: Self.bodyBridge,
            injectionTime: .atDocumentEnd, forMainFrameOnly: true, in: .defaultClient
        ))
        config.userContentController.add(resize, contentWorld: .defaultClient, name: "resize")
        config.userContentController.add(resize, contentWorld: .defaultClient, name: "link")
        config.userContentController.addUserScript(WKUserScript(
            source: Self.tightSelection, injectionTime: .atDocumentEnd, forMainFrameOnly: true, in: .defaultClient
        ))
        config.userContentController.add(resize, contentWorld: .defaultClient, name: "ready")
        config.userContentController.addUserScript(WKUserScript(
            source: Self.findBridge, injectionTime: .atDocumentEnd, forMainFrameOnly: true, in: .defaultClient
        ))
        webView = PassthroughWebView(frame: CGRect(x: 0, y: 0, width: width, height: 1), configuration: config)
        super.init()
        handler.target = self
        resize.target = self
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")
        webView.underPageBackgroundColor = .clear
        webView.onWidthChange = { [weak self] in self?.measure() }
        webView.onLinkLost = { [weak self] in self?.loseLink() }
        webView.onDownloadImage = { [weak self] point in self?.downloadContextImage(at: point) }
    }

    /// Readies the view for another message; what it shows stays up until that one renders.
    func reuse(attachments: [Attachment]) {
        self.attachments = attachments
        renderedWith = nil
    }

    func show(_ rendered: RenderedEmail, options: RenderOptions) {
        renderedWith = options
        lightCanvas = rendered.canvas == .light
        trackers = rendered.trackers
        guard rendered.document != document else { return }
        document = rendered.document
        ready = false
        webView.loadHTMLString(document, baseURL: nil)
    }

    /// The email's text is there, though its images may still be loading.
    fileprivate func becomeReady() {
        ready = true
        let dark = renderedWith?.appearance == .dark && !lightCanvas
        let palette = dark ? Palette.dark : .light
        webView.evaluateJavaScript("""
            document.documentElement.style.setProperty('--bolty-selection', '\(Self.selectionColour(dark: dark))');
            document.documentElement.style.setProperty('--bolty-selection-blend', '\(dark ? "screen" : "multiply")');
            document.documentElement.style.setProperty('--bolty-find', '\(Self.hex(NSColor(palette.find)))');
            document.documentElement.style.setProperty('--bolty-find-current', '\(Self.hex(NSColor(palette.findCurrent)))');
            """, in: nil, in: .defaultClient)
        if search != nil { runSearch() }
    }

    /// Marks a search's matches, `index` more strongly than the rest.
    func find(_ search: Search?, marking index: Int?) {
        guard search != self.search else { return }
        self.search = search
        marked = index ?? -1
        runSearch()
    }

    private func runSearch() {
        guard let search else {
            matches = nil
            if ready { webView.evaluateJavaScript("window.__boltyFind?.search('', false, -1)", in: nil, in: .defaultClient) }
            return
        }
        guard ready else { return }
        Task {
            let count = await call("return window.__boltyFind.search(query, quotes, index)", ["query": search.query, "quotes": search.quotes, "index": marked])
            guard self.search == search, let count = count as? Int else { return }
            matches = (search, count)
        }
    }

    /// Marks one match more strongly than the rest; none for nil.
    func markMatch(_ index: Int?) async {
        marked = index ?? -1
        _ = await call("window.__boltyFind?.mark(index)", ["index": marked])
    }

    /// Scrolls the reader to a match unless it already shows. Returns whether it was in place.
    func revealMatch(_ index: Int) async -> Bool {
        guard let place = await call("return window.__boltyFind?.place(index) ?? null", ["index": index]) as? [NSNumber], place.count == 2,
              let scroll = webView.enclosingScrollView, let page = scroll.documentView else { return false }
        let clip = scroll.contentView
        let top = webView.convert(NSPoint(x: 0, y: place[0].doubleValue), to: page).y
        let bottom = top + place[1].doubleValue
        // Clear of the find bar above and the hints below.
        let shown = (clip.bounds.minY + 56)...(clip.bounds.maxY - 72)
        if shown.contains(top), shown.contains(bottom) { return true }
        let target = max(0, min((top + bottom) / 2 - clip.bounds.height / 2, page.frame.height - clip.bounds.height))
        guard abs(target - clip.bounds.minY) > 1 else { return true }
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: target))
        scroll.reflectScrolledClipView(clip)
        return false
    }

    /// Reads other emails' text here, in documents that never show or load anything.
    func plainTexts(_ documents: [String: String]) async -> [String: PlainText] {
        for _ in 0..<100 where !ready { try? await Task.sleep(for: .milliseconds(20)) }
        let ids = Array(documents.keys)
        let read = await call("return documents.map(window.__boltyFind.plainText)", ["documents": ids.map { documents[$0]! }])
        guard let read = read as? [[String]], read.count == ids.count else { return [:] }
        return Dictionary(uniqueKeysWithValues: zip(ids, read.map { PlainText(text: $0[0], all: $0[1]) }))
    }

    private func call(_ script: String, _ arguments: [String: Any]) async -> Any? {
        try? await webView.callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: .defaultClient)
    }

    fileprivate func hover(_ url: String) {
        hoveringLink = !url.isEmpty
        onHoverLink?(url.isEmpty ? nil : url)
    }

    /// The page doesn't hear that it scrolled or left the window; the next pointer move names the link again.
    private func loseLink() {
        guard hoveringLink else { return }
        hover("")
        webView.evaluateJavaScript("window.__boltyLink = ''", in: nil, in: .defaultClient)
    }

    /// Brings a point of the email to the top of the reader.
    fileprivate func scroll(to y: CGFloat) {
        guard let scroll = webView.enclosingScrollView, let page = scroll.documentView else { return }
        let target = webView.convert(NSPoint(x: 0, y: y), to: page).y - 12
        let clip = scroll.contentView
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: max(0, min(target, page.frame.height - clip.bounds.height))))
        scroll.reflectScrolledClipView(clip)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        measure()
        // Late-loading images and fonts change height after didFinish.
        for delay in [0.3, 1.0, 2.5] {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.measure() }
        }
    }

    /// Lays fixed-width emails wider than the pane out at their own width and scales them down
    /// to fit (email-body-frame.svelte `fitToWidth`), ignoring content hidden in a folded quote;
    /// returns the width and the scaled height.
    /// body, not documentElement: the latter never reports less than the viewport.
    private static let fitAndMeasure = """
    (() => {
      const b = document.body;
      if (!b) return [window.innerWidth, 0];
      b.style.transform = "";
      b.style.width = "";
      b.style.boxSizing = "";
      delete b.dataset.boltyWrap;
      for (const img of document.images) {
        if (img.dataset.boltyOrigHeight !== undefined) {
          if (img.dataset.boltyOrigHeight) {
            img.style.setProperty("height", img.dataset.boltyOrigHeight, img.dataset.boltyOrigHeightPrio || "");
          } else {
            img.style.removeProperty("height");
          }
          if (img.dataset.boltyOrigMinHeight) {
            img.style.setProperty("min-height", img.dataset.boltyOrigMinHeight, img.dataset.boltyOrigMinHeightPrio || "");
          } else {
            img.style.removeProperty("min-height");
          }
          delete img.dataset.boltyOrigHeight;
          delete img.dataset.boltyOrigHeightPrio;
          delete img.dataset.boltyOrigMinHeight;
          delete img.dataset.boltyOrigMinHeightPrio;
        }
      }
      const available = document.documentElement.clientWidth;
      // Widths include the body's own right padding, so centred emails stay centred once scaled.
      const padRight = parseFloat(getComputedStyle(b).paddingRight) || 0;
      // WebKit misplaces the box of an inline wrapped around blocks (a link around a centred logo),
      // so those count only through their children.
      const wrapsBlocks = (el) => getComputedStyle(el).display === "inline" &&
        [...el.children].some((c) => !/^(inline|none|contents)/.test(getComputedStyle(c).display));
      const widest = () => {
        const left = b.getBoundingClientRect().left;
        let w = b.scrollWidth;
        for (const el of b.getElementsByTagName("*")) {
          if (!el.checkVisibility()) continue;
          const right = el.getBoundingClientRect().right - left + padRight;
          if (right > w && !wrapsBlocks(el)) w = right;
        }
        return Math.ceil(w);
      };
      let natural = widest();
      if (natural > available + 1) {
        b.dataset.boltyWrap = "";
        natural = widest();
      }
      const scaled = natural > available + 1;
      // Important, since templates pin `body { transform: scale(1) !important }` and widths.
      const set = (k, v) => b.style.setProperty(k, v, "important");
      if (scaled) {
        set("box-sizing", "border-box");
        set("width", natural + "px");
        // Not laid out again at this: padded 100% widths would outgrow every width given.
        natural = Math.max(natural, widest());
      }
      // Restore proportional height for images stretched vertically by a fixed CSS height
      // (whether clamped by `max-width: 100%`, `width: 100%`, or a sender container).
      for (const img of document.images) {
        if (!img.complete || img.naturalWidth <= 2 || img.naturalHeight <= 2) continue;
        const cs = getComputedStyle(img);
        if (cs.objectFit && cs.objectFit !== "fill") continue;
        const rect = img.getBoundingClientRect();
        if (rect.width <= 2 || rect.height <= 4) continue;
        const expected = rect.width * (img.naturalHeight / img.naturalWidth);
        if (rect.height <= expected * 1.05) continue;
        let shouldFix = rect.width > 100 || rect.height > 100;
        if (!shouldFix) {
          const prevMax = img.style.getPropertyValue("max-width");
          const prevMaxPrio = img.style.getPropertyPriority("max-width");
          img.style.setProperty("max-width", "none", "important");
          shouldFix = img.getBoundingClientRect().width > rect.width + 1;
          if (prevMax) img.style.setProperty("max-width", prevMax, prevMaxPrio);
          else img.style.removeProperty("max-width");
        }
        if (!shouldFix) continue;
        img.dataset.boltyOrigHeight = img.style.getPropertyValue("height");
        img.dataset.boltyOrigHeightPrio = img.style.getPropertyPriority("height");
        img.dataset.boltyOrigMinHeight = img.style.getPropertyValue("min-height");
        img.dataset.boltyOrigMinHeightPrio = img.style.getPropertyPriority("min-height");
        img.style.setProperty("height", "auto", "important");
        img.style.setProperty("min-height", "0", "important");
      }
      const s = scaled ? available / natural : 1;
      if (scaled) {
        set("transform-origin", "0 0");
        set("transform", `scale(${s})`);
      }
      // Leaves out the body's own margin, which the sender's first element can also push down.
      const top = Math.max(0, b.getBoundingClientRect().top + window.scrollY);
      return [window.innerWidth, Math.ceil(top + b.scrollHeight * s)];
    })()
    """

    fileprivate func measure() {
        // Attaching briefly sizes the view to zero width, which wraps text into a tall column.
        guard webView.frame.width >= 100 else { return }
        webView.evaluateJavaScript(Self.fitAndMeasure) { [weak self] value, _ in
            guard let pair = value as? [NSNumber], pair.count == 2 else { return }
            MainActor.assumeIsolated {
                guard let self else { return }
                // WebKit applies frame changes asynchronously; a reading from the old width is stale.
                if abs(CGFloat(pair[0].doubleValue) - self.webView.frame.width) > 1 {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.measure() }
                    return
                }
                // Its text may have moved.
                if self.search != nil { self.webView.evaluateJavaScript("window.__boltyFind?.paint()", in: nil, in: .defaultClient) }
                let h = CGFloat(pair[1].doubleValue)
                guard h > 0, abs(self.height - h) > 1 else { return }
                self.height = h
            }
        }
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        if action.shouldPerformDownload {
            decisionHandler(.download)
            return
        }
        if action.navigationType == .linkActivated, let url = action.request.url {
            if url.scheme?.lowercased() == "mailto", let onMailto {
                onMailto(url.absoluteString)
            } else {
                let configuration = NSWorkspace.OpenConfiguration()
                configuration.activates = !Self.opensBehind(action)
                NSWorkspace.shared.open(url, configuration: configuration)
            }
            decisionHandler(.cancel)
            return
        }
        // Only the document itself may load here; nothing in it can navigate the view away.
        decisionHandler(action.request.url?.scheme == "about" ? .allow : .cancel)
    }

    /// Middle-click and ⌘-click leave Bolty in front (extension: `opensBehind`).
    private static func opensBehind(_ action: WKNavigationAction) -> Bool {
        (action.buttonNumber > 1 || action.modifierFlags.contains(.command)) && !action.modifierFlags.contains(.shift)
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        track(download)
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        track(download)
    }

    private func track(_ download: WKDownload) {
        activeDownloads[ObjectIdentifier(download)] = download
        download.delegate = self
    }

    func download(
        _ download: WKDownload,
        decideDestinationUsing response: URLResponse,
        suggestedFilename: String,
        completionHandler: @escaping @MainActor @Sendable (URL?) -> Void
    ) {
        let name = Downloads.imageFilename(preferred: suggestedFilename, alt: nil, mimeType: response.mimeType)
        let mime = response.mimeType
        let window = webView.window
        Task { @MainActor [weak self] in
            guard let target = await Downloads.chooseSaveURL(named: name, mimeType: mime, fallback: "download", in: window) else {
                self?.activeDownloads[ObjectIdentifier(download)] = nil
                completionHandler(nil)
                return
            }
            // WKDownload requires the destination not to exist yet; NSSavePanel already confirmed replacement.
            try? FileManager.default.removeItem(at: target)
            self?.downloadTargets[ObjectIdentifier(download)] = target
            completionHandler(target)
        }
    }

    func downloadDidFinish(_ download: WKDownload) {
        let id = ObjectIdentifier(download)
        activeDownloads[id] = nil
        downloadTargets[id] = nil
    }

    func download(_ download: WKDownload, didFailWithError error: any Error, resumeData: Data?) {
        let id = ObjectIdentifier(download)
        activeDownloads[id] = nil
        downloadTargets[id] = nil
        onDownloadError?("Couldn’t save file: \(AppModel.userFacing(error.localizedDescription))")
    }

    private func attachment(forCid raw: String) -> Attachment? {
        let stripped = raw.lowercased().hasPrefix("cid:") ? String(raw.dropFirst(4)) : raw
        let cid = stripped.removingPercentEncoding ?? stripped
        return attachments.first(where: { $0.contentId == cid })
            ?? attachments.first(where: { $0.contentId?.caseInsensitiveCompare(cid) == .orderedSame })
    }

    private func downloadContextImage(at point: NSPoint) {
        let js = """
        (() => {
          if (window.__boltyContextImage && window.__boltyContextImage.src) return window.__boltyContextImage;
          const img = document.elementsFromPoint(\(point.x), \(point.y)).find((el) => el.tagName === "IMG");
          return img ? { src: img.currentSrc || img.getAttribute("src") || "", alt: img.getAttribute("alt") || "" } : null;
        })()
        """
        webView.evaluateJavaScript(js, in: nil, in: .defaultClient) { [weak self] result in
            MainActor.assumeIsolated {
                guard let self,
                      case .success(let value) = result,
                      let info = value as? [String: Any],
                      let src = info["src"] as? String,
                      !src.isEmpty
                else { return }
                let alt = info["alt"] as? String ?? ""
                Task { await self.saveImage(src: src, alt: alt) }
            }
        }
    }

    private func saveImage(src: String, alt: String) async {
        do {
            let data: Data
            let filename: String
            let mimeType: String?
            let lower = src.lowercased()
            if lower.hasPrefix("cid:") {
                guard let attachment = attachment(forCid: src) else { throw URLError(.fileDoesNotExist) }
                data = try await loadAttachment(attachment)
                mimeType = attachment.mimeType
                filename = Downloads.imageFilename(preferred: attachment.filename, alt: alt, mimeType: mimeType)
            } else if lower.hasPrefix("data:") {
                guard let url = URL(string: src) else { throw URLError(.badURL) }
                data = try Data(contentsOf: url)
                mimeType = Self.dataURLMimeType(src)
                filename = Downloads.imageFilename(preferred: nil, alt: alt, mimeType: mimeType)
            } else if lower.hasPrefix("https://") || lower.hasPrefix("http://") {
                guard let url = URL(string: src) else { throw URLError(.badURL) }
                let (fetched, response) = try await URLSession.shared.data(from: url)
                if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                    throw URLError(.badServerResponse)
                }
                data = fetched
                mimeType = response.mimeType
                filename = Downloads.imageFilename(preferred: response.suggestedFilename, alt: alt, mimeType: mimeType)
            } else {
                throw URLError(.unsupportedURL)
            }
            guard let destination = await Downloads.chooseSaveURL(
                named: filename, mimeType: mimeType, fallback: "image", in: webView.window
            ) else { return }
            try await Task.detached { try data.write(to: destination, options: .atomic) }.value
        } catch {
            onDownloadError?("Couldn’t save image: \(AppModel.userFacing(error.localizedDescription))")
        }
    }

    private static func dataURLMimeType(_ src: String) -> String? {
        guard let comma = src.firstIndex(of: ",") else { return nil }
        let start = src.index(src.startIndex, offsetBy: 5)
        guard start <= comma else { return nil }
        let mime = src[start..<comma].split(separator: ";", maxSplits: 1).first.map(String.init)?
            .trimmingCharacters(in: .whitespaces)
        return (mime?.isEmpty == false) ? mime : nil
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let raw = task.request.url?.absoluteString ?? ""
        guard let attachment = attachment(forCid: raw) else {
            task.didFailWithError(URLError(.fileDoesNotExist))
            return
        }
        let id = ObjectIdentifier(task)
        let load = loadAttachment
        tasks[id] = Task { [weak self] in
            defer { self?.tasks[id] = nil }
            do {
                let data = try await load(attachment)
                guard !Task.isCancelled, let url = task.request.url else { return }
                task.didReceive(URLResponse(url: url, mimeType: attachment.mimeType, expectedContentLength: data.count, textEncodingName: nil))
                task.didReceive(data)
                task.didFinish()
            } catch {
                if !Task.isCancelled { task.didFailWithError(error) }
            }
        }
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        tasks.removeValue(forKey: ObjectIdentifier(task))?.cancel()
    }
}

/// The content controller retains its handlers, so a weak hop avoids a body ↔ web view cycle.
@MainActor
private final class ResizeProxy: NSObject, WKScriptMessageHandler {
    weak var target: EmailBody?

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        if message.name == "link" {
            target?.hover(message.body as? String ?? "")
        } else if message.name == "ready" {
            target?.becomeReady()
        } else if let y = message.body as? NSNumber {
            target?.scroll(to: CGFloat(y.doubleValue))
        } else {
            target?.measure()
        }
    }
}

/// The configuration retains its scheme handlers, so a weak hop avoids a body ↔ web view cycle.
@MainActor
private final class SchemeProxy: NSObject, WKURLSchemeHandler {
    weak var target: EmailBody?

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let target else { return task.didFailWithError(URLError(.cancelled)) }
        target.webView(webView, start: task)
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        target?.webView(webView, stop: task)
    }
}

/// Saves email attachments and images via the native macOS save dialog, and holds the copies Quick Look shows.
enum Downloads {
    private static let previews = URL.temporaryDirectory.appending(path: "Attachments", directoryHint: .isDirectory)

    /// Each file gets its own folder, so two with the same name keep it.
    static func writePreview(_ data: Data, named filename: String) throws -> URL {
        let folder = previews.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appending(path: safeName(filename), directoryHint: .notDirectory)
        try data.write(to: url)
        return url
    }

    /// Previewed files stay until the next launch, as another app may have opened one from Quick Look.
    static func clearPreviews() {
        try? FileManager.default.removeItem(at: previews)
    }

    /// Sender-controlled, so reduced to a bare file name.
    static func safeName(_ filename: String, fallback: String = "attachment") -> String {
        let name = (filename as NSString).lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: ":", with: "-")
        return ["", ".", ".."].contains(name) ? fallback : name
    }

    /// Picks a usable image filename from a server/attachment name, alt text, and MIME type.
    static func imageFilename(preferred: String?, alt: String?, mimeType: String?) -> String {
        let rawPreferred = preferred?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let candidate: String
        if !rawPreferred.isEmpty, rawPreferred.caseInsensitiveCompare("Unknown") != .orderedSame {
            candidate = safeName(rawPreferred, fallback: "image")
        } else if let alt, !alt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let trimmed = String(alt.trimmingCharacters(in: .whitespacesAndNewlines).prefix(80))
            candidate = safeName(trimmed, fallback: "image")
        } else {
            candidate = "image"
        }
        let ext = (candidate as NSString).pathExtension
        if let mimeType, let expectedType = UTType(mimeType: mimeType), let preferredExt = expectedType.preferredFilenameExtension {
            let extMatches = !ext.isEmpty && (UTType(filenameExtension: ext)?.conforms(to: expectedType) == true)
            if ext.isEmpty || (expectedType.conforms(to: .image) && !extMatches) {
                return "\(candidate).\(preferredExt)"
            }
        }
        return candidate
    }

    /// Presents `NSSavePanel` defaulting to ~/Downloads so the user can choose where to save.
    @MainActor
    static func chooseSaveURL(named filename: String, mimeType: String?, fallback: String = "attachment", in window: NSWindow?) async -> URL? {
        let name = safeName(filename, fallback: fallback)
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.canCreateDirectories = true
        panel.allowsOtherFileTypes = true
        panel.isExtensionHidden = false
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        if let mimeType, let type = UTType(mimeType: mimeType), type != .data, type != .item {
            panel.allowedContentTypes = [type]
        } else {
            let ext = (name as NSString).pathExtension
            if !ext.isEmpty, let type = UTType(filenameExtension: ext), type != .data, type != .item {
                panel.allowedContentTypes = [type]
            }
        }
        let response: NSApplication.ModalResponse
        if let window {
            response = await panel.beginSheetModal(for: window)
        } else {
            response = await panel.begin()
        }
        return response == .OK ? panel.url : nil
    }
}
