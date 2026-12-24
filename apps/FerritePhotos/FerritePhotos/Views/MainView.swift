import SwiftUI

struct MainView: View {
    @Environment(AppModel.self) private var model
    @State private var tab = 0

    var body: some View {
        @Bindable var model = model
        ZStack {
            TabView(selection: $tab) {
                FeedView()
                    .tabItem { Label("Fil", systemImage: "house.fill") }
                    .tag(0)
                ExploreView()
                    .tabItem { Label("Explorer", systemImage: "square.grid.3x3.fill") }
                    .tag(1)
                FavoritesView()
                    .tabItem { Label("Favoris", systemImage: "heart.fill") }
                    .tag(2)
                ProfileView()
                    .tabItem { Label("Profil", systemImage: "person.crop.circle") }
                    .tag(3)
            }
            .tint(.primary)

            if let p = model.presentation {
                Group {
                    switch p {
                    case .viewer(let items, let index):
                        PhotoViewer(items: items, start: index)
                    case .story(let title, let items):
                        StoryViewer(title: title, items: items)
                    case .album(let album):
                        AlbumView(album: album)
                    }
                }
                .transition(.opacity.combined(with: .scale(scale: 0.98)))
                .zIndex(1)
            }
        }
        .animation(.easeInOut(duration: 0.22), value: model.presentation)
        // Échec d'un nouveau lien : la session en cours reste utilisable.
        .sheet(item: $model.sessionError) { e in
            ConnectionErrorSheet(error: e)
        }
    }
}

/// En-tête façon Instagram.
struct AppHeader<Trailing: View>: View {
    var title = "Ferrite Photos"
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack {
            Text(title)
                .font(.custom("Snell Roundhand", size: 30).weight(.bold))
            Spacer()
            trailing
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }
}

struct EmptyState: View {
    let title: String
    let systemImage: String
    let message: String

    var body: some View {
        ContentUnavailableView(title, systemImage: systemImage, description: Text(message))
            .padding(.top, 80)
    }
}
