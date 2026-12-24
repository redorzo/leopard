import Foundation
import CoreLocation

struct ShareInfo: Codable, Hashable {
    let name: String
    let writable: Bool
}

struct MediaItem: Codable, Hashable, Identifiable {
    enum Kind: String, Codable { case Photo, Video }

    let path: String
    let kind: Kind
    let size: UInt64
    let mtime: Int64?
    let taken: Int64?
    let width: UInt32?
    let height: UInt32?
    let lat: Double?
    let lon: Double?
    /// Date affichée, en heure « naïve » à lire dans `Dates.calendar` (UTC).
    /// Calculée une fois au décodage : les tris portent sur des dizaines de milliers d'éléments.
    let date: Date

    private enum CodingKeys: String, CodingKey {
        case path, kind, size, mtime, taken, width, height, lat, lon
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        path = try c.decode(String.self, forKey: .path)
        kind = try c.decode(Kind.self, forKey: .kind)
        size = try c.decode(UInt64.self, forKey: .size)
        mtime = try c.decodeIfPresent(Int64.self, forKey: .mtime)
        taken = try c.decodeIfPresent(Int64.self, forKey: .taken)
        width = try c.decodeIfPresent(UInt32.self, forKey: .width)
        height = try c.decodeIfPresent(UInt32.self, forKey: .height)
        lat = try c.decodeIfPresent(Double.self, forKey: .lat)
        lon = try c.decodeIfPresent(Double.self, forKey: .lon)
        date = Self.displayDate(kind: kind, taken: taken, mtime: mtime)
    }

    /// L'EXIF d'une photo donne l'heure affichée par l'appareil, sans fuseau :
    /// on la garde telle quelle. La date d'une vidéo (boîte `mvhd`) et `mtime` sont
    /// de vrais instants UTC : on les convertit en heure locale « naïve », sinon une
    /// vidéo filmée à 0 h 30 en France l'été s'afficherait la veille à 22 h 30.
    private static func displayDate(kind: Kind, taken: Int64?, mtime: Int64?) -> Date {
        if kind == .Photo, let taken { return Date(timeIntervalSince1970: TimeInterval(taken)) }
        return Dates.naive(Date(timeIntervalSince1970: TimeInterval(taken ?? mtime ?? 0)))
    }

    var id: String { path }
    var isVideo: Bool { kind == .Video }

    var fileName: String { path.split(separator: "/").last.map(String.init) ?? path }

    var coordinate: CLLocationCoordinate2D? {
        guard let lat, let lon else { return nil }
        return CLLocationCoordinate2D(latitude: lat, longitude: lon)
    }

    /// Premier dossier du chemin (« 2023 Marseille/IMG_1.jpg » → « 2023 Marseille »).
    var topFolder: String? {
        let parts = path.split(separator: "/")
        return parts.count > 1 ? String(parts[0]) : nil
    }
}

/// Un « post » du fil : un voyage (dossier) ou une série de photos rapprochées.
struct Album: Identifiable, Hashable {
    let id: String
    let title: String
    let items: [MediaItem]

    var cover: MediaItem { items.first(where: { !$0.isVideo }) ?? items[0] }
    var start: Date { items.first?.date ?? .distantPast }
    var end: Date { items.last?.date ?? .distantPast }
    var photoCount: Int { items.filter { !$0.isVideo }.count }
    var videoCount: Int { items.filter(\.isVideo).count }
    var coordinate: CLLocationCoordinate2D? { items.lazy.compactMap(\.coordinate).first }

    var countLabel: String {
        var parts: [String] = []
        if photoCount > 0 { parts.append("\(photoCount) photo\(photoCount > 1 ? "s" : "")") }
        if videoCount > 0 { parts.append("\(videoCount) vidéo\(videoCount > 1 ? "s" : "")") }
        return parts.joined(separator: " · ")
    }
}

/// « Il y a 3 ans aujourd'hui »
struct Memory: Identifiable, Hashable {
    let id: String
    let title: String
    let items: [MediaItem]
}

/// Un mois de l'onglet Explorer.
struct MonthSection: Identifiable {
    let id: Int
    let title: String
    let items: [MediaItem]
}

/// Une liste de l'onglet Explorer (tout, photos ou vidéos), déjà découpée par mois.
struct ExploreList {
    var items: [MediaItem] = []
    var sections: [MonthSection] = []
}

/// Tout ce qui se déduit de la liste des médias, calculé hors du thread principal.
struct Library {
    var items: [MediaItem] = []
    /// Du plus récent au plus ancien.
    var sorted: [MediaItem] = []
    var albums: [Album] = []
    var memories: [Memory] = []
    /// Explorer : 0 = tout, 1 = photos, 2 = vidéos.
    var explore: [ExploreList] = [ExploreList(), ExploreList(), ExploreList()]
    var photoCount = 0
    var videoCount = 0

    init() {}

    init(_ list: [MediaItem]) {
        items = list
        sorted = list.sorted { $0.date > $1.date }
        albums = Grouping.albums(from: list)
        memories = Grouping.memories(from: list)
        let photos = sorted.filter { !$0.isVideo }
        let videos = sorted.filter(\.isVideo)
        explore = [sorted, photos, videos].map { ExploreList(items: $0, sections: Grouping.months($0)) }
        photoCount = photos.count
        videoCount = videos.count
    }
}

enum Dates {
    /// Les dates EXIF sont « naïves » : on les lit dans un calendrier UTC.
    static let calendar: Calendar = {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(secondsFromGMT: 0)!
        c.locale = Locale(identifier: "fr_FR")
        return c
    }()

    /// Un vrai instant converti en heure locale « naïve », comparable aux dates EXIF.
    static func naive(_ instant: Date) -> Date {
        instant.addingTimeInterval(TimeInterval(TimeZone.current.secondsFromGMT(for: instant)))
    }

    private static func formatter(_ format: String) -> DateFormatter {
        let f = DateFormatter()
        f.calendar = calendar
        f.timeZone = calendar.timeZone
        f.locale = calendar.locale
        f.setLocalizedDateFormatFromTemplate(format)
        return f
    }

    static let monthYear = formatter("MMMMyyyy")
    static let dayMonth = formatter("dMMM")
    static let full = formatter("EEEEdMMMMyyyyHHmm")
    static let dayMonthYear = formatter("dMMMMyyyy")

    static func range(_ a: Date, _ b: Date) -> String {
        let c = calendar
        if c.isDate(a, inSameDayAs: b) { return dayMonthYear.string(from: a) }
        let (ya, yb) = (c.component(.year, from: a), c.component(.year, from: b))
        let (ma, mb) = (c.component(.month, from: a), c.component(.month, from: b))
        if ya == yb && ma == mb {
            return "\(c.component(.day, from: a))–\(c.component(.day, from: b)) \(monthYear.string(from: b))"
        }
        if ya == yb { return "\(dayMonth.string(from: a)) – \(dayMonth.string(from: b)) \(ya)" }
        return "\(dayMonthYear.string(from: a)) – \(dayMonthYear.string(from: b))"
    }

    /// « il y a 2 ans », « il y a 3 mois », « cette semaine ».
    static func ago(_ d: Date, now: Date = Date()) -> String {
        let comps = calendar.dateComponents([.year, .month, .day], from: d, to: naive(now))
        if let y = comps.year, y > 0 { return "il y a \(y) an\(y > 1 ? "s" : "")" }
        if let m = comps.month, m > 0 { return "il y a \(m) mois" }
        if let dd = comps.day, dd > 6 { return "il y a \(dd / 7) semaine\(dd >= 14 ? "s" : "")" }
        return "cette semaine"
    }
}

enum Grouping {
    /// Dossiers de premier niveau = voyages ; le reste est regroupé quand il
    /// s'écoule moins de 48 h entre deux photos.
    static func albums(from items: [MediaItem]) -> [Album] {
        var byFolder: [String: [MediaItem]] = [:]
        var loose: [MediaItem] = []
        for it in items {
            if let f = it.topFolder { byFolder[f, default: []].append(it) } else { loose.append(it) }
        }
        var albums = byFolder.map { folder, list in
            Album(id: "dir:" + folder, title: folder, items: list.sorted { $0.date < $1.date })
        }
        let sorted = loose.sorted { $0.date < $1.date }
        var current: [MediaItem] = []
        func flush() {
            guard let first = current.first else { return }
            let title = Dates.monthYear.string(from: first.date).capitalized
            albums.append(Album(id: "auto:\(first.path)", title: title, items: current))
            current = []
        }
        for it in sorted {
            if let last = current.last, it.date.timeIntervalSince(last.date) > 48 * 3600 { flush() }
            current.append(it)
        }
        flush()
        return albums.filter { !$0.items.isEmpty }.sorted { $0.end > $1.end }
    }

    /// Découpe une liste déjà triée en mois (un seul formatage de date par mois).
    static func months(_ list: [MediaItem]) -> [MonthSection] {
        let c = Dates.calendar
        var out: [MonthSection] = []
        var currentID = Int.min
        var bucket: [MediaItem] = []
        func flush() {
            guard let first = bucket.first else { return }
            out.append(MonthSection(id: currentID, title: Dates.monthYear.string(from: first.date).capitalized, items: bucket))
            bucket = []
        }
        for it in list {
            let comps = c.dateComponents([.year, .month], from: it.date)
            let id = (comps.year ?? 0) * 100 + (comps.month ?? 0)
            if id != currentID {
                flush()
                currentID = id
            }
            bucket.append(it)
        }
        flush()
        return out
    }

    /// Souvenirs : même jour les années précédentes ; à défaut, la date
    /// anniversaire à ± 3 jours. Le calendrier gère le 29 février (→ 28 février).
    static func memories(from items: [MediaItem], now: Date = Date()) -> [Memory] {
        let c = Dates.calendar
        let today = c.startOfDay(for: Dates.naive(now))
        let year = c.component(.year, from: today)
        let dated = items.filter { $0.taken != nil }
        guard let oldest = dated.lazy.map({ c.component(.year, from: $0.date) }).min(), oldest < year else { return [] }

        /// Pour chaque année passée (N ans plus tôt) : [anniversaire − margin, anniversaire + margin + 1 jour[.
        func build(margin: Int, suffix: String) -> [Memory] {
            var windows: [Int: DateInterval] = [:]
            for n in 1...(year - oldest) {
                guard let anniversary = c.date(byAdding: .year, value: -n, to: today),
                      let start = c.date(byAdding: .day, value: -margin, to: anniversary),
                      let end = c.date(byAdding: .day, value: margin + 1, to: anniversary) else { continue }
                windows[n] = DateInterval(start: start, end: end)
            }
            var byYears: [Int: [MediaItem]] = [:]
            for it in dated {
                let base = year - c.component(.year, from: it.date)
                // Une fenêtre de fin ou de début d'année déborde sur l'année voisine.
                for n in [base, base - 1, base + 1] where n >= 1 {
                    if let w = windows[n], it.date >= w.start, it.date < w.end {
                        byYears[n, default: []].append(it)
                        break
                    }
                }
            }
            return byYears.keys.sorted().map { n in
                Memory(id: "mem:\(year - n):\(suffix)", title: "Il y a \(n) an\(n > 1 ? "s" : "")",
                       items: byYears[n]!.sorted { $0.date < $1.date })
            }
        }
        let sameDay = build(margin: 0, suffix: "jour")
        if !sameDay.isEmpty { return sameDay }
        return build(margin: 3, suffix: "semaine")
    }
}
