import AppKit
import BoltyCore
import Foundation
import Security

/// Forwards core events (emitted on core threads) into an AsyncStream consumed on the main actor.
final class EventBridge: CoreListener, @unchecked Sendable {
    let stream: AsyncStream<CoreEvent>
    private let continuation: AsyncStream<CoreEvent>.Continuation

    init() {
        (stream, continuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded)
    }

    func onEvent(event: CoreEvent) {
        continuation.yield(event)
    }
}

final class BrowserOpener: UrlOpener, @unchecked Sendable {
    func openUrl(url: String) -> Bool {
        guard let url = URL(string: url) else { return false }
        DispatchQueue.main.async { NSWorkspace.shared.open(url) }
        return true
    }
}

/// Account sessions in the login keychain, scoped to this app.
final class KeychainStore: SecretStorage, @unchecked Sendable {
    private let service = Bundle.main.bundleIdentifier ?? "app.bolty.mac"

    private func query(_ key: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: key]
    }

    func get(key: String) -> String? {
        var q = query(key)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &item) == errSecSuccess, let data = item as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    func set(key: String, value: String) -> Bool {
        let data = Data(value.utf8)
        let status = SecItemUpdate(
            query(key) as CFDictionary,
            [kSecValueData as String: data, kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly] as CFDictionary
        )
        if status == errSecItemNotFound {
            var q = query(key)
            q[kSecValueData as String] = data
            q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
        }
        return status == errSecSuccess
    }

    func delete(key: String) -> Bool {
        let status = SecItemDelete(query(key) as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}

enum AppConfig {
    static var relayURL: String? {
        info("BoltyRelayURL")
    }

    static var googleClientID: String {
        info("BoltyGoogleClientID") ?? ""
    }

    static var googleClientSecret: String {
        info("BoltyGoogleClientSecret") ?? ""
    }

    private static func info(_ key: String) -> String? {
        (Bundle.main.object(forInfoDictionaryKey: key) as? String).flatMap { $0.isEmpty ? nil : $0 }
    }

    static var dataDirectory: URL {
        URL.applicationSupportDirectory.appending(path: "Bolty", directoryHint: .isDirectory)
    }

    static var secrets: SecretStorage? {
        #if DEBUG
        // Ad-hoc signed dev builds change identity every build, which re-prompts for keychain access.
        nil
        #else
        KeychainStore()
        #endif
    }
}
