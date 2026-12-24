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
    @Environment(\.scenePhase) private var scenePhase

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
        // Lien ferrite:// venu d'une autre app alors qu'un serveur est configuré :
        // on ne le suit qu'après confirmation.
        .alert("Changer de serveur ?",
               isPresented: Binding(get: { model.linkRequest != nil }, set: { if !$0 { model.linkRequest = nil } }),
               presenting: model.linkRequest) { req in
            Button("Annuler", role: .cancel) {}
            Button("Remplacer") { Task { await model.confirm(req) } }
        } message: { req in
            Text(req.currentHost == req.newHost
                 ? "Un lien ouvert depuis une autre app veut remplacer la connexion à \(req.currentHost). Continuer seulement si vous l'attendiez."
                 : "Remplacer \(req.currentHost) par \(req.newHost) ? Ce lien a été ouvert depuis une autre app : continuez seulement si vous l'attendiez.")
        }
        // Retour au premier plan : reconnexion après un démarrage hors ligne ou une veille.
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { Task { await model.sceneBecameActive() } }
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
