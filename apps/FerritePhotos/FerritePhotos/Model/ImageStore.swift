import Foundation
import CryptoKit

/// Miniatures : mémoire → disque → serveur. Le serveur ne génère chaque
/// miniature qu'une fois, l'appareil ne la télécharge qu'une fois : le fil reste
/// fluide en 4G et consultable hors ligne.
actor ImageStore {
    private let memory = NSCache<NSString, PlatformImage>()
    private var inflight: [String: Task<PlatformImage?, Never>] = [:]
    private var running = 0
    private var waiters: [CheckedContinuation<Void, Never>] = []
    private let maxConcurrent = 8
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

    private func acquire() async {
        if running < maxConcurrent { running += 1; return }
        await withCheckedContinuation { waiters.append($0) }
    }

    private func release() {
        if waiters.isEmpty { running -= 1 } else { waiters.removeFirst().resume() }
    }

    func image(handle: UInt64?, host: String, share: String, item: MediaItem, size: Int) async -> PlatformImage? {
        let key = "\(host)/\(share)/\(item.path)#\(size)#\(item.size)#\(item.mtime ?? 0)"
        if let img = memory.object(forKey: key as NSString) { return img }
        if let task = inflight[key] { return await task.value }
        let file = thumbsDir.appendingPathComponent(Self.hash(key) + ".jpg")
        let task = Task<PlatformImage?, Never> {
            if FileManager.default.fileExists(atPath: file.path), let img = Platform.loadImage(at: file) {
                return img
            }
            guard let handle else { return nil }
            await acquire()
            defer { Task { self.release() } }
            do {
                try await Ferrite.thumbnail(handle, share: share, path: item.path, maxPixels: size, to: file)
                return Platform.loadImage(at: file)
            } catch {
                return nil
            }
        }
        inflight[key] = task
        let img = await task.value
        inflight[key] = nil
        if let img { memory.setObject(img, forKey: key as NSString, cost: size * size * 4) }
        return img
    }

    /// Original complet (vidéos, partage, enregistrement dans Photos).
    func original(handle: UInt64, host: String, share: String, item: MediaItem) async throws -> URL {
        let dir = originalsDir.appendingPathComponent(Self.hash("\(host)/\(share)/\(item.path)#\(item.size)"), isDirectory: true)
        let dest = dir.appendingPathComponent(item.fileName)
        if let attrs = try? FileManager.default.attributesOfItem(atPath: dest.path),
           (attrs[.size] as? NSNumber)?.uint64Value == item.size {
            return dest
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try await Ferrite.download(handle, share: share, path: item.path, to: dest)
        return dest
    }

    func clear() {
        memory.removeAllObjects()
        let fm = FileManager.default
        for dir in [thumbsDir, originalsDir] {
            try? fm.removeItem(at: dir)
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        }
    }

    func diskUsage() -> Int64 {
        var total: Int64 = 0
        for dir in [thumbsDir, originalsDir] {
            let e = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: [.fileSizeKey])
            while let url = e?.nextObject() as? URL {
                total += Int64((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
            }
        }
        return total
    }
}
