import SwiftUI

/// Miniature servie par le serveur (cache mémoire + disque).
struct Thumb: View {
    let item: MediaItem
    var size: Int = 400
    var contentMode: ContentMode = .fill
    @Environment(AppModel.self) private var model
    @State private var image: PlatformImage?
    @State private var failed = false
    /// Nouvel essai après une reconnexion, pour une case restée en échec.
    @State private var attempt = 0

    var body: some View {
        ZStack {
            if let image {
                Image(platformImage: image)
                    .resizable()
                    .aspectRatio(contentMode: contentMode)
                    .transition(.opacity)
            } else {
                Rectangle()
                    .fill(Color.gray.opacity(0.15))
                    .overlay {
                        if failed {
                            Image(systemName: item.isVideo ? "video.slash" : "photo")
                                .font(.title2).foregroundStyle(.secondary)
                        }
                    }
            }
            if item.isVideo {
                Image(systemName: "play.circle.fill")
                    .font(.system(size: size >= 800 ? 54 : 22))
                    .symbolRenderingMode(.palette)
                    .foregroundStyle(.white, .black.opacity(0.35))
                    .shadow(radius: 3)
            }
        }
        // Quand la case sort de l'écran, l'annulation de cette tâche abandonne la
        // demande (annulée côté ImageStore si personne d'autre ne l'attend).
        .task(id: "\(item.id)#\(size)#\(attempt)") {
            let img = await model.thumbnail(item, size: size)
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.2)) {
                image = img
                failed = img == nil
            }
        }
        .onChange(of: model.sessionEpoch) {
            // Plafonné : un serveur qui coupe à chaque demande ne doit pas faire boucler
            // reconnexion → nouvel essai → coupure.
            if failed && attempt < 2 { attempt += 1 }
        }
    }
}

/// Case carrée de grille.
struct SquareThumb: View {
    let item: MediaItem
    var size: Int = 360

    var body: some View {
        Color.clear
            .aspectRatio(1, contentMode: .fit)
            .overlay(Thumb(item: item, size: size))
            .clipped()
            .contentShape(Rectangle())
    }
}

extension MediaItem {
    /// « Photo, 12 août 2024 » : ce que lit VoiceOver.
    var accessibilityName: String {
        "\(isVideo ? "Vidéo" : "Photo"), \(Dates.dayMonthYear.string(from: date))"
    }
}

extension View {
    /// Vignette tapable ET accessible : bouton pour VoiceOver / AXPress,
    /// sans le style visuel d'un Button.
    func tappable(_ label: String, action: @escaping () -> Void) -> some View {
        self.contentShape(Rectangle())
            .onTapGesture(perform: action)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction(.default, action)
    }

    /// Alerte « OK » affichée tant que `message` n'est pas nil.
    func errorAlert(_ title: String, message: Binding<String?>) -> some View {
        alert(title, isPresented: Binding(get: { message.wrappedValue != nil },
                                          set: { if !$0 { message.wrappedValue = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(message.wrappedValue ?? "")
        }
    }
}

/// Avatar rond avec l'anneau dégradé des stories.
struct StoryRing: View {
    let item: MediaItem
    var diameter: CGFloat = 66
    var seen = false

    var body: some View {
        Thumb(item: item, size: 240)
            .frame(width: diameter, height: diameter)
            .clipShape(Circle())
            .padding(3)
            .background(Circle().fill(Color.platformBackground))
            .padding(2.5)
            .background(Circle().fill(seen ? AnyShapeStyle(Color.gray.opacity(0.4)) : AnyShapeStyle(instaGradient)))
    }
}

/// Cœur qui « explose » au double-tap.
struct HeartPop: View {
    @Binding var trigger: Int
    @State private var scale: CGFloat = 0
    @State private var opacity: Double = 0

    var body: some View {
        Image(systemName: "heart.fill")
            .font(.system(size: 96))
            .foregroundStyle(.white)
            .shadow(color: .black.opacity(0.35), radius: 10)
            .scaleEffect(scale)
            .opacity(opacity)
            .allowsHitTesting(false)
            .onChange(of: trigger) {
                scale = 0.3; opacity = 1
                withAnimation(.spring(response: 0.3, dampingFraction: 0.5)) { scale = 1.1 }
                withAnimation(.easeIn(duration: 0.25).delay(0.6)) { opacity = 0; scale = 0.9 }
            }
    }
}

extension Color {
    static var platformBackground: Color {
        #if os(iOS)
        Color(uiColor: .systemBackground)
        #else
        Color(nsColor: .windowBackgroundColor)
        #endif
    }
}

/// Bouton d'action rond semi-transparent (visionneuses).
struct GlassButton: View {
    /// Libellé lu par VoiceOver et affiché en infobulle sur Mac
    /// (sinon le système lit le nom du symbole : « Amour » pour un cœur).
    let label: String
    let systemName: String
    var tint: Color = .white
    let action: () -> Void

    init(_ label: String, systemName: String, tint: Color = .white, action: @escaping () -> Void) {
        self.label = label
        self.systemName = systemName
        self.tint = tint
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 19, weight: .semibold))
                .foregroundStyle(tint)
                .frame(width: 42, height: 42)
                .background(.ultraThinMaterial.opacity(0.6), in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .help(label)
    }
}
