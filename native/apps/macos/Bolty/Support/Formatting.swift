import BoltyCore
import Foundation

struct ThreadKey: Hashable, Sendable {
    let accountId: String
    let threadId: String
}

extension ThreadSummary {
    var key: ThreadKey { ThreadKey(accountId: accountId, threadId: id) }
    var date: Date { Date(ms: lastMessageAt) }
    var senderRaw: String { participants.first ?? "" }
    var senderName: String {
        let name = sender.fullName
        return name.isEmpty ? "Unknown" : name
    }
    /// `participants[0]`, case-folded: what "select same sender" compares.
    var senderKey: String { senderRaw.trimmingCharacters(in: .whitespaces).lowercased() }
}

extension Date {
    init(ms: Int64) { self.init(timeIntervalSince1970: TimeInterval(ms) / 1000) }
    var ms: Int64 { Int64(timeIntervalSince1970 * 1000) }
}

enum Sender {
    static func displayName(_ raw: String) -> String {
        let parts = recipientParts(recipient: raw)
        return parts.fullName.isEmpty ? parts.email : parts.fullName
    }
}

// MARK: - Day groups

struct ThreadGroup: Identifiable {
    let id: String
    let label: String
    /// Rows carry their thread so a render never indexes into a list that has since changed.
    var rows: [GroupRow]
}

struct GroupRow: Identifiable {
    let index: Int
    let thread: ThreadSummary
    var id: ThreadKey { thread.key }
}

enum DayGrouping {
    /// Today → Yesterday → Last 7 Days → Earlier This Month → by month.
    static func group(_ threads: [ThreadSummary], now: Date = .now) -> [ThreadGroup] {
        let cal = Calendar.current
        let today = cal.startOfDay(for: now)
        var groups: [ThreadGroup] = []
        for (index, thread) in threads.enumerated() {
            let day = cal.startOfDay(for: thread.date)
            let distance = cal.dateComponents([.day], from: day, to: today).day ?? 0
            let (key, label): (String, String)
            if distance <= 0 {
                (key, label) = ("today", "Today")
            } else if distance == 1 {
                (key, label) = ("yesterday", "Yesterday")
            } else if distance <= 6 {
                (key, label) = ("last-7-days", "Last 7 Days")
            } else if cal.isDate(day, equalTo: now, toGranularity: .month) {
                (key, label) = ("earlier-this-month", "Earlier This Month")
            } else {
                let comps = cal.dateComponents([.year, .month], from: day)
                key = "month:\(comps.year ?? 0)-\(comps.month ?? 0)"
                label = cal.isDate(day, equalTo: now, toGranularity: .year)
                    ? day.formatted(.dateTime.month(.wide))
                    : day.formatted(.dateTime.month(.wide).year())
            }
            if groups.last?.id == key {
                groups[groups.count - 1].rows.append(GroupRow(index: index, thread: thread))
            } else {
                groups.append(ThreadGroup(id: key, label: label, rows: [GroupRow(index: index, thread: thread)]))
            }
        }
        return groups
    }
}

enum DateText {
    static func list(_ date: Date) -> String {
        Calendar.current.isDateInToday(date)
            ? date.formatted(date: .omitted, time: .shortened)
            : date.formatted(.dateTime.month(.abbreviated).day())
    }

    /// Names the year only when it isn't this one (views.ts `formatDateTime`).
    static func dateTime(_ date: Date) -> String {
        let style = Date.FormatStyle.dateTime.month(.abbreviated).day().hour().minute()
        return date.formatted(Calendar.current.isDate(date, equalTo: .now, toGranularity: .year) ? style : style.year())
    }

    /// When a message arrived or was sent (views.ts `formatMessageTime`).
    static func message(_ message: Message) -> String {
        message.isSending ? "Sending…" : dateTime(Date(ms: message.receivedAt))
    }

    /// "Viewed 2 times", then each view on its own line, newest first (views.ts `formatViews`).
    /// `limit` keeps a tooltip on screen.
    static func views(_ views: MessageViews, limit: Int = .max) -> String {
        let times = views.times
        guard let latest = times.first else { return "Not viewed yet" }
        if times.count == 1 { return "Viewed \(dateTime(Date(ms: latest)))" }
        var lines = ["Viewed \(times.count) times"] + times.prefix(limit).map { dateTime(Date(ms: $0)) }
        if times.count > limit { lines.append("\(times.count - limit) earlier") }
        return lines.joined(separator: "\n")
    }

    /// "Monday, October 12, 2026 at 1:41 PM EDT", for a message's full header (views.ts `formatFullDateTime`).
    static func full(_ date: Date) -> String {
        date.formatted(.dateTime.weekday(.wide).month(.wide).day().year().hour().minute().timeZone())
    }

    /// A weekday is enough within the week; further out it needs the date.
    static func wake(_ date: Date) -> String {
        if Calendar.current.isDateInToday(date) { return date.formatted(date: .omitted, time: .shortened) }
        if date.timeIntervalSinceNow < 6 * 86_400 { return date.formatted(.dateTime.weekday(.abbreviated).hour().minute()) }
        return date.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute())
    }

    static func size(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }
}

extension Message {
    /// A reply on its way out: the core shows it in its thread before Gmail has it.
    var isSending: Bool { labelIds.contains("SENDING") }
}
