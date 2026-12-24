import SwiftUI
import AVKit

/// Visionneuse plein écran : glisser entre les photos, zoom, double-tap = j'aime,
/// lecture des vidéos, partage de l'original.
struct PhotoViewer: View {
    let items: [MediaItem]
    let start: Int
    @Environment(AppModel.self) private var model
    @State private var current: String?
    /// Position de `current` dans `items`, mise à jour à chaque page : le corps est
    /// recalculé à chaque image du geste de fermeture, sans recherche linéaire.
    @State private var index = 0
    @State private var heart = 0
    @State private var chrome = true
    @State private var dragY: CGFloat = 0
    @State private var zoomed = false
    @State private var sharing = false
    @State private var shareTask: Task<Void, Never>?
    @State private var shareError: String?
    @State private var showInfo = false
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif

    private var presentation: Presentation { .viewer(items: items, index: start) }
    private var item: MediaItem { items[min(index, items.count - 1)] }

    var body: some View {
        ZStack {
            Color.black.opacity(1 - min(abs(dragY) / 500, 0.6)).ignoresSafeArea()
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(spacing: 0) {
                    ForEach(items) { it in
                        ViewerPage(item: it, zoomed: $zoomed, onDoubleTap: {
                            model.like(it)
                            heart += 1
                        }, onTap: { withAnimation { chrome.toggle() } })
                        .containerRelativeFrame([.horizontal, .vertical])
                        .id(it.id)
                    }
                }
                .scrollTargetLayout()
            }
            .scrollTargetBehavior(.paging)
            .scrollPosition(id: $current)
            .scrollDisabled(zoomed)
            .offset(y: dragY)
            .simultaneousGesture(dismissDrag)
            .ignoresSafeArea()

            HeartPop(trigger: $heart)

            if chrome {
                VStack {
                    topBar
                    Spacer()
                    if showInfo { infoCard.transition(.move(edge: .bottom).combined(with: .opacity)) }
                    bottomBar
                }
                .transition(.opacity)
            }
        }
        .onAppear {
            index = max(0, min(start, items.count - 1))
            current = items[index].id
        }
        .onChange(of: current) { _, id in updateIndex(for: id) }
        // Viewer fermé pendant le téléchargement : pas de feuille de partage surprise plus tard.
        .onDisappear { shareTask?.cancel() }
        .errorAlert("Partage impossible", message: $shareError)
        #if os(macOS)
        // Sans focus, .onKeyPress ne reçoit rien.
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .task { focused = true }
        .onKeyPress(.escape) { close(); return .handled }
        .onKeyPress(.leftArrow) { step(-1); return .handled }
        .onKeyPress(.rightArrow) { step(1); return .handled }
        #endif
    }

    private func updateIndex(for id: String?) {
        guard let id, items.indices.contains(index), items[index].id != id else { return }
        // Le plus souvent, on vient de passer à la page voisine.
        for i in [index + 1, index - 1] where items.indices.contains(i) && items[i].id == id {
            index = i
            return
        }
        if let i = items.firstIndex(where: { $0.id == id }) { index = i }
    }

    private func close() {
        model.dismiss(presentation)
    }

    private func step(_ d: Int) {
        let i = max(0, min(items.count - 1, index + d))
        withAnimation { current = items[i].id }
    }

    private func shareCurrent() {
        let target = item
        sharing = true
        shareTask = Task {
            do {
                try await model.shareOriginal(target)
            } catch {
                shareError = FerriteError.userMessage(for: error)
            }
            sharing = false
        }
    }

    private var dismissDrag: some Gesture {
        DragGesture(minimumDistance: 20)
            .onChanged { v in
                guard !zoomed, abs(v.translation.height) > abs(v.translation.width) else { return }
                dragY = v.translation.height
            }
            .onEnded { v in
                if abs(dragY) > 140 { close() }
                withAnimation(.spring) { dragY = 0 }
            }
    }

    private var topBar: some View {
        HStack {
            GlassButton("Fermer", systemName: "xmark") { close() }
            Spacer()
            VStack(spacing: 2) {
                Text(Dates.full.string(from: item.date).capitalized).font(.footnote.weight(.semibold))
                Text("\(index + 1) sur \(items.count)").font(.caption2).opacity(0.8)
            }
            .foregroundStyle(.white)
            .shadow(radius: 3)
            Spacer()
            GlassButton("Informations", systemName: "info.circle") { withAnimation { showInfo.toggle() } }
        }
        .padding(.horizontal)
        .padding(.top, 8)
    }

    private var bottomBar: some View {
        let favorite = model.isFavorite(item)
        return HStack(spacing: 22) {
            GlassButton(favorite ? "Retirer des favoris" : "Ajouter aux favoris",
                        systemName: favorite ? "heart.fill" : "heart", tint: favorite ? .red : .white) {
                model.toggleFavorite(item)
            }
            .sensoryFeedback(.impact, trigger: favorite)
            #if os(macOS)
            GlassButton("Précédente", systemName: "chevron.left") { step(-1) }
            GlassButton("Suivante", systemName: "chevron.right") { step(1) }
            #endif
            if sharing {
                ProgressView().tint(.white).frame(width: 42, height: 42)
            } else {
                GlassButton("Partager l'original", systemName: "square.and.arrow.up") { shareCurrent() }
            }
        }
        .padding(.bottom, 22)
    }

    private var infoCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(item.fileName).font(.headline)
            Text(Dates.full.string(from: item.date).capitalized)
            if let w = item.width, let h = item.height {
                Text("\(w) × \(h) px · \(ByteCountFormatter.string(fromByteCount: Int64(item.size), countStyle: .file))")
            } else {
                Text(ByteCountFormatter.string(fromByteCount: Int64(item.size), countStyle: .file))
            }
            if let c = item.coordinate {
                Text(String(format: "📍 %.4f, %.4f", c.latitude, c.longitude))
            }
            Text(item.path).font(.caption).foregroundStyle(.secondary)
        }
        .font(.subheadline)
        .padding()
        .frame(maxWidth: 420, alignment: .leading)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16))
        .padding(.horizontal)
    }
}

/// Une page de la visionneuse : image zoomable ou lecteur vidéo.
private struct ViewerPage: View {
    let item: MediaItem
    @Binding var zoomed: Bool
    let onDoubleTap: () -> Void
    let onTap: () -> Void
    @Environment(AppModel.self) private var model
    @State private var scale: CGFloat = 1
    @State private var baseScale: CGFloat = 1
    @State private var offset: CGSize = .zero
    @State private var baseOffset: CGSize = .zero
    @State private var player: AVPlayer?
    /// Lecture en boucle, comme les vidéos d'Instagram.
    @State private var looper: AVPlayerLooper?
    /// Téléchargement de la vidéo, annulé si la page disparaît.
    @State private var videoTask: Task<Void, Never>?
    @State private var loadingVideo = false
    @State private var videoProgress: Double?
    @State private var videoError: String?

    var body: some View {
        ZStack {
            if let player {
                VideoPlayer(player: player)
                    .onAppear { player.play() }
                    .onDisappear { player.pause() }
            } else {
                Thumb(item: item, size: 2048, contentMode: .fit)
                    .scaleEffect(scale)
                    .offset(offset)
                    .gesture(magnify)
                    .simultaneousGesture(scale > 1 ? pan : nil)
                    .onTapGesture(count: 2) {
                        if scale > 1 { reset() } else { onDoubleTap() }
                    }
                    .onTapGesture {
                        if item.isVideo { playVideo() } else { onTap() }
                    }
                    // Le ▶ dessiné par Thumb n'est qu'une image : on expose la page
                    // comme un bouton « lire » pour VoiceOver et le clavier.
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(item.accessibilityName)
                    .accessibilityHint(item.isVideo ? "Lire la vidéo" : "")
                    .accessibilityAddTraits(item.isVideo ? .isButton : .isImage)
                    .accessibilityAction(.default) {
                        if item.isVideo { playVideo() } else { onTap() }
                    }
                if loadingVideo {
                    VStack(spacing: 8) {
                        if let p = videoProgress {
                            ProgressView(value: p).frame(width: 180)
                            Text("Chargement de la vidéo… \(Int(p * 100)) %").monospacedDigit()
                        } else {
                            ProgressView()
                            Text("Chargement de la vidéo…")
                        }
                    }
                    .tint(.white)
                    .foregroundStyle(.white)
                    .padding()
                    .background(.black.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
                }
                if let videoError {
                    Text(videoError).foregroundStyle(.white).padding().background(.red.opacity(0.7), in: RoundedRectangle(cornerRadius: 12))
                }
            }
        }
        .onDisappear {
            reset()
            videoTask?.cancel()
            videoTask = nil
            loadingVideo = false
        }
    }

    private var magnify: some Gesture {
        MagnifyGesture()
            .onChanged { v in
                scale = max(1, min(6, baseScale * v.magnification))
                zoomed = scale > 1.01
            }
            .onEnded { _ in
                baseScale = scale
                if scale <= 1.01 { reset() }
            }
    }

    private var pan: some Gesture {
        DragGesture()
            .onChanged { v in
                offset = CGSize(width: baseOffset.width + v.translation.width, height: baseOffset.height + v.translation.height)
            }
            .onEnded { _ in baseOffset = offset }
    }

    private func reset() {
        withAnimation(.spring) {
            scale = 1; baseScale = 1; offset = .zero; baseOffset = .zero
        }
        zoomed = false
    }

    private func playVideo() {
        guard videoTask == nil, player == nil else { return }
        loadingVideo = true
        videoError = nil
        videoProgress = nil
        let target = item
        videoTask = Task {
            let progress = Task {
                while !Task.isCancelled {
                    videoProgress = model.downloadProgress(target)
                    try? await Task.sleep(for: .milliseconds(250))
                }
            }
            defer { progress.cancel() }
            do {
                let url = try await model.original(target)
                try Task.checkCancellation()
                let queue = AVQueuePlayer()
                looper = AVPlayerLooper(player: queue, templateItem: AVPlayerItem(url: url))
                player = queue
            } catch {
                videoError = FerriteError.userMessage(for: error)
            }
            // Annulée (page quittée) : onDisappear a déjà tout remis à zéro, et une
            // nouvelle lecture a peut-être commencé depuis.
            guard !Task.isCancelled else { return }
            loadingVideo = false
            videoTask = nil
        }
    }
}

/// Stories plein écran : barres de progression, défilement automatique,
/// toucher à gauche / à droite, appui long = pause.
struct StoryViewer: View {
    let title: String
    let items: [MediaItem]
    @Environment(AppModel.self) private var model
    @State private var index = 0
    @State private var progress: Double = 0
    @State private var paused = false
    @State private var heart = 0
    /// Fermeture demandée : la boucle s'arrête et on ne ferme qu'une fois.
    @State private var closing = false
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif
    private let duration: Double = 4.5
    private let tick: Double = 0.05

    private var presentation: Presentation { .story(title: title, items: items) }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if items.indices.contains(index) {
                Thumb(item: items[index], size: 1440, contentMode: .fit)
                    .id(items[index].id)
                    .transition(.opacity)
            }
            HStack(spacing: 0) {
                Color.clear.contentShape(Rectangle()).onTapGesture { go(-1) }
                Color.clear.contentShape(Rectangle()).onTapGesture { go(1) }
            }
            .onTapGesture(count: 2) {
                if items.indices.contains(index) { model.like(items[index]); heart += 1 }
            }
            .onLongPressGesture(minimumDuration: 0.2, pressing: { paused = $0 }, perform: {})
            HeartPop(trigger: $heart)
            VStack(spacing: 10) {
                HStack(spacing: 3) {
                    ForEach(items.indices, id: \.self) { i in
                        GeometryReader { geo in
                            Capsule().fill(.white.opacity(0.35))
                                .overlay(alignment: .leading) {
                                    Capsule().fill(.white)
                                        .frame(width: geo.size.width * (i < index ? 1 : i == index ? progress : 0))
                                }
                        }
                        .frame(height: 2.5)
                    }
                }
                HStack(spacing: 10) {
                    if items.indices.contains(index) {
                        StoryRing(item: items[0], diameter: 30)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(title).font(.subheadline.bold())
                            Text(Dates.dayMonthYear.string(from: items[index].date)).font(.caption)
                        }
                        .foregroundStyle(.white)
                    }
                    Spacer()
                    Button { close() } label: {
                        Image(systemName: "xmark").font(.title2.weight(.semibold)).foregroundStyle(.white).padding(6)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Fermer")
                    .help("Fermer")
                }
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.top, 8)
            .shadow(radius: 4)
        }
        .task {
            while !Task.isCancelled && !closing {
                try? await Task.sleep(for: .seconds(tick))
                if paused || closing { continue }
                progress += tick / duration
                if progress >= 1 { go(1) }
            }
        }
        #if os(macOS)
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .task { focused = true }
        .onKeyPress(.escape) { close(); return .handled }
        .onKeyPress(.leftArrow) { go(-1); return .handled }
        .onKeyPress(.rightArrow) { go(1); return .handled }
        #endif
    }

    private func close() {
        guard !closing else { return }
        closing = true
        model.dismiss(presentation)
    }

    private func go(_ d: Int) {
        guard !closing else { return }
        let next = index + d
        if next >= items.count { close(); return }
        withAnimation(.easeInOut(duration: 0.2)) {
            index = max(0, next)
        }
        progress = 0
    }
}
