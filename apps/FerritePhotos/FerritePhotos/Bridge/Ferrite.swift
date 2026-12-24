import Foundation
import FerriteFFI

/// Erreur renvoyée par le cœur Rust. `kind` pilote l'écran à afficher :
/// `unknown_server`, `fingerprint_mismatch`, `denied`, `disconnected`, `other`.
struct FerriteError: Error, LocalizedError, Decodable, Equatable {
    var kind: String
    var message: String
    var fingerprint: String?
    var short: String?
    var expected: String?
    var got: String?
    var public_key: String?

    var errorDescription: String? { message }
    var isDisconnected: Bool { kind == "disconnected" }
}

struct Session: Decodable, Equatable {
    let handle: UInt64
    let user: String
    let host: String
    let fingerprint: String
    let short: String
    let shares: [ShareInfo]
    /// Lien réutilisable (empreinte épinglée, sans jeton d'invitation).
    let link: String
}

private struct Envelope<T: Decodable>: Decodable {
    let ok: Bool
    let value: T?
    let error: FerriteError?
}

private struct InitResult: Decodable { let public_key: String }
private struct Empty: Decodable {}

/// Accès au client Rust (TLS 1.3 épinglé, clé d'appareil Ed25519, BLAKE3).
/// Les fonctions C sont bloquantes : on les exécute hors du thread principal.
enum Ferrite {
    private static func decode<T: Decodable>(_ type: T.Type, _ ptr: UnsafeMutablePointer<CChar>?) throws -> T {
        guard let ptr else { throw FerriteError(kind: "other", message: "Réponse vide du cœur Ferrite") }
        defer { ferrite_string_free(ptr) }
        let data = Data(bytes: ptr, count: strlen(ptr))
        let env = try JSONDecoder().decode(Envelope<T>.self, from: data)
        if env.ok, let value = env.value { return value }
        throw env.error ?? FerriteError(kind: "other", message: "Erreur inconnue")
    }

    private static func run<T: Decodable>(
        _ type: T.Type,
        _ body: @escaping @Sendable () -> UnsafeMutablePointer<CChar>?
    ) async throws -> T {
        try await Task.detached(priority: .userInitiated) {
            try decode(T.self, body())
        }.value
    }

    /// Prépare le dossier de données et renvoie la clé publique de l'appareil.
    static func initialize(configDir: URL, deviceName: String) throws -> String {
        let r = try decode(InitResult.self, ferrite_init(configDir.path, deviceName))
        return r.public_key
    }

    static func connect(link: String, trustedFingerprint: String? = nil) async throws -> Session {
        let fp = trustedFingerprint ?? ""
        return try await run(Session.self) { ferrite_connect(link, fp) }
    }

    static func media(_ handle: UInt64, share: String, path: String = "") async throws -> [MediaItem] {
        try await run([MediaItem].self) { ferrite_media(handle, share, path) }
    }

    static func thumbnail(_ handle: UInt64, share: String, path: String, maxPixels: Int, to dest: URL) async throws {
        let max = UInt32(maxPixels)
        let destPath = dest.path
        _ = try await run(Empty.self) { ferrite_thumbnail(handle, share, path, max, destPath) }
    }

    static func download(_ handle: UInt64, share: String, path: String, to dest: URL) async throws {
        let destPath = dest.path
        _ = try await run(Empty.self) { ferrite_download(handle, share, path, destPath) }
    }

    static func disconnect(_ handle: UInt64) {
        ferrite_disconnect(handle)
    }
}
