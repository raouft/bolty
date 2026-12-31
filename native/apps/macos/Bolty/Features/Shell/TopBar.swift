import BoltyCore
import SwiftUI

/// TopBar.svelte: folder menu · offline pill, compose, search. Doubles as the window drag region; the
/// traffic lights live in the account rail's top area.
struct TopBar: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 24) {
            HStack(spacing: 28) {
                FolderButton()
            }
            Spacer(minLength: 0)
            HStack(spacing: 12) {
                if app.offline { OfflinePill() }
                ComposeButton()
                SearchButton()
            }
        }
        // Clears the traffic lights, which overhang the 56pt rail.
        .padding(.leading, 40)
        .padding(.trailing, 40)
        .frame(height: 52)
        .background {
            p.bg.gesture(WindowDragGesture()).allowsWindowActivationEvents(true)
        }
        .overlay(alignment: .bottom) { p.line.frame(height: 1) }
        .zIndex(10)
    }
}

private struct OfflinePill: View {
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(p.warn).frame(width: 6, height: 6)
            Text("Offline").font(BoltyFont.mono(11))
        }
        .foregroundStyle(p.ink3)
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .background(p.panel, in: .capsule)
        .overlay(Capsule().strokeBorder(p.line))
    }
}

/// Folder dropdown trigger.
private struct FolderButton: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        let view = app.activeView
        Button { app.openMenu = app.openMenu == .folder ? nil : .folder } label: {
            HStack(spacing: 8) {
                Icon(view.icon, size: 15).foregroundStyle(p.ink2)
                Text(view.label).font(BoltyFont.sans(14, .medium))
                let count = app.count(for: view)
                if count > 0 {
                    Text("\(count)").font(BoltyFont.sans(11, .medium)).monospacedDigit().foregroundStyle(p.ink4)
                }
                Icon("updown", size: 14).foregroundStyle(p.ink4)
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .foregroundStyle(p.ink)
            .background(p.bg3, in: .rect(cornerRadius: 8))
        }
        .buttonStyle(.pressable)
        .dropdown(.folder, edge: .leading, width: 220) { FolderMenu() }
    }
}

/// FolderMenu.svelte: items only; `.dropdown` supplies the panel.
private struct FolderMenu: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        ForEach(ViewId.folders, id: \.self) { view in
            let active = view == app.activeView
            let count = app.count(for: view)
            Button {
                if app.showingList(of: view) { app.openMenu = nil } else { app.selectView(view) }
            } label: {
                HStack(spacing: 10) {
                    Icon(view.icon, size: 15).foregroundStyle(active ? p.ink : p.ink3)
                    Text(view.label)
                        .font(BoltyFont.sans(13, active ? .semibold : .medium))
                        .foregroundStyle(active ? p.ink : p.ink2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if count > 0 {
                        Text("\(count)").font(BoltyFont.sans(11)).monospacedDigit().foregroundStyle(p.ink3)
                    }
                    if active { Icon("check", size: 13).foregroundStyle(p.ink3) }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .contentShape(.rect)
                .hoverBackground(p.bg3, active: active)
            }
            .buttonStyle(.clickable)
        }
    }
}

/// Opens full-window search; the same as pressing /.
private struct SearchButton: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        Button {
            app.openMenu = nil
            app.searchOpen = true
            app.searchFocus += 1
        } label: {
            Icon("search", size: 16)
                .frame(width: 32, height: 32)
                .hoverBackground(p.bg3, radius: 8)
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(p.line))
        }
        .buttonStyle(.pressable)
        .hoverTint(p.ink3, p.ink)
        .tooltip("Search  /")
    }
}

/// New message; the same as pressing c.
private struct ComposeButton: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        Button {
            app.openMenu = nil
            app.compose()
        } label: {
            Icon("compose", size: 16)
                .frame(width: 32, height: 32)
                .hoverBackground(p.bg3, radius: 8)
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(p.line))
        }
        .buttonStyle(.pressable)
        .hoverTint(p.ink3, p.ink)
        .tooltip("New message  C")
    }
}

/// AccountAvatar.svelte: Google photo, falling back to the initial on accent.
struct AccountAvatar: View {
    @Environment(\.palette) private var p
    let label: String
    let url: String?
    let size: CGFloat
    /// The rail's rounded square instead of the round avatar.
    var square = false

    var body: some View {
        let initial = label.trimmingCharacters(in: .whitespaces).first.map { String($0).uppercased() } ?? "?"
        ZStack {
            shape.fill(p.accent)
            Text(initial).font(BoltyFont.sans(size * 0.38, .semibold)).foregroundStyle(.white)
            if let url, let parsed = URL(string: url) {
                AsyncImage(url: parsed) { phase in
                    if let image = phase.image { image.resizable().scaledToFill() }
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
    }

    private var shape: AnyShape { square ? AnyShape(.rect(cornerRadius: 8)) : AnyShape(.circle) }
}
