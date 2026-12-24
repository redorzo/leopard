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

/// Lien `ferrite://` reçu d'une autre app alors qu'un serveur est déjà configuré :
/// on demande avant de le suivre.
struct LinkRequest: Identifiable, Equatable {
    let link: String
    let currentHost: String
    let newHost: String
    var id: String { link }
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
    /// Erreur affichée sur l'écran d'accueil.
    var error: FerriteError?
    /// Échec d'un nouveau lien alors que la session (ou le fil en cache) reste
    /// utilisable : affiché par-dessus le fil, sans renvoyer à l'accueil.
    var sessionError: FerriteError?
    /// Lien qui a produit `error` ou `sessionError` (réessayer, accepter une nouvelle empreinte).
    private(set) var failedLink: String?
    var trustRequest: TrustRequest?
    var linkRequest: LinkRequest?
    var share: String?
    private(set) var library = Library()
    var loading = false
    var loadError: String?
    var favorites: Set<String> = []
    var places: [String: String] = [:]
    /// Incrémenté à chaque session installée : les miniatures en échec faute de
    /// connexion se redemandent d'elles-mêmes après une reconnexion.
    private(set) var sessionEpoch = 0
    /// Pile d'écrans plein écran (album → photo → retour à l'album).
    var presentationStack: [Presentation] = []
    var presentation: Presentation? { presentationStack.last }

    func present(_ p: Presentation) { presentationStack.append(p) }

    /// Ferme `p` seulement s'il est au premier plan : une double fermeture (fin de
    /// story + geste, par exemple) ne ferme pas aussi l'écran du dessous.
    func dismiss(_ p: Presentation) {
        if presentationStack.last == p { presentationStack.removeLast() }
    }

    let images = ImageStore()

    /// Incrémenté à chaque déconnexion et changement de serveur : une reconnexion
    /// ou un chargement lancé avant est ignoré (et la session qu'il aurait ouverte, fermée).
    @ObservationIgnored private var generation = 0
    /// Une seule (re)connexion au serveur enregistré à la fois, partagée.
    @ObservationIgnored private var reconnectTask: Task<Session, Error>?
    @ObservationIgnored private var lastReconnectFailure: (date: Date, error: FerriteError)?
    @ObservationIgnored private var mediaTask: Task<Void, Never>?
    @ObservationIgnored private var mediaLoadID = 0
    @ObservationIgnored private var lastLoad: Date?
    /// Version de `library` : un résultat plus ancien (cache lent à décoder) ne remplace pas un plus récent.
    @ObservationIgnored private var libraryVersion = 0
    @ObservationIgnored private var placesTask: Task<Void, Never>?
    @ObservationIgnored private var placeFailures: Set<String> = []
    /// Un lien `ferrite://` peut arriver avant que la clé d'appareil soit prête.
    @ObservationIgnored private var initialized = false
    @ObservationIgnored private var pendingLink: String?

    private let defaults = UserDefaults.standard
    private var savedLink: String? {
        get { defaults.string(forKey: "server.link") }
        set { defaults.set(newValue, forKey: "server.link") }
    }

    init() {
        // Serveur déjà configuré : « Connexion… » plutôt qu'un éclair de l'accueil au lancement.
        if savedLink != nil { phase = .connecting }
    }

    var host: String { session?.host ?? "" }
    var items: [MediaItem] { library.items }
    var sortedItems: [MediaItem] { library.sorted }
    var albums: [Album] { library.albums }
    var memories: [Memory] { library.memories }
    var photoCount: Int { library.photoCount }
    var videoCount: Int { library.videoCount }

    /// Liste de l'onglet Explorer : 0 = tout, 1 = photos, 2 = vidéos.
    func explore(_ filter: Int) -> ExploreList {
        library.explore.indices.contains(filter) ? library.explore[filter] : ExploreList()
    }

    // MARK: Démarrage et connexion

    func start() async {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("Ferrite", isDirectory: true)
        do {
            publicKey = try await Ferrite.initialize(configDir: support, deviceName: Platform.deviceName)
        } catch {
            self.error = error as? FerriteError ?? FerriteError(kind: "other", message: error.localizedDescription)
        }
        places = (defaults.dictionary(forKey: "places") as? [String: String]) ?? [:]
        initialized = true
        let pending = pendingLink
        pendingLink = nil
        guard savedLink != nil else {
            phase = .onboarding
            if let pending { await connect(link: pending) }
            return
        }
        if let pending { askToFollow(pending) }
        await loadCachedItems()
        await loadMedia()
    }

    /// Lien choisi par l'utilisateur (invitation, confiance, nouvelle empreinte).
    func connect(link: String, trustedFingerprint: String? = nil) async {
        let link = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !link.isEmpty else { return }
        // Fil affiché (session ou cache) : un échec n'y renvoie pas l'utilisateur à l'accueil.
        let keepCurrent = phase == .ready
        if !keepCurrent { phase = .connecting }
        error = nil
        sessionError = nil
        do {
            let s = try await Ferrite.connect(link: link, trustedFingerprint: trustedFingerprint)
            await adopt(s)
        } catch {
            let e = error as? FerriteError ?? FerriteError(kind: "other", message: error.localizedDescription)
            failedLink = link
            if e.kind == "unknown_server", let fp = e.fingerprint {
                trustRequest = TrustRequest(link: link, host: hostOf(link), fingerprint: fp, short: e.short ?? fp)
                if !keepCurrent { phase = .onboarding }
            } else if keepCurrent && phase == .ready {
                sessionError = e
            } else {
                self.error = e
                phase = .onboarding
            }
        }
    }

    func trust(_ req: TrustRequest) async {
        trustRequest = nil
        await connect(link: req.link, trustedFingerprint: req.fingerprint)
    }

    /// Accepte délibérément la nouvelle empreinte d'un serveur réinstallé, après
    /// confirmation explicite de l'utilisateur. Un lien seul ne le fait jamais.
    func acceptNewFingerprint(for e: FerriteError) async {
        guard e.kind == "fingerprint_mismatch", let fp = e.got_fingerprint, let link = failedLink else { return }
        sessionError = nil
        await connect(link: link, trustedFingerprint: fp)
    }

    /// Le dernier échec concerne le serveur enregistré : « Réessayer » a un sens.
    var canRetry: Bool { failedLink != nil && failedLink == savedLink }

    func retry() async {
        guard canRetry else { return }
        error = nil
        phase = .connecting
        if items.isEmpty { await loadCachedItems() }
        await loadMedia()
    }

    func handle(url: URL) {
        guard url.scheme == "ferrite" else { return }
        let link = url.absoluteString
        guard initialized else { pendingLink = link; return }
        if currentServerName != nil {
            askToFollow(link)
        } else {
            Task { await connect(link: link) }
        }
    }

    func confirm(_ req: LinkRequest) async {
        linkRequest = nil
        await connect(link: req.link)
    }

    private var currentServerName: String? {
        if let s = session { return s.host }
        guard let saved = savedLink else { return nil }
        return defaults.string(forKey: "server.host") ?? hostOf(saved)
    }

    private func askToFollow(_ link: String) {
        guard let current = currentServerName else { return }
        linkRequest = LinkRequest(link: link, currentHost: current, newHost: hostOf(link))
    }

    func disconnect() {
        closeSession()
        savedLink = nil
        share = nil
        error = nil
        sessionError = nil
        failedLink = nil
        loadError = nil
        linkRequest = nil
        trustRequest = nil
        lastReconnectFailure = nil
        resetLibrary()
        phase = .onboarding
    }

    func select(share name: String) async {
        guard name != share else { return }
        mediaTask?.cancel()
        share = name
        defaults.set(name, forKey: "server.share")
        resetLibrary()
        loadFavorites()
        await loadCachedItems()
        await loadMedia()
    }

    /// Retour au premier plan : reconnexion après un démarrage hors ligne ou une
    /// veille, et liste rafraîchie si elle date.
    func sceneBecameActive() async {
        guard initialized, phase == .ready, savedLink != nil, !loading, reconnectTask == nil else { return }
        let stale = lastLoad.map { Date().timeIntervalSince($0) > 10 * 60 } ?? true
        guard session == nil || loadError != nil || stale else { return }
        await loadMedia()
    }

    // MARK: Sessions

    /// Nouvelle session choisie par l'utilisateur : remplace l'ancienne et invalide
    /// tout ce qui la concernait.
    private func adopt(_ s: Session) async {
        let serverChanged = s.host != cacheHost
        generation += 1
        reconnectTask = nil
        mediaTask?.cancel()
        lastReconnectFailure = nil
        error = nil
        sessionError = nil
        failedLink = nil
        loadError = nil
        if serverChanged {
            share = nil
            resetLibrary()
        }
        install(s)
        if items.isEmpty { await loadCachedItems() }
        await loadMedia()
    }

    /// Installe une session (première connexion, reconnexion ou nouveau lien) et
    /// ferme la précédente.
    private func install(_ s: Session) {
        let old = session
        session = s
        sessionEpoch += 1
        if let old, old.handle != s.handle { Ferrite.disconnect(old.handle) }
        savedLink = s.link
        defaults.set(s.host, forKey: "server.host")
        if share == nil || !s.shares.contains(where: { $0.name == share }) {
            let preferred = defaults.string(forKey: "server.share")
            let chosen = s.shares.first(where: { $0.name == preferred })?.name ?? s.shares.first?.name
            if chosen != share {
                if share != nil { resetLibrary() }
                share = chosen
            }
        }
        if let share { defaults.set(share, forKey: "server.share") }
        loadFavorites()
        phase = .ready
    }

    /// Ferme la session et invalide ce qui était en cours, sans oublier le serveur.
    private func closeSession() {
        generation += 1
        reconnectTask = nil
        mediaTask?.cancel()
        mediaTask = nil
        loading = false
        if let s = session { Ferrite.disconnect(s.handle) }
        session = nil
        presentationStack = []
    }

    /// Session à utiliser : l'actuelle, sinon une connexion depuis le lien enregistré
    /// (démarrage hors ligne, retour au premier plan).
    private func currentSession(force: Bool) async throws -> Session {
        if let s = session { return s }
        return try await reconnect(replacing: nil, force: force)
    }

    /// Remplace la session `stale`, morte. Une seule reconnexion à la fois, partagée
    /// par tous ceux qui ont vu la connexion tomber. Après un échec, on attend avant
    /// de réessayer, sauf demande explicite (`force`) : hors ligne, le défilement ne
    /// relance pas une connexion par case.
    private func reconnect(replacing stale: UInt64?, force: Bool) async throws -> Session {
        if let s = session, s.handle != stale { return s }
        if let task = reconnectTask { return try await task.value }
        if !force, let last = lastReconnectFailure, Date().timeIntervalSince(last.date) < 15 { throw last.error }
        guard let link = session?.link ?? savedLink else { throw FerriteError.notConnected }
        let gen = generation
        let task = Task { try await self.runReconnect(link: link, generation: gen) }
        reconnectTask = task
        return try await task.value
    }

    private func runReconnect(link: String, generation gen: Int) async throws -> Session {
        defer { if gen == generation { reconnectTask = nil } }
        let s: Session
        do {
            s = try await Ferrite.connect(link: link)
        } catch {
            let e = error as? FerriteError ?? FerriteError(kind: "other", message: error.localizedDescription)
            if gen == generation { connectionFailed(e, link: link) }
            throw e
        }
        guard gen == generation else {
            // Déconnexion ou changement de serveur entre-temps : cette session ne sert plus.
            Ferrite.disconnect(s.handle)
            if let current = session { return current }
            throw FerriteError.notConnected
        }
        lastReconnectFailure = nil
        install(s)
        return s
    }

    private func connectionFailed(_ e: FerriteError, link: String) {
        if e.isSevere {
            // Empreinte changée ou appareil refusé : écran dédié, on ne continue pas sur le cache.
            closeSession()
            failedLink = link
            error = e
            phase = .onboarding
        } else {
            lastReconnectFailure = (Date(), e)
            if phase == .connecting {
                // Rien à montrer (pas de cache) : retour à l'accueil avec l'erreur.
                failedLink = link
                error = e
                phase = .onboarding
            }
        }
    }

    /// Exécute `op` avec la session courante ; si la connexion est tombée, une
    /// reconnexion (partagée), puis un nouvel essai.
    private func withReconnect<T>(force: Bool, _ op: (UInt64) async throws -> T) async throws -> T {
        let gen = generation
        let s = try await currentSession(force: force)
        guard gen == generation else { throw CancellationError() }
        do {
            return try await op(s.handle)
        } catch let e as FerriteError where e.isDisconnected {
            let new = try await reconnect(replacing: e.failedHandle ?? s.handle, force: force)
            guard gen == generation else { throw CancellationError() }
            return try await op(new.handle)
        }
    }

    // MARK: Médias

    /// Recharge la liste des médias. Un chargement encore en cours est annulé.
    func loadMedia() async {
        mediaTask?.cancel()
        mediaLoadID += 1
        let id = mediaLoadID
        loading = true
        let task = Task { await self.performLoad(id: id) }
        mediaTask = task
        await task.value
    }

    private func performLoad(id: Int) async {
        let gen = generation
        defer { if id == mediaLoadID { loading = false } }
        do {
            _ = try await currentSession(force: true)
            guard let share, !Task.isCancelled, gen == generation else { return }
            let list = try await withReconnect(force: true) { try await Ferrite.media($0, share: share) }
            // Partage changé, déconnexion ou chargement plus récent : résultat périmé.
            guard !Task.isCancelled, gen == generation, self.share == share else { return }
            loadError = nil
            lastLoad = Date()
            await images.forgetFailures()
            await apply(list, share: share, save: true)
        } catch {
            guard !Task.isCancelled, gen == generation, let message = FerriteError.userMessage(for: error) else { return }
            let e = error as? FerriteError
            let offline = session == nil || e?.isDisconnected == true || (e != nil && e == lastReconnectFailure?.error)
            loadError = offline ? "Hors ligne — \(message)" : message
        }
    }

    /// Regroupements (et sauvegarde du cache) hors du thread principal.
    private func apply(_ list: [MediaItem], share: String, save: Bool) async {
        libraryVersion += 1
        let version = libraryVersion
        let url = Self.itemsCacheURL(host: cacheHost, share: share)
        let library = await Task.detached(priority: .userInitiated) {
            if save, let data = try? JSONEncoder().encode(list) { try? data.write(to: url, options: .atomic) }
            return Library(list)
        }.value
        guard version == libraryVersion, self.share == share else { return }
        self.library = library
        resolvePlaces()
    }

    private func resetLibrary() {
        libraryVersion += 1
        library = Library()
        presentationStack = []
        placesTask?.cancel()
    }

    func thumbnail(_ item: MediaItem, size: Int) async -> PlatformImage? {
        guard let share else { return nil }
        let host = cacheHost
        let handle = session?.handle
        do {
            return try await images.image(handle: handle, host: host, share: share, item: item, size: size)
        } catch let e as FerriteError where e.isDisconnected {
            // Connexion perdue ou démarrage hors ligne : reconnexion partagée, puis un essai.
            guard phase == .ready, !Task.isCancelled,
                  let s = try? await reconnect(replacing: e.failedHandle ?? handle, force: false),
                  !Task.isCancelled, self.share == share, s.host == host else { return nil }
            return try? await images.image(handle: s.handle, host: host, share: share, item: item, size: size)
        } catch {
            // Échec de la miniature elle-même (mémorisé par ImageStore) ou annulation.
            return nil
        }
    }

    /// Original complet. Annuler la tâche appelante abandonne le téléchargement
    /// (si personne d'autre ne l'attend).
    func original(_ item: MediaItem) async throws -> URL {
        guard let share else { throw FerriteError(kind: "other", message: "Aucun partage sélectionné") }
        let host = cacheHost
        if let url = images.cachedOriginal(host: host, share: share, item: item) { return url }
        return try await withReconnect(force: true) {
            try await images.original(handle: $0, host: host, share: share, item: item)
        }
    }

    /// Avancement (0…1) du téléchargement de l'original, s'il est en cours.
    func downloadProgress(_ item: MediaItem) -> Double? {
        guard let share else { return nil }
        return images.downloadProgress(host: cacheHost, share: share, item: item)
    }

    /// Télécharge l'original puis le partage (Mac : copie dans Téléchargements).
    func shareOriginal(_ item: MediaItem) async throws {
        let url = try await original(item)
        try Task.checkCancellation()
        try Platform.share(url)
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

    /// Filtre la liste déjà triée (aucun tri à chaque affichage).
    var favoriteItems: [MediaItem] {
        favorites.isEmpty ? [] : library.sorted.filter { favorites.contains($0.path) }
    }

    // MARK: Lieux (géocodage inverse, mis en cache)

    func place(for album: Album) -> String? {
        guard let c = album.coordinate else { return nil }
        return places[Self.placeKey(c)]
    }

    private static func placeKey(_ c: CLLocationCoordinate2D) -> String {
        String(format: "%.2f,%.2f", c.latitude, c.longitude)
    }

    /// Une seule boucle à la fois ; Apple limite le débit : une pause après chaque
    /// requête, réussie ou non, et pas de nouvel essai pour un lieu introuvable.
    private func resolvePlaces() {
        placesTask?.cancel()
        let albums = Array(library.albums.prefix(40))
        placesTask = Task {
            let geocoder = CLGeocoder()
            for album in albums {
                guard let c = album.coordinate else { continue }
                let key = Self.placeKey(c)
                if places[key] != nil || placeFailures.contains(key) { continue }
                do {
                    try Task.checkCancellation()
                    let loc = CLLocation(latitude: c.latitude, longitude: c.longitude)
                    let mark = try await geocoder.reverseGeocodeLocation(loc, preferredLocale: Locale(identifier: "fr_FR")).first
                    try Task.checkCancellation()
                    let name = [mark?.locality ?? mark?.name, mark?.country].compactMap { $0 }.joined(separator: ", ")
                    if name.isEmpty {
                        placeFailures.insert(key)
                    } else {
                        places[key] = name
                        defaults.set(places, forKey: "places")
                    }
                } catch is CancellationError {
                    return
                } catch {
                    if Task.isCancelled { return }
                    // Hors ligne ou quota atteint : on réessaiera au prochain chargement.
                    if (error as? CLError)?.code == .network { return }
                    placeFailures.insert(key)
                }
                do { try await Task.sleep(for: .milliseconds(700)) } catch { return }
            }
        }
    }

    // MARK: Cache du fil (démarrage instantané, consultation hors ligne)

    private var cacheHost: String { session?.host ?? defaults.string(forKey: "server.host") ?? "local" }

    private static func itemsCacheURL(host: String, share: String) -> URL {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
        let name = "\(host)-\(share)".replacingOccurrences(of: "/", with: "_")
        return caches.appendingPathComponent("feed-\(name).json")
    }

    /// Décodage et regroupements hors du thread principal.
    private func loadCachedItems() async {
        if share == nil { share = defaults.string(forKey: "server.share") }
        guard let share else { return }
        let version = libraryVersion
        let url = Self.itemsCacheURL(host: cacheHost, share: share)
        let cached = await Task.detached(priority: .userInitiated) { () -> Library? in
            guard let data = try? Data(contentsOf: url),
                  let list = try? JSONDecoder().decode([MediaItem].self, from: data), !list.isEmpty else { return nil }
            return Library(list)
        }.value
        // Une liste fraîche arrivée entre-temps l'emporte sur le cache.
        guard let cached, version == libraryVersion, self.share == share else { return }
        libraryVersion += 1
        if session == nil { loadFavorites() }
        library = cached
        resolvePlaces()
        if phase == .connecting { phase = .ready }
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
