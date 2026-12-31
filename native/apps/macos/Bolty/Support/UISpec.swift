import BoltyCore
import Foundation

/// Views, key bindings, help and palette entries, defined once in Rust for every UI.
enum UI {
    static let spec = uiSpec()
    fileprivate static let views = Dictionary(uniqueKeysWithValues: spec.views.map { ($0.id, $0) })

    /// The command bound to a key; `key` is the typed character with Shift applied, or a named key.
    static func command(key: String, shift: Bool, command: Bool, option: Bool, after: String?) -> Command? {
        let named = ["Enter", "ArrowDown", "ArrowUp"].contains(key)
        return spec.keys.first {
            $0.key == key && $0.command == command && $0.option == option && $0.after == after && (!named || $0.shift == shift)
        }?.action
    }

    /// Keys that start a sequence, like the `g` of `g i`.
    static let sequenceKeys = Set(spec.keys.compactMap(\.after))

    /// A thread's page in Gmail, signed in to the account it's in.
    static func gmailThreadURL(email: String, threadId: String) -> URL? {
        let account = email.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? email
        return URL(string: spec.gmailThreadUrl
            .replacingOccurrences(of: "{email}", with: account)
            .replacingOccurrences(of: "{thread}", with: threadId))
    }
}

extension ViewId {
    var label: String { UI.views[self]!.label }
    /// Mailbox id understood by the core store.
    var mailbox: String { UI.views[self]!.mailbox }
    var icon: String { UI.views[self]!.icon }

    static var folders: [ViewId] { UI.spec.folders }

    var filter: ThreadFilter {
        ThreadFilter(unread: nil, starred: nil, hasAttachments: nil)
    }
}
