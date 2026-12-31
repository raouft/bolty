import BoltyCore
import SwiftUI

/// workspace/empty-state.ts: what an empty list says; search explains itself before the view does.
enum EmptyStateCopy {
    static func text(view: ViewId, search: String?) -> (title: String, body: String) {
        let query = search?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !query.isEmpty {
            return ("No results for “\(query)”", "Try different words or check the spelling.")
        }
        switch view {
        case .inbox: return ("You’re all caught up", "New mail will show up here.")
        case .starred: return ("No starred mail", "Star a conversation to keep it here.")
        case .snoozed: return ("Nothing snoozed", "Snoozed conversations wait here until they’re due.")
        case .sent: return ("Nothing sent yet", "Mail you send shows up here.")
        case .drafts: return ("No drafts", "Unsent messages are saved here.")
        case .all: return ("No mail yet", "Everything in your account shows up here.")
        case .spam: return ("No spam", "Nothing has been caught by the spam filter.")
        case .trash: return ("Trash is empty", "Deleted conversations stay here for 30 days.")
        }
    }
}

struct EmptyStateView: View {
    @Environment(\.palette) private var p
    let title: String
    let message: String
    var action: (label: String, run: () -> Void)?

    var body: some View {
        VStack(spacing: 0) {
            BoltySymbol(height: 20).opacity(0.25)
            Text(title).font(BoltyFont.sans(17, .semibold)).tracking(-0.2).foregroundStyle(p.ink).padding(.top, 20)
            Text(message).font(BoltyFont.sans(13.5)).foregroundStyle(p.ink3).lineSpacing(3).padding(.top, 6)
            if let action {
                Button(action: action.run) {
                    Text(action.label)
                        .font(BoltyFont.sans(12.5, .medium))
                        .foregroundStyle(p.ink2)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .overlay(Capsule().strokeBorder(p.line2))
                }
                .buttonStyle(.clickable)
                .padding(.top, 20)
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: 320)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(40)
        .padding(.bottom, 80)
    }
}
