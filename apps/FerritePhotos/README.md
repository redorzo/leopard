# Ferrite Photos

Tes souvenirs de vacances, façon Instagram, directement depuis ton serveur Ferrite.
Une seule app SwiftUI pour **iPhone (iOS 17+)** et **Mac (macOS 14+)**.

- **Fil** : un « post » par voyage, avec carrousel, lieu (déduit du GPS des photos), double-tap ❤️ et partage.
- **Stories** : « Il y a 4 ans aujourd'hui… », puis un rond par voyage. Défilement auto, appui long pour mettre en pause.
- **Explorer** : toutes les photos et vidéos par mois, avec un filtre Photos / Vidéos.
- **Favoris**, **Profil** (statistiques, grille des voyages, carte des lieux, sécurité, cache).
- **Visionneuse** : zoom par pincement, glisser pour fermer, infos EXIF, vidéos en boucle, flèches du clavier sur Mac.

Les voyages sont les dossiers de premier niveau du partage (`2024-08 San Francisco/…`). Si les photos sont toutes à la racine, l'app les regroupe automatiquement dès qu'il y a plus de 48 h d'écart entre deux prises de vue.

## Comment ça marche

```
iPhone / Mac ── SwiftUI ── FerriteKit.xcframework (Rust : ferrite-ffi → ferrite-net)
                                   │  QUIC + TLS 1.3, serveur épinglé, clé d'appareil Ed25519
                                   ▼
                          ferrite-server  ── index des médias (dates EXIF, GPS, vidéos)
                                          ── miniatures générées et mises en cache côté serveur
```

Il n'y a ni cloud ni compte : l'app ne parle qu'à ton serveur. Les miniatures (≈ 20 à 30 Ko) sont produites par le serveur. L'original n'est téléchargé que pour une vidéo ou un partage, et son intégrité est vérifiée par BLAKE3.

## 1. Préparer le serveur

Sur la machine qui contient les photos :

```bash
cargo build --release -p ferrite-server
```

```bash
./target/release/ferrite-server init --share photos=/chemin/vers/Photos --public-host photos.mondomaine.fr
```

```bash
./target/release/ferrite-server run
```

Pour un accès depuis l'extérieur, redirige le port **UDP 7744** de ta box vers ce serveur. Seul QUIC est exposé : pas de SMB, pas de HTTP.

Miniatures : le serveur décode lui-même les formats courants dans un processus à part à mémoire bornée (un fichier piégé ne peut ni le faire planter ni épuiser sa mémoire). En Rust : JPEG, PNG, GIF, WebP, TIFF et l'aperçu intégré aux RAW (DNG, CR2, NEF, ARW, RW2, RAF…). Avec la bibliothèque de décodage de ffmpeg (libavcodec) ou libde265, chargées si elles sont présentes : les HEIC et AVIF, et la première image des vidéos MP4, MOV, M4V, 3GP et AVI (HEVC 10 bits des iPhone, H.264, ProRes, AV1, VP9, MPEG-4, H.263, Motion JPEG), sans lancer ffmpeg. Sur un NAS, c'est 2 à 7 fois plus rapide que les outils externes pour la grille, et jusqu'à 14 fois pour le fil et la visionneuse. Le reste passe par des outils externes : sur macOS `sips` et `qlmanage` (déjà installés) ; sur Linux, installe ImageMagick et `ffmpeg` (`sudo apt install imagemagick ffmpeg`), qui apportent aussi libavcodec et libde265, pour les MKV, MTS, images transparentes et cas rares (JPEG CMJN…). Les miniatures sont mises en cache dans le dossier du serveur, plafonné à 5 Go par défaut. Les plus anciennes sont supprimées au-delà : règle `thumb_cache_mb` dans `config.toml`.

Dès son démarrage, le serveur indexe les photos et vidéos de chaque partage, puis prépare leurs miniatures, des plus récentes aux plus anciennes. Il fait de même dès que l'app affiche un dossier. Ce travail tourne en tâche de fond, à basse priorité (processeur et disque), et ne passe jamais devant une demande de l'app. Mesuré sur un NAS à disques durs avec 52 000 photos et vidéos : index prêt en 1 min 30 s, puis la liste complète arrive en moins d'une seconde et chaque miniature en un aller-retour réseau. Pour désactiver la préparation au démarrage : `prepare_on_start = false` dans `config.toml`.

## 2. Compiler l'app

Prérequis : Xcode et `rustup`, avec les cibles iOS :

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

Compiler la partie Rust (iPhone, simulateur et Mac, environ 2 min la première fois) :

```bash
./apps/FerritePhotos/build-rust.sh
```

Puis ouvrir le projet :

```bash
open apps/FerritePhotos/FerritePhotos.xcodeproj
```

- **Mac** : choisis la destination « My Mac », puis ⌘R.
- **iPhone** : branche-le, puis dans *Signing & Capabilities* choisis ton équipe (un identifiant Apple gratuit suffit : l'app reste alors valable 7 jours, il faut la relancer depuis Xcode ensuite). Si l'identifiant `fr.ferrite.photos` est déjà pris, change-le. Choisis l'iPhone comme destination, puis ⌘R. Au premier lancement, autorise le développeur dans *Réglages → Général → VPN et gestion de l'appareil*.

Relance `build-rust.sh` après chaque modification du code Rust (`crates/ferrite-net`, `crates/ferrite-ffi`).

## 3. Connecter un appareil

Sur le serveur :

```bash
./target/release/ferrite-server invite --user maxime --share photos:ro
```

La commande affiche un **QR code** et un lien `ferrite://…`. Ensuite :

- **iPhone** : « Scanner le QR code d'invitation » dans l'app (ou vise le QR avec l'appareil photo de l'iPhone) ;
- **Mac** : colle le lien dans l'app, ou ouvre-le (`open "ferrite://…"`).

L'invitation sert une seule fois et expire au bout de 24 h. L'empreinte du serveur est incluse dans le lien : l'app la vérifie avant même de s'authentifier. Après cette première connexion, l'appareil est enregistré par sa clé, et l'app se reconnecte toute seule.

Si un serveur est déjà configuré, l'app demande confirmation avant de suivre un lien `ferrite://` ouvert depuis une autre app. Une fois épinglée, l'empreinte d'un serveur n'est jamais remplacée par celle d'un lien.

Révoquer un appareil perdu (effet immédiat, même sur une session ouverte) :

```bash
./target/release/ferrite-server user list
```

```bash
./target/release/ferrite-server user revoke-key <début-de-la-clé>
```

## En cas de souci

| Message dans l'app | Cause | Que faire |
|---|---|---|
| « Nouveau serveur » + empreinte | lien sans empreinte | compare avec `ferrite-server fingerprint`, puis accepte |
| « Alerte de sécurité » (empreinte attendue / reçue) | certificat différent : autre serveur, réinstallation, ou interception | ne continue pas tant que ce n'est pas expliqué. Après une réinstallation (une nouvelle invitation ne suffit pas) : « J'ai réinstallé le serveur… », compare l'empreinte reçue avec `ferrite-server fingerprint`, puis confirme |
| « Accès refusé » + clé de l'appareil | appareil inconnu ou révoqué | nouvelle invitation, ou `ferrite-server user add maxime --key <clé> --share photos:ro` |
| « Connexion impossible » depuis l'extérieur | port fermé | ouvre l'**UDP** 7744 (pas TCP) |

## Limites connues

- Une vidéo est téléchargée en entier avant d'être lue (pas de streaming progressif). C'est rapide sur le réseau local, plus long en 4G pour une grosse vidéo.
- Il faut ouvrir l'app pour qu'elle se mette à jour : pas de synchronisation en arrière-plan ni de notification « souvenir du jour ».
- L'identifiant d'app et la signature sont à régler soi-même dans Xcode. Aucun build signé n'est fourni.
