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

    var id: String { path }
    var isVideo: Bool { kind == .Video }

    /// Date de prise de vue telle qu'affichée sur l'appareil photo (à lire en UTC).
    var date: Date { Date(timeIntervalSince1970: TimeInterval(taken ?? mtime ?? 0)) }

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

enum Dates {
    /// Les dates EXIF sont « naïves » : on les lit dans un calendrier UTC.
    static let calendar: Calendar = {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(secondsFromGMT: 0)!
        c.locale = Locale(identifier: "fr_FR")
        return c
    }()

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
        let nowNaive = now.addingTimeInterval(TimeInterval(TimeZone.current.secondsFromGMT(for: now)))
        let comps = calendar.dateComponents([.year, .month, .day], from: d, to: nowNaive)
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

    /// Souvenirs : même jour (sinon même semaine) les années précédentes.
    static func memories(from items: [MediaItem], now: Date = Date()) -> [Memory] {
        let c = Dates.calendar
        let nowNaive = now.addingTimeInterval(TimeInterval(TimeZone.current.secondsFromGMT(for: now)))
        let (year, month, day) = (c.component(.year, from: nowNaive), c.component(.month, from: nowNaive), c.component(.day, from: nowNaive))
        let week = c.component(.weekOfYear, from: nowNaive)

        func build(_ match: (MediaItem) -> Bool, suffix: String) -> [Memory] {
            var byYear: [Int: [MediaItem]] = [:]
            for it in items where it.taken != nil && match(it) {
                let y = c.component(.year, from: it.date)
                if y < year { byYear[y, default: []].append(it) }
            }
            return byYear.keys.sorted(by: >).map { y in
                let n = year - y
                return Memory(id: "mem:\(y):\(suffix)", title: "Il y a \(n) an\(n > 1 ? "s" : "")",
                              items: byYear[y]!.sorted { $0.date < $1.date })
            }
        }
        let sameDay = build({ c.component(.month, from: $0.date) == month && c.component(.day, from: $0.date) == day }, suffix: "jour")
        if !sameDay.isEmpty { return sameDay }
        return build({ c.component(.weekOfYear, from: $0.date) == week }, suffix: "semaine")
    }
}
