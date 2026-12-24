import Foundation
import os
import FerriteFFI

/// Erreur renvoyée par le cœur Rust. `kind` pilote l'écran à afficher :
/// `unknown_server`, `fingerprint_mismatch`, `denied`, `disconnected`, `cancelled`, `other`.
struct FerriteError: Error, LocalizedError, Decodable, Equatable, Identifiable {
    var kind: String
    var message: String
    var fingerprint: String?
    var short: String?
    /// `fingerprint_mismatch` : empreinte épinglée et empreinte reçue (formes courtes).
    var expected: String?
    var got: String?
    /// `fingerprint_mismatch` : empreinte reçue complète, à repasser en `trustedFingerprint`
    /// UNIQUEMENT après confirmation explicite de l'utilisateur (serveur réinstallé).
    var got_fingerprint: String?
    var public_key: String?
    /// `disconnected` : session sur laquelle l'erreur s'est produite (renseignée côté
    /// Swift). Une demande regroupée a pu partir avec une session déjà remplacée :
    /// on ne reconnecte alors pas la nouvelle.
    var failedHandle: UInt64?

    var id: String { "\(kind)|\(message)|\(got ?? "")" }
    var errorDescription: String? { message }
    var isDisconnected: Bool { kind == "disconnected" }
    var isCancelled: Bool { kind == "cancelled" }
    /// Erreurs qui interdisent de continuer, même sur le cache : écran dédié.
    var isSevere: Bool { kind == "fingerprint_mismatch" || kind == "denied" }

    static let notConnected = FerriteError(kind: "disconnected", message: "Non connecté")

    /// `error`, marquée avec la session utilisée si c'est une perte de connexion.
    static func tagging(_ error: Error, handle: UInt64) -> Error {
        guard var e = error as? FerriteError, e.isDisconnected else { return error }
        e.failedHandle = handle
        return e
    }

    /// Message à montrer pour `error`, ou nil si l'opération a simplement été annulée.
    static func userMessage(for error: Error) -> String? {
        if error is CancellationError { return nil }
        if let e = error as? FerriteError { return e.isCancelled ? nil : e.message }
        return error.localizedDescription
    }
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
///
/// Les fonctions C sont bloquantes (jusqu'à 25 s pour une connexion, des minutes
/// pour un original) : elles tournent sur une file GCD dédiée, jamais sur le pool
/// coopératif de Swift, qui n'a qu'un thread par cœur et se figerait.
enum Ferrite {
    private static let queue = DispatchQueue(label: "fr.ferrite.photos.ffi", qos: .userInitiated, attributes: .concurrent)
    private static let lastToken = OSAllocatedUnfairLock(initialState: UInt64(0))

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
        _ body: @escaping @Sendable () throws -> UnsafeMutablePointer<CChar>?
    ) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            queue.async {
                continuation.resume(with: Result { try decode(T.self, body()) })
            }
        }
    }

    /// Prépare le dossier de données et renvoie la clé publique de l'appareil.
    static func initialize(configDir: URL, deviceName: String) async throws -> String {
        let dir = configDir.path
        return try await run(InitResult.self) { ferrite_init(dir, deviceName) }.public_key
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

    /// Télécharge l'original. Annuler la tâche appelante interrompt le transfert
    /// (`ferrite_cancel`) : erreur `cancelled`, fichier partiel gardé pour reprendre.
    static func download(_ handle: UInt64, share: String, path: String, to dest: URL) async throws {
        let destPath = dest.path
        let token = lastToken.withLock { value -> UInt64 in value += 1; return value }
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        try await withTaskCancellationHandler {
            _ = try await run(Empty.self) {
                // Annulé avant d'avoir démarré (file encombrée) : inutile de commencer.
                if cancelled.withLock({ $0 }) { throw FerriteError(kind: "cancelled", message: "Téléchargement annulé") }
                return ferrite_download(handle, share, path, destPath, token)
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
            ferrite_cancel(token)
            // Le cœur Rust n'enregistre le jeton qu'au démarrage du transfert : si
            // l'annulation tombe juste avant, on la renouvelle (sans effet sinon).
            queue.asyncAfter(deadline: .now() + 0.5) { ferrite_cancel(token) }
        }
    }

    /// Ferme une session encore vivante (sans effet si le cœur l'a déjà retirée).
    static func disconnect(_ handle: UInt64) {
        queue.async { ferrite_disconnect(handle) }
    }
}
