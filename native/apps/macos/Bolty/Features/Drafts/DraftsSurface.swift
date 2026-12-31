import BoltyCore
import SwiftUI

/// Drafts are records, not threads, so they get their own list (BoltyApp.svelte).
struct DraftsSurface: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        let drafts = app.drafts.filter { $0.status != .sent }
        if drafts.isEmpty {
            let copy = EmptyStateCopy.text(view: .drafts, search: nil)
            EmptyStateView(title: copy.title, message: copy.body)
        } else {
            // The same rows as the inbox's drafts.
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(drafts, id: \.id) { draft in
                        Button { app.openDraft(draft) } label: { DraftRow(draft: draft) }
                            .buttonStyle(.clickable)
                    }
                }
                .padding(.top, 4)
                .padding(.bottom, 24)
            }
        }
    }
}
