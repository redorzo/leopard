import Foundation
import CryptoKit

/// Miniatures : mémoire → disque → serveur. Le serveur ne génère chaque
/// miniature qu'une fois, l'appareil ne la télécharge qu'une fois : le fil reste
/// fluide en 4G et consultable hors ligne.
///
/// Les demandes identiques sont regroupées. Une case qui sort de l'écran renonce
/// à sa demande, et la demande est annulée quand plus personne ne l'attend. Les
/// créneaux réseau sont servis du plus récent au plus ancien : après un défilement
/// rapide, les cases visibles passent avant celles qui ont déjà défilé.
actor ImageStore {
    private enum Group { case thumbnail, original }

    private let memory = NSCache<NSString, PlatformImage>()
    private let thumbnails = Inflight<PlatformImage>()
    /// Originaux en cours : une lecture puis un « Partager » du même fichier
    /// partagent le même téléchargement, donc le même fichier partiel.
    private let originalsInflight = Inflight<URL>()
    /// Miniatures que le serveur n'a pas su produire (vidéo illisible, pas de
    /// ffmpeg…) : on ne les redemande pas à chaque apparition de la case.
    private var failures: [String: FerriteError] = [:]

    private let maxConcurrent = 8
    private var running = 0
    private var slotWaiters: [(id: Int, continuation: CheckedContinuation<Void, Error>)] = []
    private var lastSlotID = 0

    let thumbsDir: URL
    let originalsDir: URL

    init() {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
        thumbsDir = caches.appendingPathComponent("FerriteThumbs", isDirectory: true)
        originalsDir = caches.appendingPathComponent("FerriteOriginals", isDirectory: true)
        try? FileManager.default.createDirectory(at: thumbsDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: originalsDir, withIntermediateDirectories: true)
        memory.totalCostLimit = 200 * 1024 * 1024
    }

    private static func hash(_ s: String) -> String {
        SHA256.hash(data: Data(s.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    // MARK: Créneaux réseau (LIFO, attente annulable)

    private func acquireSlot() async throws {
        try Task.checkCancellation()
        if running < maxConcurrent { running += 1; return }
        lastSlotID += 1
        let id = lastSlotID
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
                if Task.isCancelled { c.resume(throwing: CancellationError()) } else { slotWaiters.append((id, c)) }
            }
        } onCancel: {
            Task { await self.dropSlotWaiter(id) }
        }
    }

    private func dropSlotWaiter(_ id: Int) {
        guard let i = slotWaiters.firstIndex(where: { $0.id == id }) else { return }
        slotWaiters.remove(at: i).continuation.resume(throwing: CancellationError())
    }

    /// Le créneau libéré passe directement à la demande la plus récente.
    private func releaseSlot() {
        if let next = slotWaiters.popLast() { next.continuation.resume() } else { running -= 1 }
    }

    // MARK: Attente partagée

    private func wait<Value>(_ group: Group, _ inflight: Inflight<Value>, key: String, entry: Int) async throws -> Value {
        let waiter = inflight.newID()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<Value, Error>) in
                inflight.add(c, key: key, entry: entry, waiter: waiter, cancelled: Task.isCancelled)
            }
        } onCancel: {
            Task { await self.leave(group, key: key, entry: entry, waiter: waiter) }
        }
    }

    private func leave(_ group: Group, key: String, entry: Int, waiter: Int) {
        switch group {
        case .thumbnail: thumbnails.leave(key, entry: entry, waiter: waiter)
        case .original: originalsInflight.leave(key, entry: entry, waiter: waiter)
        }
    }

    // MARK: Miniatures

    /// Miniature de `item`. Erreur `disconnected` si elle n'est pas en cache et
    /// qu'il n'y a pas de session (`handle` nil) ou que la connexion est perdue.
    func image(handle: UInt64?, host: String, share: String, item: MediaItem, size: Int) async throws -> PlatformImage {
        let key = "\(host)/\(share)/\(item.path)#\(size)#\(item.size)#\(item.mtime ?? 0)"
        if let img = memory.object(forKey: key as NSString) { return img }
        if let failure = failures[key] { throw failure }
        let file = thumbsDir.appendingPathComponent(Self.hash(key) + ".jpg")
        let path = item.path
        let entry = thumbnails.join(key) { id, previous in
            Task.detached(priority: .userInitiated) {
                // Une demande abandonnée peut encore écrire ce fichier : on l'attend.
                await previous?.value
                let result: Result<PlatformImage, Error>
                do {
                    result = .success(try await self.loadThumbnail(file: file, handle: handle, share: share, path: path, size: size))
                } catch {
                    result = .failure(error)
                }
                await self.finishThumbnail(key: key, entry: id, result: result, cost: size * size * 4)
            }
        }
        return try await wait(.thumbnail, thumbnails, key: key, entry: entry)
    }

    /// Lecture disque, puis serveur. Hors de l'acteur : le décodage ne bloque pas les autres cases.
    private nonisolated func loadThumbnail(file: URL, handle: UInt64?, share: String, path: String, size: Int) async throws -> PlatformImage {
        if let img = Platform.loadImage(at: file) { return img }
        guard let handle else { throw FerriteError.notConnected }
        try await acquireSlot()
        do {
            try Task.checkCancellation()
            try await Ferrite.thumbnail(handle, share: share, path: path, maxPixels: size, to: file)
        } catch {
            await releaseSlot()
            throw FerriteError.tagging(error, handle: handle)
        }
        await releaseSlot()
        guard let img = Platform.loadImage(at: file) else {
            throw FerriteError(kind: "other", message: "Miniature illisible")
        }
        return img
    }

    private func finishThumbnail(key: String, entry: Int, result: Result<PlatformImage, Error>, cost: Int) {
        switch result {
        case .success(let img):
            memory.setObject(img, forKey: key as NSString, cost: cost)
        case .failure(let error):
            // Une connexion perdue ou une annulation n'est pas un échec de la miniature.
            if let e = error as? FerriteError, !e.isDisconnected, !e.isCancelled { failures[key] = e }
        }
        thumbnails.finish(key, entry: entry, with: result)
    }

    /// Après un rechargement réussi, on redonne leur chance aux miniatures en échec.
    func forgetFailures() {
        failures.removeAll()
    }

    // MARK: Originaux

    private nonisolated func originalLocation(host: String, share: String, item: MediaItem) -> URL {
        originalsDir
            .appendingPathComponent(Self.hash("\(host)/\(share)/\(item.path)#\(item.size)"), isDirectory: true)
            .appendingPathComponent(item.fileName)
    }

    private nonisolated func isComplete(_ url: URL, size: UInt64) -> Bool {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path) else { return false }
        return (attrs[.size] as? NSNumber)?.uint64Value == size
    }

    /// Original déjà téléchargé en entier (utilisable hors ligne), sinon nil.
    nonisolated func cachedOriginal(host: String, share: String, item: MediaItem) -> URL? {
        let dest = originalLocation(host: host, share: share, item: item)
        return isComplete(dest, size: item.size) ? dest : nil
    }

    /// Avancement (0…1) du téléchargement en cours de l'original, d'après son fichier partiel.
    nonisolated func downloadProgress(host: String, share: String, item: MediaItem) -> Double? {
        guard item.size > 0 else { return nil }
        let dest = originalLocation(host: host, share: share, item: item)
        // Nom du fichier partiel du client Rust : « .<nom>.ferrite-part ».
        let part = dest.deletingLastPathComponent().appendingPathComponent(".\(dest.lastPathComponent).ferrite-part")
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: part.path),
              let done = (attrs[.size] as? NSNumber)?.doubleValue else { return nil }
        return min(1, done / Double(item.size))
    }

    /// Original complet (vidéos, partage). Annuler la tâche appelante abandonne la
    /// demande ; le téléchargement s'arrête quand plus personne ne l'attend.
    func original(handle: UInt64, host: String, share: String, item: MediaItem) async throws -> URL {
        let dest = originalLocation(host: host, share: share, item: item)
        if isComplete(dest, size: item.size) { return dest }
        let key = dest.path
        let path = item.path
        let size = item.size
        let entry = originalsInflight.join(key) { id, previous in
            Task.detached(priority: .userInitiated) {
                await previous?.value
                let result: Result<URL, Error>
                do {
                    if !self.isComplete(dest, size: size) {
                        try FileManager.default.createDirectory(at: dest.deletingLastPathComponent(), withIntermediateDirectories: true)
                        try await Ferrite.download(handle, share: share, path: path, to: dest)
                    }
                    result = .success(dest)
                } catch {
                    result = .failure(FerriteError.tagging(error, handle: handle))
                }
                await self.finishOriginal(key: key, entry: id, result: result)
            }
        }
        return try await wait(.original, originalsInflight, key: key, entry: entry)
    }

    private func finishOriginal(key: String, entry: Int, result: Result<URL, Error>) {
        originalsInflight.finish(key, entry: entry, with: result)
    }

    // MARK: Cache

    func clear() async {
        memory.removeAllObjects()
        failures.removeAll()
        let dirs = [thumbsDir, originalsDir]
        await Task.detached(priority: .utility) {
            let fm = FileManager.default
            for dir in dirs {
                try? fm.removeItem(at: dir)
                try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
            }
        }.value
    }

    /// Parcourt le disque hors de l'acteur : les miniatures continuent d'arriver.
    nonisolated func diskUsage() async -> Int64 {
        let dirs = [thumbsDir, originalsDir]
        return await Task.detached(priority: .utility) {
            var total: Int64 = 0
            for dir in dirs {
                let e = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: [.fileSizeKey])
                while let url = e?.nextObject() as? URL {
                    total += Int64((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
                }
            }
            return total
        }.value
    }
}

/// Demandes identiques regroupées : une seule tâche par clé, autant de demandeurs
/// que nécessaire. Un demandeur annulé repart aussitôt ; la tâche est annulée
/// quand plus personne ne l'attend. Utilisé uniquement depuis l'acteur ImageStore.
private final class Inflight<Value> {
    private struct Entry {
        let id: Int
        var task: Task<Void, Never>?
        var waiters: [Int: CheckedContinuation<Value, Error>] = [:]
        var abandoned = false
    }

    private var entries: [String: Entry] = [:]
    private var lastID = 0

    func newID() -> Int {
        lastID += 1
        return lastID
    }

    /// Identifiant de la tâche vivante pour `key`, créée au besoin par
    /// `start(identifiant, tâche abandonnée précédente)`.
    func join(_ key: String, start: (Int, Task<Void, Never>?) -> Task<Void, Never>) -> Int {
        if let e = entries[key], !e.abandoned { return e.id }
        let id = newID()
        var entry = Entry(id: id)
        entry.task = start(id, entries[key]?.task)
        entries[key] = entry
        return id
    }

    func add(_ c: CheckedContinuation<Value, Error>, key: String, entry: Int, waiter: Int, cancelled: Bool) {
        guard !cancelled, entries[key]?.id == entry else {
            c.resume(throwing: CancellationError())
            abandonIfIdle(key, entry: entry)
            return
        }
        entries[key]?.waiters[waiter] = c
    }

    func leave(_ key: String, entry: Int, waiter: Int) {
        guard entries[key]?.id == entry, let c = entries[key]?.waiters.removeValue(forKey: waiter) else { return }
        c.resume(throwing: CancellationError())
        abandonIfIdle(key, entry: entry)
    }

    private func abandonIfIdle(_ key: String, entry: Int) {
        guard var e = entries[key], e.id == entry, e.waiters.isEmpty, !e.abandoned else { return }
        e.abandoned = true
        e.task?.cancel()
        entries[key] = e
    }

    func finish(_ key: String, entry: Int, with result: Result<Value, Error>) {
        guard let e = entries[key], e.id == entry else { return }
        entries[key] = nil
        for c in e.waiters.values { c.resume(with: result) }
    }
}
