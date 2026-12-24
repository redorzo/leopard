import SwiftUI

@main
struct FerritePhotosApp: App {
    @State private var model = AppModel()

    var body: some Scene {
        #if os(macOS)
        // Une seule fenêtre sur Mac : avec WindowGroup, chaque lien ferrite://
        // ouvert depuis l'extérieur créait une nouvelle fenêtre (et relançait start()).
        Window("Ferrite Photos", id: "main") { content }
            .defaultSize(width: 1100, height: 820)
        #else
        WindowGroup { content }
        #endif
    }

    private var content: some View {
        RootView()
            .environment(model)
            .onOpenURL { model.handle(url: $0) }
            .task { await model.start() }
    }
}

struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        Group {
            switch model.phase {
            case .onboarding: OnboardingView()
            case .connecting: ConnectingView()
            case .ready: MainView()
            }
        }
        .animation(.easeInOut(duration: 0.25), value: model.phase)
        .sheet(item: $model.trustRequest) { req in
            TrustSheet(request: req)
        }
    }
}

struct ConnectingView: View {
    var body: some View {
        VStack(spacing: 18) {
            Text("Ferrite Photos").font(.custom("Snell Roundhand", size: 44).weight(.bold))
            ProgressView()
            Text("Connexion sécurisée au serveur…").foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
