import SwiftUI
#if os(iOS)
import VisionKit
#endif

struct OnboardingView: View {
    @Environment(AppModel.self) private var model
    @State private var link = ""
    @State private var scanning = false
    @State private var busy = false

    var body: some View {
        ZStack {
            instaGradient.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 26) {
                    Spacer(minLength: 40)
                    VStack(spacing: 8) {
                        Image(systemName: "photo.stack.fill")
                            .font(.system(size: 54))
                            .foregroundStyle(.white)
                        Text("Ferrite Photos")
                            .font(.custom("Snell Roundhand", size: 50).weight(.bold))
                            .foregroundStyle(.white)
                        Text("Vos souvenirs de vacances, directement depuis votre serveur.\nPrivé, chiffré, sans cloud.")
                            .multilineTextAlignment(.center)
                            .foregroundStyle(.white.opacity(0.9))
                    }

                    VStack(spacing: 14) {
                        #if os(iOS)
                        if DataScannerViewController.isSupported {
                            Button {
                                scanning = true
                            } label: {
                                Label("Scanner le QR code d'invitation", systemImage: "qrcode.viewfinder")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(PrimaryButtonStyle())
                        }
                        #endif

                        HStack {
                            TextField("ferrite://… (lien d'invitation)", text: $link)
                                .textFieldStyle(.plain)
                                .autocorrectionDisabled()
                                #if os(iOS)
                                .textInputAutocapitalization(.never)
                                .keyboardType(.URL)
                                #endif
                                .onSubmit(connect)
                            Button {
                                if let s = Platform.pasteboardString() { link = s }
                            } label: {
                                Image(systemName: "doc.on.clipboard")
                            }
                            .buttonStyle(.plain)
                            .help("Coller")
                        }
                        .padding(14)
                        .background(.white.opacity(0.95), in: RoundedRectangle(cornerRadius: 14))
                        .foregroundStyle(.black)

                        Button(action: connect) {
                            HStack {
                                if busy { ProgressView().tint(.white) }
                                Text("Se connecter").bold()
                            }
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(PrimaryButtonStyle(dark: true))
                        .disabled(link.trimmingCharacters(in: .whitespaces).isEmpty || busy)
                    }
                    .frame(maxWidth: 420)

                    if let e = model.error {
                        ErrorCard(error: e, publicKey: model.publicKey)
                            .frame(maxWidth: 420)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Label("Sur le serveur :", systemImage: "terminal").bold()
                        Text("ferrite-server invite --user moi --share photos")
                            .font(.system(.footnote, design: .monospaced))
                            .textSelection(.enabled)
                        Text("puis scannez le QR code affiché ou collez le lien. L'invitation contient l'empreinte du serveur : personne ne peut s'interposer, même à la première connexion.")
                            .font(.footnote)
                    }
                    .foregroundStyle(.white)
                    .padding()
                    .frame(maxWidth: 420, alignment: .leading)
                    .background(.black.opacity(0.18), in: RoundedRectangle(cornerRadius: 14))
                    Spacer(minLength: 30)
                }
                .padding(.horizontal, 24)
                .frame(maxWidth: .infinity)
            }
        }
        #if os(iOS)
        .sheet(isPresented: $scanning) {
            QRScannerSheet { code in
                scanning = false
                link = code
                connect()
            }
        }
        #endif
    }

    private func connect() {
        guard !busy else { return }
        busy = true
        Task {
            await model.connect(link: link)
            busy = false
        }
    }
}

struct PrimaryButtonStyle: ButtonStyle {
    var dark = false
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.vertical, 14)
            .padding(.horizontal, 18)
            .background(dark ? Color.black.opacity(0.85) : Color.white, in: RoundedRectangle(cornerRadius: 14))
            .foregroundStyle(dark ? Color.white : Color.black)
            .font(.body.weight(.semibold))
            .opacity(configuration.isPressed ? 0.75 : 1)
    }
}

struct ErrorCard: View {
    let error: FerriteError
    let publicKey: String
    @Environment(AppModel.self) private var model
    @State private var confirmNewFingerprint = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            switch error.kind {
            case "fingerprint_mismatch":
                Label("Alerte de sécurité", systemImage: "exclamationmark.shield.fill").font(.headline).foregroundStyle(.red)
                Text(error.message)
                if let exp = error.expected, let got = error.got {
                    Text("Attendue : \(exp)\nReçue : \(got)").font(.system(.caption, design: .monospaced))
                }
                Text("Cet appareil exige l'empreinte enregistrée lors de la première connexion : une nouvelle invitation n'y change rien. Si vous n'avez pas réinstallé le serveur, n'allez pas plus loin.")
                    .font(.footnote)
                // Cas légitime (serveur réinstallé) : un geste délibéré, puis une confirmation.
                if error.got_fingerprint != nil, model.failedLink != nil {
                    Button("J'ai réinstallé le serveur…") { confirmNewFingerprint = true }
                        .buttonStyle(.bordered)
                        .font(.footnote)
                }
            case "denied":
                Label("Accès refusé", systemImage: "lock.fill").font(.headline)
                Text(error.message).font(.footnote)
                Text("Clé de cet appareil :").font(.footnote.bold())
                HStack {
                    Text(error.public_key ?? publicKey)
                        .font(.system(.caption2, design: .monospaced))
                        .lineLimit(2)
                        .textSelection(.enabled)
                    Button { Platform.copy(error.public_key ?? publicKey) } label: { Image(systemName: "doc.on.doc") }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Copier la clé")
                        .help("Copier la clé")
                }
                retryButton
            default:
                Label("Connexion impossible", systemImage: "wifi.exclamationmark").font(.headline)
                Text(error.message).font(.footnote)
                retryButton
            }
        }
        .foregroundStyle(.black)
        .padding()
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.white.opacity(0.95), in: RoundedRectangle(cornerRadius: 14))
        .alert("Faire confiance à la nouvelle empreinte ?", isPresented: $confirmNewFingerprint) {
            Button("Annuler", role: .cancel) {}
            Button("Faire confiance", role: .destructive) {
                Task { await model.acceptNewFingerprint(for: error) }
            }
        } message: {
            Text("""
            Empreinte enregistrée : \(error.expected ?? "?")
            Empreinte reçue : \(error.got ?? "?")

            N'acceptez que si vous avez vous-même réinstallé le serveur (ou changé son certificat) et que l'empreinte reçue est celle qu'affiche « ferrite-server fingerprint » sur le serveur. Sinon, quelqu'un intercepte peut-être la connexion.
            """)
        }
    }

    /// Nouvel essai du serveur enregistré (hors ligne au démarrage, appareil réautorisé…).
    @ViewBuilder private var retryButton: some View {
        if model.canRetry && model.phase == .onboarding {
            Button("Réessayer") { Task { await model.retry() } }
                .buttonStyle(.bordered)
                .font(.footnote)
        }
    }
}

/// Échec d'un nouveau lien alors qu'une session est ouverte : on la garde.
struct ConnectionErrorSheet: View {
    let error: FerriteError
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 16) {
            ErrorCard(error: error, publicKey: model.publicKey)
            if !model.host.isEmpty {
                Text("La connexion à \(model.host) est conservée.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            Button("Fermer") { dismiss() }
                .buttonStyle(.bordered)
        }
        .padding(24)
        .frame(minWidth: 320, maxWidth: 480)
        .background(Color.gray.opacity(0.12))
        .presentationDetents([.medium, .large])
    }
}

/// Première connexion sans invitation : on montre l'empreinte à comparer.
struct TrustSheet: View {
    let request: TrustRequest
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 18) {
            Image(systemName: "checkmark.shield").font(.system(size: 44)).foregroundStyle(.tint)
            Text("Nouveau serveur").font(.title2.bold())
            Text("Première connexion à **\(request.host)**. Vérifiez que cette empreinte est identique à celle affichée par `ferrite-server fingerprint` sur le serveur :")
                .multilineTextAlignment(.center)
            Text(request.short)
                .font(.system(.title3, design: .monospaced).weight(.semibold))
                .multilineTextAlignment(.center)
                .padding()
                .background(Color.gray.opacity(0.12), in: RoundedRectangle(cornerRadius: 12))
                .textSelection(.enabled)
            HStack(spacing: 12) {
                Button("Annuler", role: .cancel) { dismiss() }
                    .buttonStyle(.bordered)
                Button("Elle est identique, faire confiance") {
                    Task { await model.trust(request) }
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(28)
        .frame(minWidth: 320, maxWidth: 480)
        .presentationDetents([.medium])
    }
}

#if os(iOS)
/// Lecture du QR code d'invitation (VisionKit).
struct QRScannerSheet: View {
    let onCode: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            QRScanner(onCode: onCode)
                .ignoresSafeArea()
                .navigationTitle("Scanner l'invitation")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Fermer") { dismiss() } }
                }
        }
    }
}

struct QRScanner: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let vc = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced,
            isHighlightingEnabled: true)
        vc.delegate = context.coordinator
        try? vc.startScanning()
        return vc
    }

    func updateUIViewController(_ vc: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(onCode: onCode) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onCode: (String) -> Void
        private var done = false
        init(onCode: @escaping (String) -> Void) { self.onCode = onCode }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for item in items {
                if case .barcode(let code) = item, let s = code.payloadStringValue, s.hasPrefix("ferrite://"), !done {
                    done = true
                    scanner.stopScanning()
                    onCode(s)
                }
            }
        }
    }
}
#endif
