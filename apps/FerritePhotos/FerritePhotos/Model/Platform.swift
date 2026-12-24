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

    /// Partage un fichier téléchargé (iPhone : feuille de partage ; Mac : copie
    /// dans Téléchargements, montrée dans le Finder).
    @MainActor
    static func share(_ url: URL) throws {
        #if os(iOS)
        let vc = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        guard var top = scene?.keyWindow?.rootViewController else {
            throw FerriteError(kind: "other", message: "Impossible d'ouvrir la feuille de partage.")
        }
        while let presented = top.presentedViewController { top = presented }
        vc.popoverPresentationController?.sourceView = top.view
        vc.popoverPresentationController?.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.maxY - 80, width: 1, height: 1)
        top.present(vc, animated: true)
        #else
        let fm = FileManager.default
        guard let downloads = fm.urls(for: .downloadsDirectory, in: .userDomainMask).first else {
            throw FerriteError(kind: "other", message: "Dossier Téléchargements introuvable.")
        }
        let dest = try copyWithoutOverwriting(url, into: downloads)
        NSWorkspace.shared.activateFileViewerSelecting([dest])
        #endif
    }

    #if os(macOS)
    /// Copie `file` dans `dir` sans jamais écraser un fichier existant :
    /// « IMG_1234.JPG », puis « IMG_1234 (2).JPG »… Un fichier identique déjà
    /// présent (même taille, même contenu) est réutilisé au lieu d'être dupliqué.
    private static func copyWithoutOverwriting(_ file: URL, into dir: URL) throws -> URL {
        let fm = FileManager.default
        let name = file.lastPathComponent
        let base = (name as NSString).deletingPathExtension
        let ext = (name as NSString).pathExtension
        let size = (try? fm.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.uint64Value
        for n in 1...999 {
            let candidate = dir.appendingPathComponent(
                n == 1 ? name : (ext.isEmpty ? "\(base) (\(n))" : "\(base) (\(n)).\(ext)"))
            guard fm.fileExists(atPath: candidate.path) else {
                // copyItem échoue si le nom vient d'être pris : rien n'est écrasé.
                try fm.copyItem(at: file, to: candidate)
                return candidate
            }
            // Comparaison limitée aux fichiers raisonnables : elle lit les deux en entier,
            // sur le thread principal. Au-delà, une copie de plus (clonée sur APFS).
            let existing = (try? fm.attributesOfItem(atPath: candidate.path)[.size] as? NSNumber)?.uint64Value
            if let size, existing == size, size <= 200_000_000,
               fm.contentsEqual(atPath: candidate.path, andPath: file.path) {
                return candidate
            }
        }
        throw FerriteError(kind: "other", message: "Trop de fichiers nommés « \(name) » dans Téléchargements.")
    }
    #endif
}

/// Dégradé façon Instagram (anneaux des stories, écran d'accueil).
let instaGradient = LinearGradient(
    colors: [Color(red: 0.98, green: 0.80, blue: 0.29), Color(red: 0.96, green: 0.45, blue: 0.20),
             Color(red: 0.86, green: 0.17, blue: 0.47), Color(red: 0.55, green: 0.20, blue: 0.75)],
    startPoint: .bottomLeading, endPoint: .topTrailing)
