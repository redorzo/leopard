# Ferrite

**Un Finder en mieux pour macOS, écrit en Rust, pensé pour copier vite sur le réseau, avec son propre serveur de fichiers sécurisé, publiable sur Internet.**

Ferrite, c'est quatre morceaux qui partagent le même moteur :

| | Quoi | Où |
|---|---|---|
| **Ferrite.app** | Gestionnaire de fichiers macOS en double panneau, local et distant | `crates/ferrite-app` |
| **ferrite-server** | Serveur de fichiers QUIC + TLS 1.3, sans mot de passe, à la place de Samba | `crates/ferrite-server` |
| **ferrite** | Outil en ligne de commande : `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | App iPhone et Mac « à la Instagram » pour revoir ses souvenirs depuis le serveur | `apps/FerritePhotos` |

---

## Démarrage rapide

Prérequis : macOS 12 ou plus récent, [Rust](https://rustup.rs) 1.85 ou plus récent (édition 2024), outils en ligne de commande Xcode (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Ce script compile en mode release (LTO) et produit :

- `dist/Ferrite.app` : l'app, signée ad hoc, à glisser dans `/Applications` ;
- `dist/ferrite-server` : le serveur ;
- `dist/ferrite` : la CLI.

Pour itérer plus vite pendant le développement : `PROFILE=debug scripts/bundle-macos.sh`, ou `cargo run -p ferrite-app`.

### Monter un serveur en 3 commandes

Sur la machine qui contient les fichiers (Mac, NAS Linux, VPS…) :

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user maxime --share '*'
```

```bash
ferrite-server run
```

`invite` affiche un lien `ferrite://hôte:7744?fp=…&invite=…` (et un QR code pour l'iPhone). Dans Ferrite.app : **Se connecter…** → coller le lien. Le lien contient l'empreinte du serveur, ce qui authentifie le serveur dès la première connexion, et une invitation à usage unique qui enregistre la clé de l'appareil. Ensuite, plus besoin de rien : l'appareil est reconnu à chaque connexion.

On peut aussi ouvrir l'app directement sur un dossier ou un serveur, un argument par panneau :

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## L'app Ferrite

Ferrite ressemble au Finder : barre latérale (Favoris, Emplacements, Serveurs Ferrite), barre d'outils unifiée avec les feux tricolores, vraies icônes du système (dossiers spéciaux, apps, types de fichiers), noms localisés, colonnes Nom / Date de modification / Taille / Type, barre du chemin et barre d'état, présentation par liste ou par icônes (⌘1 / ⌘2), thème clair ou sombre selon le système, couleur d'accentuation de macOS. Ce qu'il fait en plus :

- **Double panneau** (désactivable) : une copie, c'est F5. Un déplacement, F6. Glisser-déposer entre les panneaux, vers la barre latérale ou depuis le Finder.
- **Local et distant dans la même interface** : un partage du serveur se parcourt comme un dossier. Copier du Mac vers le serveur, du serveur vers le Mac, déplacer, renommer, supprimer, créer des dossiers.
- **File de transferts** : débit en direct, temps restant, fichiers ignorés, erreurs détaillées, annulation. Les fichiers identiques déjà présents à l'arrivée sont reconnus et ignorés.
- **Listing instantané** : `getattrlistbulk` (un seul appel système pour des centaines d'entrées), liste virtualisée (100 000 fichiers ne ralentissent pas l'affichage), tri naturel (« photo 2 » avant « photo 10 »).
- **Recherche** : le champ « Rechercher » de la barre d'outils filtre à la frappe ; **Entrée** cherche dans tous les sous-dossiers, en local comme sur le serveur. Taper un chemin (`/…` ou `~/…`) puis Entrée y va directement.
- **Coup d'œil** (Espace), ouverture d'un fichier distant (téléchargé dans le cache puis ouvert), Corbeille pour le local, volumes et disques externes dans la barre latérale.
- **Conflits** : « garder les deux » intelligent (les fichiers identiques sont ignorés, les autres renommés « nom 2 »), remplacer, ou ignorer. Réglable dans **Réglages**, avec le parallélisme, la compression et la reprise.

### Raccourcis

| Touche | Action |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Se déplacer (⇧ pour étendre la sélection) |
| Entrée, ⌘↓ | Ouvrir |
| ⌘↑, ⌫ | Dossier parent |
| ⌘[ ⌘] | Précédent / suivant |
| Tab | Changer de panneau |
| Espace | Coup d'œil |
| ⌘C ⌘X ⌘V, ⌥⌘V | Copier, couper, coller, déplacer ici |
| F5 / F6 | Copier / déplacer vers l'autre panneau |
| F2 | Renommer |
| ⇧⌘N | Nouveau dossier |
| ⌘⌫ | Mettre à la corbeille (supprimer sur un serveur, avec confirmation) |
| ⌘F, ⇧⌘G | Rechercher / aller au dossier |
| ⌘1 / ⌘2 | Présentation par icônes / par liste |
| ⌘R | Actualiser |
| ⇧⌘. | Afficher les fichiers cachés |
| lettres | Sauter au fichier qui commence ainsi |

Les mêmes actions sont dans le menu contextuel (clic droit) et dans le menu « … » de la barre d'outils.

---

## Architecture

```
crates/
  ferrite-core    Moteur local : listing getattrlistbulk, copie parallèle (clonefile APFS,
                  copyfile, fichiers creux), écriture atomique, progression partagée
  ferrite-net     Protocole : QUIC (quinn) + TLS 1.3 (rustls), identité Ed25519, invitations,
                  transferts parallèles, zstd adaptatif, reprise, vérification BLAKE3
  ferrite-server  Serveur : partages confinés (cap-std), utilisateurs et appareils,
                  anti-bruteforce, journal d'audit, index et miniatures de photos/vidéos
  ferrite-cli     Binaire « ferrite »
  ferrite-app     Ferrite.app (egui/eframe, rendu GPU wgpu, runtime tokio)
  ferrite-ffi     Pont C pour l'app Swift Ferrite Photos
apps/FerritePhotos  App SwiftUI iPhone/Mac
deploy/            Services launchd (macOS) et systemd (Linux)
scripts/           Construction de Ferrite.app
```

L'interface ne bloque jamais : tout ce qui touche au disque ou au réseau tourne sur un runtime tokio à part, et revient à l'interface par un canal.

---

## Pourquoi c'est plus rapide que le Finder et SMB

**En local**

- Copie sur le même volume APFS : **clonage** (`clonefile`) au lieu d'une recopie. Instantané quelle que soit la taille, et aucun octet en plus sur le disque.
- Plusieurs fichiers copiés **en parallèle** (8 fils par défaut) : énorme gain sur les SSD et les milliers de petits fichiers, là où le Finder copie surtout en série.
- Les zones vides des images disque et des machines virtuelles restent des **trous** (fichiers creux) au lieu d'être écrites.
- Listing en un appel système par lot (`getattrlistbulk`) au lieu de `readdir` puis un `stat` par fichier.

**Sur le réseau**

- **QUIC** (UDP) : chaque fichier voyage sur son propre flux. Des dizaines de fichiers sont en vol en même temps, ce qui masque la latence. SMB, lui, enchaîne des allers-retours requête par requête : à 30 ms de ping, ça s'effondre avec beaucoup de petits fichiers.
- Contrôle de congestion **BBR** et grandes fenêtres : plein débit même en Wi-Fi, en 4G ou sur une longue distance, sans s'effondrer au premier paquet perdu.
- Envoi groupé des paquets UDP sur macOS (`sendmsg_x`/`recvmsg_x`) pour le serveur et la CLI.
- Compression **zstd adaptative** : activée pour ce qui se compresse (texte, journaux, code), coupée automatiquement pour les photos, vidéos et archives.
- **Transfert différentiel** : quand une version du fichier existe déjà de l'autre côté (machine virtuelle, base de données, catalogue photo, archive retouchée…), seules ses parties modifiées voyagent. Les deux côtés découpent le fichier selon son contenu (FastCDC) : une insertion au début ne décale pas tout. Automatique à partir de 4 Mio, en envoi comme en réception, y compris quand l'ancienne version est gardée à côté de la nouvelle.
- **RAM et SSD comme tampons** côté serveur : jusqu'à 512 Mo reçus en avance quand le disque est occupé, publication des gros fichiers remplacés sans attendre le disque, et cache des découpages sur SSD (voir « Mettre le serveur sur Internet »). Sur un NAS à disques durs, une réception différentielle de 4,3 Go ne lit que les 0,4 Go modifiés.
- **Reprise** des transferts interrompus, et vérification d'intégrité **BLAKE3** de chaque fichier complet.
- Écriture dans un fichier partiel caché, publié par un renommage atomique : jamais de fichier à moitié copié qui ressemble à un vrai.

---

## Sécurité : pourquoi on peut le mettre sur Internet (et pas Samba)

| | Samba / SMB | Ferrite |
|---|---|---|
| Exposition | TCP 445 (+137-139), à ne **jamais** ouvrir sur Internet | Un seul port **UDP 7744**, conçu pour être public |
| Chiffrement | Optionnel selon la version et la config | **TLS 1.3 obligatoire**, échange de clés hybride post-quantique (X25519 + ML-KEM-768) |
| Identité du serveur | Rarement vérifiée | Certificat **épinglé par empreinte**, fournie dans le lien d'invitation. Alerte bloquante si elle change |
| Authentification | Mot de passe (NTLM : attaques hors ligne, relais) | **Aucun mot de passe** : une clé Ed25519 par appareil, signature liée au canal TLS (un intermédiaire ne peut pas la rejouer) |
| Ajouter un appareil | Créer un compte, transmettre un mot de passe | **Invitation** à usage unique, expirante, stockée hachée |
| Force brute | Rien par défaut (fail2ban à ajouter) | Bannissement automatique par IP (par /64 en IPv6), plafonds de connexions et de poignées de main par préfixe, validation d'adresse QUIC contre l'usurpation et l'amplification |
| Confinement | Liens symboliques et « wide links » selon la config | Chaque partage est un **bac à sable** (`cap-std`) : `..`, chemins absolus et liens qui sortent du partage sont refusés |
| Révocation | Changer le mot de passe | **Instantanée**, sessions ouvertes comprises (`ferrite-server user revoke-key`) |
| Droits | Par partage / ACL | Par utilisateur et par partage, lecture seule ou lecture-écriture |
| Code | C, long historique de failles critiques | Rust, protocole et cryptographie en Rust (rustls, aws-lc-rs) |

Tout est journalisé : connexions, refus, bannissements, opérations d'écriture.

Si un appareil inconnu se connecte sans invitation, l'app affiche sa clé publique à transmettre à l'administrateur, qui l'autorise avec `ferrite-server user add`.

---

## Mettre le serveur sur Internet

1. **Port** : rediriger le port **UDP 7744** de la box vers le serveur (en IPv6, ouvrir simplement le pare-feu pour ce port). Inutile d'ouvrir un port TCP.
2. **Nom public** : `ferrite-server init --public-host fichiers.mondomaine.fr`, ou `public_host = "…"` dans `config.toml`, pour que les liens d'invitation contiennent la bonne adresse. Un DNS dynamique suffit.
3. **Derrière un CGNAT** (fréquent en 4G et chez certains opérateurs fibre) : passer par Tailscale/WireGuard, ou un petit VPS.
4. **Vérifier l'empreinte** : `ferrite-server fingerprint` sur le serveur doit correspondre à ce qu'affiche le client.

Réglages utiles dans `~/.ferrite-server/config.toml` : `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache des découpages pour le transfert différentiel, 1 Go par défaut, 0 pour le désactiver), `signature_precompute_mb` (taille à partir de laquelle un fichier reçu est découpé d'avance, 64 Mo par défaut), `verify_writes` (relecture depuis le disque des fichiers reçus, activée par défaut).

**RAM et SSD comme tampons.** Placez le dossier du serveur (`~/.ferrite-server`) sur un SSD, même si les partages sont sur des disques durs :

- **RAM** : un fichier reçu est écrit en mémoire à la vitesse du réseau, et le disque le rattrape en parallèle. Sous Linux, un gros fichier qui en remplace un autre est publié sans attendre le disque : ext4, lui, attendrait que tout soit écrit (8 s pour 2 Go sur un disque dur). L'ancienne version reste cachée à côté jusqu'à ce que la nouvelle soit réellement écrite, et un journal sur le SSD note chaque publication en attente. Après une coupure de courant, chaque fichier remplacé est soit la nouvelle version vérifiée, soit la précédente, jamais un mélange. Avec `fsync = true`, le serveur attend au contraire que chaque fichier soit sur le disque avant de confirmer.
- **SSD** : le découpage des gros fichiers (transfert différentiel) y est gardé, calculé juste après leur réception, pendant qu'ils sont encore en RAM. Un nouvel envoi différentiel ne relit alors rien sur le disque dur, et une réception différentielle n'y lit que les parties modifiées.

**Machine instable ou sans mémoire ECC.** Ferrite est fait pour survivre à un serveur qui plante :

- **Reprise automatique** : si le serveur redémarre en pleine copie (plantage, coupure, mise à jour), le client attend son retour jusqu'à 15 minutes, se reconnecte avec la même empreinte et la même clé, puis reprend chaque fichier là où il s'était arrêté. Un serveur muet est détecté en 30 s. Dans l'app, la prochaine action se reconnecte seule.
- **Erreurs de mémoire vive** : chaque fichier reçu est vérifié de bout en bout (BLAKE3). Sous Linux, il est en plus relu depuis le disque une fois écrit (à partir de 256 Kio, en tâche de fond à basse priorité) : un bit de RAM qui aurait basculé avant l'écriture est détecté, la version abîmée est mise de côté sous `nom.ferrite-corrompu` et l'ancienne version remise en place quand elle existe encore. Le journal du serveur le signale en erreur.
- **Mémoire** : les tampons sont calés sur la RAM réellement disponible (machine ou limite systemd/Docker), les outils de miniatures ont un plafond de mémoire, et les tâches de fond se mettent en pause quand la machine passe sous 5 % de mémoire libre.
- **Chien de garde** : avec l'unité systemd fournie, un serveur figé est relancé au bout d'une minute, un serveur arrêté est toujours relancé, Ferrite ne peut pas prendre plus de la moitié de la RAM et le noyau le sacrifie en dernier si la machine en manque.

Rien de tout cela ne remplace de la mémoire ECC sur un serveur qui garde des données importantes.

Gérer le serveur :

```
ferrite-server invite --user NOM --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Lancer le serveur au démarrage

- **macOS** : `deploy/install-macos.sh` installe et démarre un agent launchd `fr.ferrite.server` (redémarrage automatique, journal dans `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` le retire. Pour des partages dans Documents, Photos ou sur un disque externe, autoriser `ferrite-server` dans **Réglages Système → Confidentialité et sécurité → Accès complet au disque**.
- **Linux** : `deploy/ferrite-server.service`, une unité systemd durcie (utilisateur dédié, système en lecture seule, aucune capacité, filtrage des appels système) avec redémarrage systématique, chien de garde et plafond mémoire. Les instructions sont en tête du fichier. Penser à lister les dossiers partagés dans `ReadWritePaths`.

---

## La CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # première connexion
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/vacances.mov ferrite://nas.local/photos/2025/
ferrite cp ~/gros-dossier /Volumes/Backup/                  # copie locale parallèle + clonage APFS
ferrite key                                                 # clé publique de cet appareil
```

L'app et la CLI partagent la même identité et les mêmes serveurs connus (`~/Library/Application Support/Ferrite` ; la variable `FERRITE_CLIENT_DIR` permet d'en utiliser une autre).

---

## Ferrite Photos

L'app iPhone et Mac pour parcourir ses photos et vidéos de vacances depuis le serveur, façon Instagram : fil par voyage, stories « il y a 4 ans aujourd'hui », exploration par mois, favoris, carte des lieux. Les miniatures sont générées et mises en cache par le serveur, l'original n'est téléchargé que pour une vidéo ou un partage.

Tout est expliqué dans [apps/FerritePhotos/README.md](apps/FerritePhotos/README.md).

---

## Tests

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Les tests de bout en bout (`crates/ferrite-server/tests/e2e.rs`) lancent un vrai serveur et vérifient notamment : détection d'un serveur usurpé, invitation à usage unique, refus des `..` et des liens symboliques qui sortent d'un partage, transferts parallèles dans les deux sens, reprise, partage en lecture seule, révocation instantanée, transfert différentiel dans les deux sens, publication rapide, cache des découpages, et serveur redémarré en pleine copie (envoi et téléchargement reprennent seuls, progression exacte). Des tests unitaires rejouent chaque état possible après une coupure de courant pendant une publication, et la mise de côté d'un fichier abîmé sur le disque.

---

## Limites actuelles et suite

- **Pas de montage dans le Finder** : Ferrite n'est pas un système de fichiers. Les autres apps n'ouvrent pas directement un fichier du serveur (Ferrite le télécharge dans son cache d'abord). Prochaine étape possible : une extension File Provider.
- **Pas de surveillance en direct** : un dossier local se rafraîchit au retour dans l'app, après chaque opération et avec ⌘R (pas encore de FSEvents).
- **Copie serveur → serveur** non gérée (passer par le Mac).
- **Glisser depuis Ferrite vers le Finder** non géré (l'inverse fonctionne).
- Pas de client Windows ou Linux graphique (la CLI et le serveur fonctionnent sous Linux).
- Signature ad hoc uniquement : sur un autre Mac, ouvrir l'app la première fois par clic droit → Ouvrir, ou signer avec un certificat Developer ID et notariser.

## Licence

MIT ou Apache-2.0, au choix.
