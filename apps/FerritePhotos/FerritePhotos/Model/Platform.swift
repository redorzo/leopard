import SwiftUI
#if os(iOS)
import UIKit
typealias PlatformImage = UIImage
#else
import AppKit
typealias PlatformImage = NSImage
#endif

extension Image {
    init(platformImage: PlatformImage) {
        #if os(iOS)
        self.init(uiImage: platformImage)
        #else
        self.init(nsImage: platformImage)
        #endif
    }
}

enum Platform {
    static var deviceName: String {
        #if os(iOS)
        UIDevice.current.name
        #else
        Host.current().localizedName ?? "Mac"
        #endif
    }

    static func copy(_ text: String) {
        #if os(iOS)
        UIPasteboard.general.string = text
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }

    static func pasteboardString() -> String? {
        #if os(iOS)
        UIPasteboard.general.string
        #else
        NSPasteboard.general.string(forType: .string)
        #endif
    }

    /// Décode une image depuis le disque, prête à l'affichage (hors thread principal).
    static func loadImage(at url: URL) -> PlatformImage? {
        #if os(iOS)
        guard let img = UIImage(contentsOfFile: url.path) else { return nil }
        return img.preparingForDisplay() ?? img
        #else
        return NSImage(contentsOf: url)
        #endif
    }

    /// Partage / enregistre un fichier téléchargé.
    @MainActor
    static func share(_ url: URL) {
        #if os(iOS)
        let vc = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        guard var top = scene?.keyWindow?.rootViewController else { return }
        while let presented = top.presentedViewController { top = presented }
        vc.popoverPresentationController?.sourceView = top.view
        vc.popoverPresentationController?.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.maxY - 80, width: 1, height: 1)
        top.present(vc, animated: true)
        #else
        let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first!
        let dest = downloads.appendingPathComponent(url.lastPathComponent)
        try? FileManager.default.removeItem(at: dest)
        try? FileManager.default.copyItem(at: url, to: dest)
        NSWorkspace.shared.activateFileViewerSelecting([dest])
        #endif
    }
}

/// Dégradé façon Instagram (anneaux des stories, écran d'accueil).
let instaGradient = LinearGradient(
    colors: [Color(red: 0.98, green: 0.80, blue: 0.29), Color(red: 0.96, green: 0.45, blue: 0.20),
             Color(red: 0.86, green: 0.17, blue: 0.47), Color(red: 0.55, green: 0.20, blue: 0.75)],
    startPoint: .bottomLeading, endPoint: .topTrailing)
