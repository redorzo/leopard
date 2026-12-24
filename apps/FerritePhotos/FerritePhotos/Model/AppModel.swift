import Foundation
import SwiftUI
import CoreLocation
import Observation

struct TrustRequest: Identifiable, Equatable {
    let link: String
    let host: String
    let fingerprint: String
    let short: String
    var id: String { fingerprint }
}

enum Presentation: Identifiable, Equatable {
    case viewer(items: [MediaItem], index: Int)
    case story(title: String, items: [MediaItem])
    case album(Album)

    var id: String {
        switch self {
        case .viewer(let items, let i): return "v:\(items.count):\(i)"
        case .story(let t, _): return "s:\(t)"
        case .album(let a): return "a:\(a.id)"
        }
    }
}

@MainActor
@Observable
final class AppModel {
    enum Phase { case onboarding, connecting, ready }

    var phase: Phase = .onboarding
    var session: Session?
    var publicKey = ""
    var error: FerriteError?
    var trustRequest: TrustRequest?
    var share: String?
    var items: [MediaItem] = []
    var albums: [Album] = []
    var memories: [Memory] = []
    var loading = false
    var loadError: String?
    var favorites: Set<String> = []
    var places: [String: String] = [:]
    /// Pile d'écrans plein écran (album → photo → retour à l'album).
    var presentationStack: [Presentation] = []
    var presentation: Presentation? { presentationStack.last }

    func present(_ p: Presentation) { presentationStack.append(p) }
    func dismissPresentation() { _ = presentationStack.popLast() }

    let images = ImageStore()
    private var reconnecting: Task<Void, Never>?
    /// Un lien `ferrite://` peut arriver avant que la clé d'appareil soit prête.
    private var initialized = false
    private var pendingLink: String?

    private let defaults = UserDefaults.standard
    private var savedLink: String? {
        get { defaults.string(forKey: "server.link") }
        set { defaults.set(newValue, forKey: "server.link") }
    }

    var host: String { session?.host ?? "" }
    var photos: [MediaItem] { items.filter { !$0.isVideo } }
    var videos: [MediaItem] { items.filter(\.isVideo) }
    var sortedItems: [MediaItem] { items.sorted { $0.date > $1.date } }

    // MARK: Démarrage et connexion

    func start() async {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("Ferrite", isDirectory: true)
        do {
            publicKey = try Ferrite.initialize(configDir: support, deviceName: Platform.deviceName)
        } catch {
            self.error = error as? FerriteError ?? FerriteError(kind: "other", message: error.localizedDescription)
        }
        places = (defaults.dictionary(forKey: "places") as? [String: String]) ?? [:]
        initialized = true
        if let link = pendingLink {
            pendingLink = nil
            await connect(link: link)
        } else if let link = savedLink {
            loadCachedItems()
            await connect(link: link)
        }
    }

    func connect(link: String, trustedFingerprint: String? = nil) async {
        let link = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !link.isEmpty else { return }
        if items.isEmpty { phase = .connecting }
        error = nil
        do {
            let s = try await Ferrite.connect(link: link, trustedFingerprint: trustedFingerprint)
            session = s
            savedLink = s.link
            let preferred = defaults.string(forKey: "server.share")
            share = s.shares.first(where: { $0.name == preferred })?.name ?? s.shares.first?.name
            loadFavorites()
            phase = .ready
            if items.isEmpty { loadCachedItems() }
            await loadMedia()
        } catch let e as FerriteError {
            if e.kind == "unknown_server", let fp = e.fingerprint {
                trustRequest = TrustRequest(link: link, host: hostOf(link), fingerprint: fp, short: e.short ?? fp)
                phase = .onboarding
            } else if !items.isEmpty && e.kind == "other" {
                // Hors ligne : on garde le fil en cache, on réessaiera.
                loadError = "Hors ligne — \(e.message)"
                phase = .ready
            } else {
                error = e
                phase = .onboarding
            }
        } catch {
            self.error = FerriteError(kind: "other", message: error.localizedDescription)
            phase = .onboarding
        }
    }

    func trust(_ req: TrustRequest) async {
        trustRequest = nil
        await connect(link: req.link, trustedFingerprint: req.fingerprint)
    }

    func handle(url: URL) {
        guard url.scheme == "ferrite" else { return }
        guard initialized else { pendingLink = url.absoluteString; return }
        Task { await connect(link: url.absoluteString) }
    }

    func disconnect() {
        if let s = session { Ferrite.disconnect(s.handle) }
        session = nil
        savedLink = nil
        items = []; albums = []; memories = []
        phase = .onboarding
    }

    func select(share name: String) async {
        share = name
        defaults.set(name, forKey: "server.share")
        items = []; albums = []; memories = []
        loadFavorites()
        loadCachedItems()
        await loadMedia()
    }

    /// Relance la connexion une fois si le serveur a coupé (veille, changement de réseau).
    private func withReconnect<T>(_ op: (UInt64) async throws -> T) async throws -> T {
        guard let s = session else { throw FerriteError(kind: "disconnected", message: "Non connecté") }
        do {
            return try await op(s.handle)
        } catch let e as FerriteError where e.isDisconnected {
            let new = try await Ferrite.connect(link: s.link)
            session = new
            return try await op(new.handle)
        }
    }

    // MARK: Médias

    func loadMedia() async {
        guard let share else { return }
        loading = true
        defer { loading = false }
        do {
            let list = try await withReconnect { try await Ferrite.media($0, share: share) }
            loadError = nil
            apply(list)
            saveCachedItems(list)
        } catch {
            loadError = (error as? FerriteError)?.message ?? error.localizedDescription
        }
    }

    private func apply(_ list: [MediaItem]) {
        items = list
        albums = Grouping.albums(from: list)
        memories = Grouping.memories(from: list)
        Task { await resolvePlaces() }
    }

    func thumbnail(_ item: MediaItem, size: Int) async -> PlatformImage? {
        guard let share else { return nil }
        let handle = session?.handle
        if let img = await images.image(handle: handle, host: cacheHost, share: share, item: item, size: size) {
            return img
        }
        // Connexion perdue ? on retente une fois après reconnexion.
        guard let s = session, phase == .ready else { return nil }
        if reconnecting == nil {
            reconnecting = Task {
                if let new = try? await Ferrite.connect(link: s.link) { self.session = new }
                self.reconnecting = nil
            }
        }
        await reconnecting?.value
        guard let h = session?.handle, h != handle else { return nil }
        return await images.image(handle: h, host: cacheHost, share: share, item: item, size: size)
    }

    func original(_ item: MediaItem) async throws -> URL {
        guard let share else { throw FerriteError(kind: "other", message: "Aucun partage") }
        let host = cacheHost
        return try await withReconnect { try await images.original(handle: $0, host: host, share: share, item: item) }
    }

    // MARK: Favoris

    private var favoritesKey: String { "favorites.\(cacheHost).\(share ?? "")" }

    private func loadFavorites() {
        favorites = Set(defaults.stringArray(forKey: favoritesKey) ?? [])
    }

    func isFavorite(_ item: MediaItem) -> Bool { favorites.contains(item.path) }

    func toggleFavorite(_ item: MediaItem) {
        if favorites.contains(item.path) { favorites.remove(item.path) } else { favorites.insert(item.path) }
        defaults.set(Array(favorites), forKey: favoritesKey)
    }

    func like(_ item: MediaItem) {
        if !favorites.contains(item.path) { toggleFavorite(item) }
    }

    var favoriteItems: [MediaItem] { sortedItems.filter { favorites.contains($0.path) } }

    // MARK: Lieux (géocodage inverse, mis en cache)

    func place(for album: Album) -> String? {
        guard let c = album.coordinate else { return nil }
        return places[Self.placeKey(c)]
    }

    private static func placeKey(_ c: CLLocationCoordinate2D) -> String {
        String(format: "%.2f,%.2f", c.latitude, c.longitude)
    }

    private func resolvePlaces() async {
        let geocoder = CLGeocoder()
        for album in albums.prefix(40) {
            guard let c = album.coordinate else { continue }
            let key = Self.placeKey(c)
            if places[key] != nil { continue }
            let loc = CLLocation(latitude: c.latitude, longitude: c.longitude)
            guard let mark = try? await geocoder.reverseGeocodeLocation(loc, preferredLocale: Locale(identifier: "fr_FR")).first else { continue }
            let name = [mark.locality ?? mark.name, mark.country].compactMap { $0 }.joined(separator: ", ")
            if !name.isEmpty {
                places[key] = name
                defaults.set(places, forKey: "places")
            }
            try? await Task.sleep(for: .milliseconds(700)) // limite d'Apple : pas de rafale
        }
    }

    // MARK: Cache du fil (démarrage instantané, consultation hors ligne)

    private var cacheHost: String { session?.host ?? defaults.string(forKey: "server.host") ?? "local" }

    private var itemsCacheURL: URL {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
        let name = "\(cacheHost)-\(share ?? defaults.string(forKey: "server.share") ?? "")".replacingOccurrences(of: "/", with: "_")
        return caches.appendingPathComponent("feed-\(name).json")
    }

    private func saveCachedItems(_ list: [MediaItem]) {
        defaults.set(cacheHost, forKey: "server.host")
        if let data = try? JSONEncoder().encode(list) { try? data.write(to: itemsCacheURL, options: .atomic) }
    }

    private func loadCachedItems() {
        if share == nil { share = defaults.string(forKey: "server.share") }
        guard let data = try? Data(contentsOf: itemsCacheURL),
              let list = try? JSONDecoder().decode([MediaItem].self, from: data), !list.isEmpty else { return }
        if session == nil { loadFavorites() }
        apply(list)
        phase = .ready
    }

    func clearCache() async {
        await images.clear()
    }

    private func hostOf(_ link: String) -> String {
        var s = link.replacingOccurrences(of: "ferrite://", with: "")
        if let i = s.firstIndex(where: { $0 == "/" || $0 == "?" || $0 == "#" }) { s = String(s[..<i]) }
        return s
    }
}
