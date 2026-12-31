import AppKit
import BoltyCore
import SwiftUI
import WebKit

/// Hosts a cached `EmailBody`'s web view; the view outlives this wrapper so reopening a
/// thread shows already laid-out content.
struct EmailBodyView: NSViewRepresentable {
    let body: EmailBody
    var onDownloadError: ((String) -> Void)?
    var onMailto: ((String) -> Void)?
    var onHoverLink: ((String?) -> Void)?

    func makeNSView(context: Context) -> NSView {
        body.onDownloadError = onDownloadError
        body.onMailto = onMailto
        body.onHoverLink = onHoverLink
        let container = NSView()
        attach(to: container)
        return container
    }

    func updateNSView(_ container: NSView, context: Context) {
        body.onDownloadError = onDownloadError
        body.onMailto = onMailto
        body.onHoverLink = onHoverLink
        if body.webView.superview !== container { attach(to: container) }
    }

    private func attach(to container: NSView) {
        container.subviews.forEach { $0.removeFromSuperview() }
        let web = body.webView
        web.removeFromSuperview()
        web.frame = container.bounds
        web.autoresizingMask = [.width, .height]
        container.addSubview(web)
    }
}

/// Serves bundled fonts to email documents (`bolty-asset://fonts/<file>`).
@MainActor
final class AssetSchemeHandler: NSObject, WKURLSchemeHandler {
    static let shared = AssetSchemeHandler()

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url, url.host() == "fonts",
              let file = Bundle.main.url(forResource: url.deletingPathExtension().lastPathComponent, withExtension: url.pathExtension),
              let data = try? Data(contentsOf: file)
        else {
            task.didFailWithError(URLError(.fileDoesNotExist))
            return
        }
        let mime = url.pathExtension == "ttf" ? "font/ttf" : "font/otf"
        task.didReceive(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: [
            "Content-Type": mime, "Access-Control-Allow-Origin": "*",
        ])!)
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}
}

/// Lets scroll gestures reach the enclosing reader scroll view and wires the native
/// "Download Image" context menu item (which WKWebView leaves unhandled by default).
final class PassthroughWebView: WKWebView {
    var onWidthChange: (() -> Void)?
    var onDownloadImage: ((NSPoint) -> Void)?
    /// The email moved under a still pointer, or is no longer on screen.
    var onLinkLost: (() -> Void)?
    private var contextMenuPoint: NSPoint = .zero

    override func setFrameSize(_ newSize: NSSize) {
        let widthChanged = abs(newSize.width - frame.width) > 0.5
        super.setFrameSize(newSize)
        if widthChanged { onWidthChange?() }
    }

    override func scrollWheel(with event: NSEvent) {
        onLinkLost?()
        nextResponder?.scrollWheel(with: event)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { onLinkLost?() }
    }

    override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        super.willOpenMenu(menu, with: event)
        let point = convert(event.locationInWindow, from: nil)
        contextMenuPoint = NSPoint(x: point.x, y: isFlipped ? point.y : bounds.height - point.y)
        for item in menu.items where item.identifier?.rawValue == "WKMenuItemIdentifierDownloadImage" {
            item.target = self
            item.action = #selector(downloadContextImage(_:))
        }
    }

    override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        if item.action == #selector(downloadContextImage(_:)) { return true }
        return super.validateUserInterfaceItem(item)
    }

    @objc private func downloadContextImage(_ sender: NSMenuItem) {
        onDownloadImage?(contextMenuPoint)
    }
}
