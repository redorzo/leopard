import SwiftUI
import MapKit

#if os(macOS)
// Sur Mac la fenêtre est large : colonnes adaptatives plutôt que 3 cases géantes.
private let columns = [GridItem(.adaptive(minimum: 170), spacing: 2)]
#else
private let columns = Array(repeating: GridItem(.flexible(), spacing: 2), count: 3)
#endif

/// Toutes les photos, par mois, en grille.
struct ExploreView: View {
    @Environment(AppModel.self) private var model
    @State private var filter = 0

    private var list: [MediaItem] {
        switch filter {
        case 1: return model.sortedItems.filter { !$0.isVideo }
        case 2: return model.sortedItems.filter(\.isVideo)
        default: return model.sortedItems
        }
    }

    private var sections: [(String, [MediaItem])] {
        var out: [(String, [MediaItem])] = []
        for it in list {
            let key = Dates.monthYear.string(from: it.date).capitalized
            if out.last?.0 == key { out[out.count - 1].1.append(it) } else { out.append((key, [it])) }
        }
        return out
    }

    var body: some View {
        let all = list
        ScrollView {
            AppHeader(title: "Explorer") { EmptyView() }
            Picker("Filtre", selection: $filter) {
                Text("Tout (\(model.items.count))").tag(0)
                Text("Photos").tag(1)
                Text("Vidéos").tag(2)
            }
            .pickerStyle(.segmented)
            .padding(.horizontal)
            .padding(.bottom, 8)
            LazyVGrid(columns: columns, spacing: 2, pinnedViews: [.sectionHeaders]) {
                ForEach(sections, id: \.0) { title, items in
                    Section {
                        ForEach(items) { item in
                            SquareThumb(item: item)
                                .tappable(item.accessibilityName) {
                                    model.present(.viewer(items: all, index: all.firstIndex(of: item) ?? 0))
                                }
                        }
                    } header: {
                        Text(title)
                            .font(.headline)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(.bar)
                    }
                }
            }
        }
    }
}

struct FavoritesView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let favs = model.favoriteItems
        ScrollView {
            AppHeader(title: "Favoris") { EmptyView() }
            if favs.isEmpty {
                EmptyState(title: "Pas encore de favoris", systemImage: "heart",
                           message: "Touchez deux fois une photo pour l'ajouter ici.")
            }
            LazyVGrid(columns: columns, spacing: 2) {
                ForEach(favs) { item in
                    SquareThumb(item: item)
                        .tappable(item.accessibilityName) {
                            model.present(.viewer(items: favs, index: favs.firstIndex(of: item) ?? 0))
                        }
                }
            }
        }
    }
}

/// Profil : statistiques, voyages en grille, réglages.
struct ProfileView: View {
    @Environment(AppModel.self) private var model
    @State private var cacheSize: Int64 = 0
    @State private var confirmLogout = false

    var body: some View {
        ScrollView {
          // Colonne commune (largeur du profil Instagram sur ordinateur) ;
          // sans effet sur iPhone, plus étroit.
          VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 22) {
                    ZStack {
                        Circle().fill(instaGradient).frame(width: 86, height: 86)
                        Text(String(model.session?.user.prefix(1).uppercased() ?? "?"))
                            .font(.system(size: 38, weight: .bold)).foregroundStyle(.white)
                    }
                    stat(model.photos.count, "photos")
                    stat(model.videos.count, "vidéos")
                    stat(model.albums.count, "voyages")
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(model.session?.user ?? "").font(.headline)
                    Text(model.host).font(.subheadline).foregroundStyle(.secondary)
                }
                if let shares = model.session?.shares, shares.count > 1 {
                    Picker("Partage", selection: Binding(get: { model.share ?? "" }, set: { name in Task { await model.select(share: name) } })) {
                        ForEach(shares, id: \.name) { Text($0.name).tag($0.name) }
                    }
                    .pickerStyle(.segmented)
                }
            }
            .padding()

            LazyVGrid(columns: columns, spacing: 2) {
                ForEach(model.albums) { album in
                    SquareThumb(item: album.cover)
                        .overlay(alignment: .bottomLeading) {
                            Text(album.title)
                                .font(.caption2.weight(.semibold))
                                .lineLimit(1)
                                .padding(5)
                                .foregroundStyle(.white)
                                .shadow(radius: 3)
                        }
                        .overlay(alignment: .topTrailing) {
                            Image(systemName: "square.fill.on.square.fill")
                                .font(.caption).foregroundStyle(.white).shadow(radius: 2).padding(6)
                        }
                        .tappable("Voyage \(album.title)") { model.present(.album(album)) }
                }
            }

            VStack(alignment: .leading, spacing: 14) {
                Text("Sécurité").font(.headline)
                LabeledContent("Empreinte du serveur") {
                    Text(model.session?.short ?? "—").font(.system(.caption, design: .monospaced))
                }
                LabeledContent("Clé de cet appareil") {
                    Button {
                        Platform.copy(model.publicKey)
                    } label: {
                        Label("Copier", systemImage: "doc.on.doc")
                    }
                }
                Text("Connexion QUIC + TLS 1.3 (échange de clés post-quantique), serveur épinglé, aucun mot de passe : l'appareil s'authentifie par sa clé Ed25519.")
                    .font(.footnote).foregroundStyle(.secondary)
                Divider()
                HStack {
                    Text("Cache : \(ByteCountFormatter.string(fromByteCount: cacheSize, countStyle: .file))")
                    Spacer()
                    Button("Vider") {
                        Task {
                            await model.clearCache()
                            cacheSize = await model.images.diskUsage()
                        }
                    }
                }
                Button("Se déconnecter", role: .destructive) { confirmLogout = true }
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
          }
          .frame(maxWidth: 935)
          .frame(maxWidth: .infinity)
        }
        .task { cacheSize = await model.images.diskUsage() }
        .confirmationDialog("Se déconnecter du serveur ?", isPresented: $confirmLogout) {
            Button("Se déconnecter", role: .destructive) { model.disconnect() }
        }
    }

    private func stat(_ n: Int, _ label: String) -> some View {
        VStack {
            Text("\(n)").font(.headline)
            Text(label).font(.caption)
        }
        .frame(maxWidth: .infinity)
    }
}

/// Détail d'un voyage : carte des lieux + toutes les photos.
struct AlbumView: View {
    let album: Album
    @Environment(AppModel.self) private var model

    private var located: [MediaItem] { album.items.filter { $0.coordinate != nil } }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { model.dismissPresentation() } label: {
                    Image(systemName: "chevron.left").font(.title3.weight(.semibold)).padding(8)
                }
                .buttonStyle(.plain)
                VStack(alignment: .leading) {
                    Text(album.title).font(.headline)
                    Text([model.place(for: album), Dates.range(album.start, album.end)].compactMap { $0 }.joined(separator: " · "))
                        .font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Button { model.present(.story(title: album.title, items: Array(album.items.prefix(40)))) } label: {
                    Image(systemName: "play.circle").font(.title2)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            ScrollView {
                if !located.isEmpty {
                    Map(initialPosition: .automatic) {
                        ForEach(located.prefix(60)) { item in
                            Annotation(item.fileName, coordinate: item.coordinate!) {
                                Thumb(item: item, size: 160)
                                    .frame(width: 38, height: 38)
                                    .clipShape(RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(.white, lineWidth: 2))
                                    .shadow(radius: 2)
                                    .onTapGesture {
                                        model.present(.viewer(items: album.items, index: album.items.firstIndex(of: item) ?? 0))
                                    }
                            }
                            .annotationTitles(.hidden)
                        }
                    }
                    .frame(height: 220)
                }
                Text(album.countLabel).font(.subheadline.weight(.semibold)).padding(8)
                LazyVGrid(columns: columns, spacing: 2) {
                    ForEach(album.items) { item in
                        SquareThumb(item: item)
                            .tappable(item.accessibilityName) {
                                model.present(.viewer(items: album.items, index: album.items.firstIndex(of: item) ?? 0))
                            }
                    }
                }
            }
        }
        .background(Color.platformBackground.ignoresSafeArea())
    }
}
