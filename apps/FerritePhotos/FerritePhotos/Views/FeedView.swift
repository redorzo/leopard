import SwiftUI

struct FeedView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                AppHeader {
                    if model.loading {
                        ProgressView().controlSize(.small)
                    }
                    Button {
                        Task { await model.loadMedia() }
                    } label: {
                        Image(systemName: "arrow.clockwise").font(.title3)
                    }
                    .buttonStyle(.plain)
                    .disabled(model.loading)
                    .accessibilityLabel("Actualiser")
                    .help("Actualiser")
                }
                if let err = model.loadError {
                    Label(err, systemImage: "wifi.exclamationmark")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .padding(.horizontal)
                        .padding(.bottom, 6)
                }
                StoriesBar()
                Divider()
                if model.albums.isEmpty && !model.loading {
                    EmptyState(title: "Aucun souvenir", systemImage: "photo.on.rectangle.angled",
                               message: "Ajoutez des photos dans le partage « \(model.share ?? "") » du serveur, par exemple un dossier par voyage.")
                }
                ForEach(model.albums) { album in
                    PostCard(album: album)
                        .padding(.bottom, 18)
                }
            }
            .frame(maxWidth: 640)
            .frame(maxWidth: .infinity)
        }
        .refreshable { await model.loadMedia() }
    }
}

/// Rangée de stories : souvenirs du jour, puis derniers voyages.
struct StoriesBar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: 14) {
                ForEach(model.memories) { mem in
                    bubble(item: mem.items[0], label: mem.title, highlight: true) {
                        model.present(.story(title: mem.title, items: Array(mem.items.prefix(40))))
                    }
                }
                ForEach(model.albums.prefix(12)) { album in
                    bubble(item: album.cover, label: album.title, highlight: false) {
                        model.present(.story(title: album.title, items: Array(album.items.prefix(40))))
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
    }

    private func bubble(item: MediaItem, label: String, highlight: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 5) {
                StoryRing(item: item, diameter: 62)
                Text(label)
                    .font(.caption2.weight(highlight ? .semibold : .regular))
                    .lineLimit(1)
                    .frame(width: 76)
            }
        }
        .buttonStyle(.plain)
    }
}

/// Un voyage présenté comme un post Instagram (carrousel, j'aime, légende).
struct PostCard: View {
    let album: Album
    @Environment(AppModel.self) private var model
    @State private var page: String?
    @State private var heart = 0
    @State private var sharing = false
    @State private var shareError: String?

    private var shown: [MediaItem] { Array(album.items.prefix(30)) }
    private var current: MediaItem { shown.first(where: { $0.id == page }) ?? shown[0] }
    private var index: Int { shown.firstIndex(where: { $0.id == page }) ?? 0 }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            carousel
            actions
            caption
        }
        .errorAlert("Partage impossible", message: $shareError)
    }

    private func shareCurrent() {
        let target = current
        sharing = true
        Task {
            do {
                try await model.shareOriginal(target)
            } catch {
                shareError = FerriteError.userMessage(for: error)
            }
            sharing = false
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            StoryRing(item: album.cover, diameter: 32)
                .onTapGesture { model.present(.story(title: album.title, items: shown)) }
            VStack(alignment: .leading, spacing: 1) {
                Text(album.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                Text(model.place(for: album) ?? Dates.range(album.start, album.end))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Menu {
                Button { model.present(.album(album)) } label: { Label("Voir l'album", systemImage: "square.grid.3x3") }
                Button { model.present(.story(title: album.title, items: shown)) } label: { Label("Lire en story", systemImage: "play.circle") }
            } label: {
                Image(systemName: "ellipsis").padding(8)
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .fixedSize()
        }
        .padding(.horizontal, 12)
    }

    private var carousel: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            LazyHStack(spacing: 0) {
                ForEach(shown) { item in
                    Color.clear
                        .overlay(Thumb(item: item, size: 1080))
                        .clipped()
                        .containerRelativeFrame(.horizontal)
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) {
                            model.like(item)
                            heart += 1
                        }
                        .onTapGesture {
                            model.present(.viewer(items: album.items, index: album.items.firstIndex(of: item) ?? 0))
                        }
                        .id(item.id)
                }
            }
            .scrollTargetLayout()
        }
        .scrollTargetBehavior(.paging)
        .scrollPosition(id: $page)
        .aspectRatio(4.0 / 5.0, contentMode: .fit)
        .overlay(HeartPop(trigger: $heart))
        .overlay(alignment: .topTrailing) {
            if shown.count > 1 {
                Text("\(index + 1)/\(shown.count)")
                    .font(.caption.weight(.semibold))
                    .padding(.horizontal, 9).padding(.vertical, 4)
                    .background(.black.opacity(0.55), in: Capsule())
                    .foregroundStyle(.white)
                    .padding(10)
            }
        }
    }

    private var actions: some View {
        HStack(spacing: 16) {
            Button { model.toggleFavorite(current) } label: {
                Image(systemName: model.isFavorite(current) ? "heart.fill" : "heart")
                    .foregroundStyle(model.isFavorite(current) ? .red : .primary)
                    .contentTransition(.symbolEffect(.replace))
            }
            .sensoryFeedback(.impact, trigger: model.isFavorite(current))
            .accessibilityLabel(model.isFavorite(current) ? "Retirer des favoris" : "Ajouter aux favoris")
            .help(model.isFavorite(current) ? "Retirer des favoris" : "Ajouter aux favoris")
            Button { model.present(.viewer(items: album.items, index: album.items.firstIndex(of: current) ?? 0)) } label: {
                Image(systemName: "arrow.up.left.and.arrow.down.right")
            }
            .accessibilityLabel("Plein écran")
            .help("Plein écran")
            Button { shareCurrent() } label: {
                if sharing { ProgressView().controlSize(.small) } else { Image(systemName: "paperplane") }
            }
            .disabled(sharing)
            .accessibilityLabel("Partager l'original")
            .help("Partager l'original")
            Spacer()
            if shown.count > 1 {
                HStack(spacing: 4) {
                    ForEach(0..<min(shown.count, 10), id: \.self) { i in
                        Circle()
                            .fill(i == min(index, 9) ? Color.accentColor : Color.gray.opacity(0.4))
                            .frame(width: 6, height: 6)
                    }
                }
            }
            Spacer()
            Button { model.present(.album(album)) } label: { Image(systemName: "bookmark") }
                .accessibilityLabel("Voir l'album")
                .help("Voir l'album")
        }
        .font(.title2)
        .buttonStyle(.plain)
        .padding(.horizontal, 14)
    }

    private var caption: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(album.countLabel).font(.subheadline.weight(.semibold))
            (Text(album.title).bold() + Text("  ") + Text(Dates.range(album.start, album.end)))
                .font(.subheadline)
            Text(Dates.ago(album.end).uppercased())
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 14)
    }
}
