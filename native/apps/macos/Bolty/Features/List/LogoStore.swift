import AppKit
import BoltyCore
import Observation

/// Brand logos keyed by sender domain. Rows render initials until a logo arrives.
/// Each domain is observed on its own, so a logo arriving redraws only its senders' rows.
@MainActor
final class LogoStore {
    @MainActor @Observable final class Entry {
        var image: CGImage?
    }

    private var entries: [String: Entry] = [:]
    private var domains: [String: (email: String, domain: String?)] = [:]
    weak var core: BoltyCore?

    func image(for sender: String) -> CGImage? {
        let parsed = domains[sender] ?? {
            let email = recipientParts(recipient: sender).email
            let entry = (email: email, domain: Self.domain(email))
            domains[sender] = entry
            return entry
        }()
        guard let domain = parsed.domain else { return nil }
        if let entry = entries[domain] { return entry.image }
        guard let core else { return nil }
        let entry = Entry()
        entries[domain] = entry
        Task {
            guard let svg = await core.senderLogo(email: parsed.email),
                  let image = NSImage(data: svg).flatMap(Self.rasterized)
            else { return }
            entry.image = image
        }
        // Read so the row observes the logo it is waiting for.
        return entry.image
    }

    /// SVG reps re-render their vectors on every draw, which stalls scrolling as rows come into view.
    private static func rasterized(_ svg: NSImage) -> CGImage? {
        let pixels = 96
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ), let context = NSGraphicsContext(bitmapImageRep: rep) else { return nil }
        // Fill the square like `scaledToFill` would, slightly over so a round logo's own edge falls outside
        // the avatar's circle instead of leaving a light rim inside it.
        let size = svg.size.width > 0 && svg.size.height > 0 ? svg.size : CGSize(width: 1, height: 1)
        let scale = CGFloat(pixels) * 1.06 / min(size.width, size.height)
        let drawn = CGSize(width: size.width * scale, height: size.height * scale)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        context.imageInterpolation = .high
        // BIMI logos are often transparent and dark; a white disc keeps them legible.
        NSColor.white.setFill()
        NSRect(x: 0, y: 0, width: pixels, height: pixels).fill()
        svg.draw(in: CGRect(x: (CGFloat(pixels) - drawn.width) / 2, y: (CGFloat(pixels) - drawn.height) / 2, width: drawn.width, height: drawn.height))
        NSGraphicsContext.restoreGraphicsState()
        return rep.cgImage
    }

    private static func domain(_ email: String) -> String? {
        guard let at = email.lastIndex(of: "@") else { return nil }
        let domain = email[email.index(after: at)...].lowercased()
        return domain.isEmpty ? nil : domain
    }
}
