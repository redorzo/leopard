//! Test de bout en bout : vrai serveur QUIC sur 127.0.0.1, vrai client.

use ferrite_core::Progress;
use ferrite_net::client::{ConnectError, part_path};
use ferrite_net::proto::{ErrorCode, RemoteError, WriteMode};
use ferrite_net::transfer::{self, TransferOptions};
use ferrite_net::{Client, Fingerprint, Identity};
use ferrite_server::config::{Config, ShareConfig};
use ferrite_server::users::{self, Access};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ferrite-e2e-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::canonicalize(&d).unwrap()
}

fn pseudo_random(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn code(e: &anyhow::Error) -> Option<ErrorCode> {
    e.downcast_ref::<RemoteError>().map(|r| r.code)
}

fn same_tree(a: &Path, b: &Path) {
    for entry in fs::read_dir(a).unwrap() {
        let entry = entry.unwrap();
        let pa = entry.path();
        let pb = b.join(entry.file_name());
        if pa.is_dir() {
            same_tree(&pa, &pb);
        } else {
            assert_eq!(fs::read(&pa).unwrap(), fs::read(&pb).unwrap_or_default(), "contenu différent : {}", pb.display());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_to_end() {
    let base = tmp("main");
    let data_dir = base.join("server");
    let share_dir = base.join("share");
    let ro_dir = base.join("ro");
    let outside = base.join("secret");
    fs::create_dir_all(share_dir.join("docs/sous")).unwrap();
    fs::create_dir_all(&ro_dir).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("motdepasse.txt"), b"top secret").unwrap();
    fs::write(share_dir.join("docs/a.txt"), b"bonjour Ferrite").unwrap();
    fs::write(share_dir.join("docs/sous/texte.log"), "ligne de journal compressible\n".repeat(200_000)).unwrap();
    fs::write(share_dir.join("docs/aleatoire.bin"), pseudo_random(3_500_000, 42)).unwrap();
    fs::write(ro_dir.join("lisez-moi.txt"), b"lecture seule").unwrap();
    // Lien symbolique malveillant vers l'extérieur du partage.
    std::os::unix::fs::symlink(&outside, share_dir.join("evasion")).unwrap();

    let cfg = Config {
        listen: "127.0.0.1:0".into(),
        server_name: "test".into(),
        require_address_validation: true,
        shares: vec![
            ShareConfig { name: "data".into(), path: share_dir.clone(), read_only: false },
            ShareConfig { name: "ro".into(), path: ro_dir.clone(), read_only: true },
        ],
        ..Config::default()
    };
    let running = ferrite_server::start(cfg, &data_dir).await.unwrap();
    let host = running.local_addr.to_string();
    let fp = running.fingerprint;

    // Invitation pour « alice ».
    let users_path = data_dir.join("users.toml");
    let mut file = users::load_file(&users_path).unwrap();
    let mut access = BTreeMap::new();
    access.insert("*".to_string(), Access::Rw);
    let token = users::create_invite(&mut file, "alice", access, 3600, 1);
    users::save_file(&users_path, &file).unwrap();

    let id = Identity::generate().unwrap();

    // 1. Mauvaise empreinte → refus net (anti-MITM).
    match Client::connect(&host, Some(Fingerprint([0; 32])), &id, None, "test").await {
        Err(ConnectError::FingerprintMismatch { got, .. }) => assert_eq!(got, fp),
        other => panic!("attendu FingerprintMismatch, obtenu {:?}", other.err()),
    }
    // 2. Pas d'empreinte → serveur inconnu, empreinte proposée.
    match Client::connect(&host, None, &id, None, "test").await {
        Err(ConnectError::UnknownServer(got)) => assert_eq!(got, fp),
        other => panic!("attendu UnknownServer, obtenu {:?}", other.err()),
    }
    assert_eq!(Client::probe(&host).await.unwrap(), fp);
    // 3. Clé inconnue → refus.
    assert!(matches!(Client::connect(&host, Some(fp), &id, None, "test").await, Err(ConnectError::Denied(_))));
    // 4. Mauvaise invitation → refus.
    assert!(matches!(Client::connect(&host, Some(fp), &id, Some("faux"), "test").await, Err(ConnectError::Denied(_))));
    // 5. Bonne invitation → accès, et la clé est enregistrée.
    let client = Arc::new(Client::connect(&host, Some(fp), &id, Some(&token), "Mac de test").await.unwrap());
    assert_eq!(client.user, "alice");
    let names: Vec<_> = client.shares.iter().map(|s| (s.name.as_str(), s.writable)).collect();
    assert_eq!(names, vec![("data", true), ("ro", false)]);
    // 6. L'invitation est à usage unique.
    let id2 = Identity::generate().unwrap();
    assert!(matches!(Client::connect(&host, Some(fp), &id2, Some(&token), "x").await, Err(ConnectError::Denied(_))));

    // Listing, stat, parcours.
    let mut root = client.list("data", "").await.unwrap();
    root.sort_by(|a, b| a.name.cmp(&b.name));
    // Régression : un second listing de la racine ne doit pas revenir vide.
    assert_eq!(client.list("data", "").await.unwrap().len(), root.len());
    assert_eq!(root.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["docs", "evasion"]);
    assert_eq!(client.stat("data", "docs/a.txt").await.unwrap().size, 15);
    let walk = client.walk("data", "docs").await.unwrap();
    assert!(walk.iter().any(|e| e.name == "sous/texte.log"));

    // Sécurité des chemins.
    let e = client.list("data", "../").await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::InvalidPath));
    let e = client.list("data", "evasion").await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::PermissionDenied), "le lien vers l'extérieur doit être bloqué : {e}");
    let dl = tmp("dl");
    let p = Arc::new(Progress::new());
    let e = client.download_file("data", "evasion/motdepasse.txt", &dl.join("x"), false, false, &p, None).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::PermissionDenied));
    assert!(!dl.join("x").exists());
    let e = client.list("partage-inexistant", "").await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::NotFound));

    // Téléchargement d'une arborescence (parallèle, compression auto).
    let p = Arc::new(Progress::new());
    transfer::download(client.clone(), "data".into(), vec!["docs".into()], dl.clone(), TransferOptions::default(), false, p.clone())
        .await
        .unwrap();
    assert_eq!(p.errors(), Vec::<String>::new());
    same_tree(&share_dir.join("docs"), &dl.join("docs"));

    // Second téléchargement : tout est identique → ignoré.
    let p = Arc::new(Progress::new());
    transfer::download(client.clone(), "data".into(), vec!["docs".into()], dl.clone(), TransferOptions::default(), false, p.clone())
        .await
        .unwrap();
    assert_eq!(p.skipped_files.load(std::sync::atomic::Ordering::Relaxed), 3);

    // Reprise : un fichier partiel contenant la première moitié.
    let big = fs::read(share_dir.join("docs/aleatoire.bin")).unwrap();
    let resumed = dl.join("reprise.bin");
    fs::write(part_path(&resumed), &big[..big.len() / 2]).unwrap();
    let p = Arc::new(Progress::new());
    client.download_file("data", "docs/aleatoire.bin", &resumed, true, true, &p, None).await.unwrap();
    assert_eq!(fs::read(&resumed).unwrap(), big);
    assert!(!part_path(&resumed).exists());

    // Envoi d'une arborescence.
    let up = tmp("up");
    fs::create_dir_all(up.join("projet/src/vide")).unwrap();
    fs::write(up.join("projet/src/main.rs"), "fn main() { println!(\"salut\"); }\n".repeat(1000)).unwrap();
    fs::write(up.join("projet/photo.jpg"), pseudo_random(1_200_000, 7)).unwrap();
    client.mkdir("data", "uploads").await.unwrap();
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![up.join("projet")], "data".into(), "uploads".into(), TransferOptions::default(), false, p.clone())
        .await
        .unwrap();
    assert_eq!(p.errors(), Vec::<String>::new());
    same_tree(&up.join("projet"), &share_dir.join("uploads/projet"));
    assert!(share_dir.join("uploads/projet/src/vide").is_dir());
    // Les dates sont conservées.
    let m1 = fs::metadata(up.join("projet/photo.jpg")).unwrap().modified().unwrap();
    let m2 = fs::metadata(share_dir.join("uploads/projet/photo.jpg")).unwrap().modified().unwrap();
    assert_eq!(
        m1.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        m2.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
    );

    // Conflit : fichier modifié → « garder les deux ».
    fs::write(up.join("projet/src/main.rs"), b"fn main() {}").unwrap();
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![up.join("projet")], "data".into(), "uploads".into(), TransferOptions::default(), false, p.clone())
        .await
        .unwrap();
    assert_eq!(fs::read(share_dir.join("uploads/projet/src/main 2.rs")).unwrap(), b"fn main() {}");

    // Écriture interdite dans le partage en lecture seule, et noms réservés refusés.
    let e = client.upload_file(&up.join("projet/photo.jpg"), "ro", "x.jpg", WriteMode::CreateNew, false, false, &p, None).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::PermissionDenied));
    let e = client.upload_file(&up.join("projet/photo.jpg"), "data", "y.ferrite-part", WriteMode::CreateNew, false, false, &p, None).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::InvalidPath));
    let e = client.remove("data", "").await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::InvalidPath));

    // Renommer, supprimer.
    client.rename("data", "uploads/projet/photo.jpg", "uploads/photo.jpg").await.unwrap();
    assert!(share_dir.join("uploads/photo.jpg").exists());
    client.remove("data", "uploads/projet").await.unwrap();
    assert!(!share_dir.join("uploads/projet").exists());

    // La clé est maintenant enregistrée : connexion sans invitation.
    let again = Client::connect(&host, Some(fp), &id, None, "test").await.unwrap();
    assert_eq!(again.user, "alice");

    // Révocation instantanée : suppression de l'utilisateur pendant la session.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut file = users::load_file(&users_path).unwrap();
    file.users.clear();
    users::save_file(&users_path, &file).unwrap();
    assert!(client.list("data", "").await.is_err(), "l'accès doit être coupé immédiatement");

    running.shutdown();
    let _ = fs::remove_dir_all(&base);
    let _ = fs::remove_dir_all(&dl);
    let _ = fs::remove_dir_all(&up);
}

/// Segment APP1 EXIF minimal : DateTimeOriginal + GPS.
#[cfg(target_os = "macos")]
fn exif_app1(date: &str, lat: (u32, u32, u32), lon: (u32, u32, u32)) -> Vec<u8> {
    let mut t: Vec<u8> = Vec::new();
    let u16le = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
    let u32le = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    t.extend_from_slice(b"II*\0");
    u32le(&mut t, 8);
    // IFD0 (8) : pointeurs Exif (→38) et GPS (→76)
    u16le(&mut t, 2);
    for (tag, off) in [(0x8769u16, 38u32), (0x8825, 76)] {
        u16le(&mut t, tag);
        u16le(&mut t, 4);
        u32le(&mut t, 1);
        u32le(&mut t, off);
    }
    u32le(&mut t, 0);
    // IFD Exif (38) : DateTimeOriginal → 56
    u16le(&mut t, 1);
    u16le(&mut t, 0x9003);
    u16le(&mut t, 2);
    u32le(&mut t, 20);
    u32le(&mut t, 56);
    u32le(&mut t, 0);
    let mut d = date.as_bytes().to_vec();
    d.resize(20, 0);
    t.extend_from_slice(&d);
    // IFD GPS (76) : réf. N/E en ligne, rationnels → 130 et 154
    u16le(&mut t, 4);
    let entries: [(u16, u16, u32, [u8; 4]); 4] = [
        (1, 2, 2, *b"N\0\0\0"),
        (2, 5, 3, 130u32.to_le_bytes()),
        (3, 2, 2, *b"E\0\0\0"),
        (4, 5, 3, 154u32.to_le_bytes()),
    ];
    for (tag, typ, count, val) in entries {
        u16le(&mut t, tag);
        u16le(&mut t, typ);
        u32le(&mut t, count);
        t.extend_from_slice(&val);
    }
    u32le(&mut t, 0);
    for (a, b, c) in [lat, lon] {
        for (num, den) in [(a, 1), (b, 1), (c, 100)] {
            u32le(&mut t, num);
            u32le(&mut t, den);
        }
    }
    assert_eq!(t.len(), 178);
    let mut seg = vec![0xFF, 0xE1];
    seg.extend_from_slice(&((2 + 6 + t.len()) as u16).to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(&t);
    seg
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_and_thumbnails() {
    // Miniatures par l'assistant : le vrai binaire du serveur, comme en production.
    ferrite_server::media::set_thumbnail_helper(PathBuf::from(env!("CARGO_BIN_EXE_ferrite-server")));
    let base = tmp("media");
    let share_dir = base.join("photos");
    fs::create_dir_all(share_dir.join("2023 Marseille")).unwrap();
    // Une vraie image JPEG produite par sips à partir d'une icône système…
    let icon = "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns";
    let plain = base.join("plain.jpg");
    let ok = std::process::Command::new("sips")
        .args(["-s", "format", "jpeg", "-Z", "900", icon, "--out"])
        .arg(&plain)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("sips indisponible : test ignoré");
        return;
    }
    // …dans laquelle on insère un bloc EXIF (Marseille, 15 août 2023 18:42).
    let jpeg = fs::read(&plain).unwrap();
    let mut with_exif = jpeg[..2].to_vec();
    with_exif.extend(exif_app1("2023:08:15 18:42:00", (43, 17, 4740), (5, 22, 1128)));
    with_exif.extend_from_slice(&jpeg[2..]);
    fs::write(share_dir.join("2023 Marseille/IMG_0001.jpg"), &with_exif).unwrap();
    fs::write(share_dir.join("2023 Marseille/notes.txt"), b"pas un media").unwrap();
    fs::write(share_dir.join("2023 Marseille/._IMG_0001.jpg"), b"appledouble").unwrap();

    let cfg = Config {
        listen: "127.0.0.1:0".into(),
        require_address_validation: false,
        shares: vec![ShareConfig { name: "photos".into(), path: share_dir.clone(), read_only: true }],
        ..Config::default()
    };
    let data_dir = base.join("server");
    let running = ferrite_server::start(cfg, &data_dir).await.unwrap();
    // Préparation au démarrage : index puis miniatures, sans aucune demande.
    let thumbs_in_cache = || -> usize {
        fs::read_dir(data_dir.join("thumbs"))
            .map(|d| d.filter_map(|e| e.ok()).filter(|e| e.file_name().len() == 2).map(|e| fs::read_dir(e.path()).unwrap().count()).sum())
            .unwrap_or(0)
    };
    let t = std::time::Instant::now();
    while thumbs_in_cache() == 0 && t.elapsed() < std::time::Duration::from_secs(20) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(thumbs_in_cache() > 0, "miniatures préparées dès le démarrage");
    let users_path = data_dir.join("users.toml");
    let id = Identity::generate().unwrap();
    let mut file = users::load_file(&users_path).unwrap();
    let mut access = BTreeMap::new();
    access.insert("photos".to_string(), Access::Ro);
    users::add_key(&mut file, "famille", &id.public_key(), "iPhone", &access).unwrap();
    users::save_file(&users_path, &file).unwrap();
    let client = Client::connect(&running.local_addr.to_string(), Some(running.fingerprint), &id, None, "iPhone").await.unwrap();

    let items = client.media("photos", "").await.unwrap();
    assert_eq!(items.len(), 1, "seule la photo doit être listée : {items:?}");
    let it = &items[0];
    assert_eq!(it.path, "2023 Marseille/IMG_0001.jpg");
    assert_eq!(it.taken, Some(1_692_124_920), "date EXIF");
    assert!((it.lat.unwrap() - 43.2965).abs() < 0.001, "latitude {:?}", it.lat);
    assert!((it.lon.unwrap() - 5.3698).abs() < 0.001, "longitude {:?}", it.lon);
    // Deuxième appel : servi par le cache d'index.
    assert_eq!(client.media("photos", "").await.unwrap(), items);

    let (mime, thumb) = client.thumbnail("photos", &it.path, 256).await.unwrap();
    assert_eq!(mime, "image/jpeg");
    assert_eq!(&thumb[..2], &[0xFF, 0xD8], "doit être un JPEG");
    let (_, again) = client.thumbnail("photos", &it.path, 256).await.unwrap();
    assert_eq!(thumb, again, "second appel servi par le cache");
    // Taille arrondie vers le haut (200 → 256) : même entrée de cache, pas de nouvelle variante.
    let (_, rounded) = client.thumbnail("photos", &it.path, 200).await.unwrap();
    assert_eq!(thumb, rounded);
    // 256 px, plus celle du fil (1080 px) préparée en tâche de fond ; jamais
    // de variante à 200 px (déjà prouvé par l'égalité ci-dessus).
    let cached = thumbs_in_cache();
    assert!((1..=2).contains(&cached), "{cached} miniatures en cache");
    let e = client.thumbnail("photos", "../plain.jpg", 256).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::InvalidPath));
    let e = client.thumbnail("photos", "2023 Marseille/notes.txt", 256).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::Unsupported));

    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Serveur de test avec un utilisateur `rw` sur le partage `data`.
async fn server_with_user(tag: &str) -> (PathBuf, PathBuf, ferrite_server::Running, Client) {
    server_with(tag, |_| {}).await
}

async fn server_with(tag: &str, tweak: impl FnOnce(&mut Config)) -> (PathBuf, PathBuf, ferrite_server::Running, Client) {
    let base = tmp(tag);
    let share_dir = base.join("share");
    fs::create_dir_all(&share_dir).unwrap();
    let mut cfg = Config {
        listen: "127.0.0.1:0".into(),
        require_address_validation: false,
        // fsync du fichier et du dossier parent avant/après publication.
        fsync: true,
        shares: vec![ShareConfig { name: "data".into(), path: share_dir.clone(), read_only: false }],
        ..Config::default()
    };
    tweak(&mut cfg);
    let data_dir = base.join("server");
    let running = ferrite_server::start(cfg, &data_dir).await.unwrap();
    let id = Identity::generate().unwrap();
    let mut access = BTreeMap::new();
    access.insert("data".to_string(), Access::Rw);
    users::modify(&data_dir.join("users.toml"), |f| users::add_key(f, "bob", &id.public_key(), "test", &access)).unwrap();
    let client = Client::connect(&running.local_addr.to_string(), Some(running.fingerprint), &id, None, "test").await.unwrap();
    (base, share_dir, running, client)
}

/// Un dossier de 50 000 entrées dépasse 4 Mio s'il part en une seule trame :
/// List, Walk et Media doivent découper selon un budget en octets.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn huge_directory_is_split_into_bounded_frames() {
    let (base, share_dir, running, client) = server_with_user("huge").await;
    let big = share_dir.join("photos");
    fs::create_dir_all(&big).unwrap();
    const N: usize = 50_000;
    for i in 0..N {
        fs::File::create(big.join(format!("{i:080}.jpg"))).unwrap();
    }
    let walk = client.walk("data", "").await.unwrap();
    assert_eq!(walk.len(), N + 1, "le dossier et toutes ses entrées");
    assert!(walk.iter().any(|e| e.name == format!("photos/{:080}.jpg", N - 1)));
    assert_eq!(client.list("data", "photos").await.unwrap().len(), N);
    let media = client.media("data", "").await.unwrap();
    assert_eq!(media.len(), N);
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Deux envois vers le même chemin : jamais dans le même fichier partiel.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_uploads_to_the_same_path() {
    let (base, share_dir, running, client) = server_with_user("concurrent").await;
    let local = base.join("local");
    fs::create_dir_all(&local).unwrap();
    let a = pseudo_random(24 * 1024 * 1024, 1);
    let b = pseudo_random(24 * 1024 * 1024, 2);
    let (la, lb) = (local.join("a.bin"), local.join("b.bin"));
    fs::write(&la, &a).unwrap();
    fs::write(&lb, &b).unwrap();
    let p = Arc::new(Progress::new());

    // Envoi « en cours » simulé : le partiel est verrouillé → Busy, rien n'est écrit.
    let part = part_path(&share_dir.join("same.bin"));
    fs::write(&part, b"envoi en cours").unwrap();
    let held = fs::File::open(&part).unwrap();
    assert!(ferrite_server::fsutil::try_lock_exclusive(&held).unwrap());
    let e = client.upload_file(&la, "data", "same.bin", WriteMode::Replace, false, true, &p, None).await.unwrap_err();
    assert_eq!(code(&e), Some(ErrorCode::Busy), "{e}");
    assert_eq!(fs::read(&part).unwrap(), b"envoi en cours", "partiel d'autrui intact");
    assert!(!share_dir.join("same.bin").exists());
    drop(held);
    // Verrou libéré : l'envoi passe (sans reprise : le partiel contient des octets étrangers).
    client.upload_file(&la, "data", "same.bin", WriteMode::Replace, false, false, &p, None).await.unwrap();
    assert_eq!(fs::read(share_dir.join("same.bin")).unwrap(), a);

    // Vraie concurrence : chacun réussit ou reçoit Busy, et le fichier publié
    // est toujours exactement l'un des deux (jamais un mélange).
    for round in 0..3 {
        let (ra, rb) = tokio::join!(
            client.upload_file(&la, "data", "race.bin", WriteMode::Replace, round == 1, true, &p, None),
            client.upload_file(&lb, "data", "race.bin", WriteMode::Replace, round == 2, true, &p, None),
        );
        for r in [&ra, &rb] {
            if let Err(e) = r {
                assert_eq!(code(e), Some(ErrorCode::Busy), "seul Busy est acceptable : {e}");
            }
        }
        assert!(ra.is_ok() || rb.is_ok());
        let got = fs::read(share_dir.join("race.bin")).unwrap();
        assert!(got == a || got == b, "fichier publié corrompu");
        assert!(!part_path(&share_dir.join("race.bin")).exists(), "aucun partiel laissé");
    }

    // CreateNew concurrent : un seul gagnant, l'autre reçoit AlreadyExists ou Busy.
    let (ra, rb) = tokio::join!(
        client.upload_file(&la, "data", "unique.bin", WriteMode::CreateNew, false, false, &p, None),
        client.upload_file(&lb, "data", "unique.bin", WriteMode::CreateNew, false, false, &p, None),
    );
    assert!(ra.is_ok() ^ rb.is_ok(), "exactement un envoi publié");
    let loser = if ra.is_err() { ra.unwrap_err() } else { rb.unwrap_err() };
    assert!(matches!(code(&loser), Some(ErrorCode::AlreadyExists | ErrorCode::Busy)), "{loser}");
    let got = fs::read(share_dir.join("unique.bin")).unwrap();
    assert!(got == a || got == b);

    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Droit d'exécution conservé dans les deux sens, jamais setuid.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exec_bit_round_trip() {
    use std::os::unix::fs::PermissionsExt;
    let (base, share_dir, running, client) = server_with_user("exec").await;
    let local = base.join("local");
    fs::create_dir_all(&local).unwrap();
    let script = local.join("build.sh");
    fs::write(&script, b"#!/bin/sh\necho ok\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o4755)).unwrap();
    let plain = local.join("notes.txt");
    fs::write(&plain, b"texte").unwrap();
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).unwrap();
    let p = Arc::new(Progress::new());
    for f in [&script, &plain] {
        let name = f.file_name().unwrap().to_str().unwrap();
        client.upload_file(f, "data", name, WriteMode::Replace, false, false, &p, None).await.unwrap();
    }
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&share_dir.join("build.sh")) & 0o111, 0o111, "exécutable côté serveur");
    assert_eq!(mode(&share_dir.join("build.sh")) & 0o7000, 0, "jamais setuid/setgid");
    assert_eq!(mode(&share_dir.join("notes.txt")) & 0o111, 0, "un fichier ordinaire le reste");

    let dl = base.join("dl");
    fs::create_dir_all(&dl).unwrap();
    for name in ["build.sh", "notes.txt"] {
        client.download_file("data", name, &dl.join(name), false, false, &p, None).await.unwrap();
    }
    assert_eq!(mode(&dl.join("build.sh")) & 0o111, 0o111, "exécutable après téléchargement");
    assert_eq!(mode(&dl.join("notes.txt")) & 0o111, 0);
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Reprise sur un fichier modifié depuis l'interruption : le partiel périmé
/// est jeté et le transfert repart de zéro, au lieu d'échouer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_partial_restarts_from_zero() {
    let (base, share_dir, running, client) = server_with_user("stale").await;
    let client = Arc::new(client);
    let data = pseudo_random(6 * 1024 * 1024, 9);
    fs::write(share_dir.join("film.bin"), &data).unwrap();

    // Téléchargement : un partiel de 2 Mio d'une ancienne version du fichier.
    let dl = base.join("dl");
    fs::create_dir_all(&dl).unwrap();
    fs::write(part_path(&dl.join("film.bin")), pseudo_random(2 * 1024 * 1024, 1)).unwrap();
    let p = Arc::new(Progress::new());
    let opts = TransferOptions { resume: true, ..TransferOptions::default() };
    transfer::download(client.clone(), "data".into(), vec!["film.bin".into()], dl.clone(), opts.clone(), false, p.clone())
        .await
        .unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(dl.join("film.bin")).unwrap() == data, "contenu identique à la version actuelle");
    assert!(!part_path(&dl.join("film.bin")).exists());
    assert_eq!(p.done_bytes.load(std::sync::atomic::Ordering::Relaxed), data.len() as u64, "progression exacte malgré la relance");

    // Envoi : un partiel périmé côté serveur.
    let local = base.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("up.bin"), &data).unwrap();
    fs::create_dir_all(share_dir.join("dest")).unwrap();
    fs::write(part_path(&share_dir.join("dest").join("up.bin")), pseudo_random(3 * 1024 * 1024, 2)).unwrap();
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![local.join("up.bin")], "data".into(), "dest".into(), opts, false, p.clone())
        .await
        .unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(share_dir.join("dest").join("up.bin")).unwrap() == data);
    assert_eq!(p.done_bytes.load(std::sync::atomic::Ordering::Relaxed), data.len() as u64);
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Une image disque surtout vide reste creuse après téléchargement.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sparse_file_stays_sparse() {
    use std::os::unix::fs::MetadataExt;
    let (base, share_dir, running, client) = server_with_user("sparse").await;
    let img = share_dir.join("disk.img");
    let f = fs::File::create(&img).unwrap();
    f.set_len(64 * 1024 * 1024).unwrap();
    drop(f);
    let mut content = fs::read(&img).unwrap();
    // Au milieu : 32 Mio vides de part et d'autre (APFS creuse à partir de ~16 Mio).
    content[32 * 1024 * 1024..32 * 1024 * 1024 + 5].copy_from_slice(b"boot!");
    fs::write(&img, &content).unwrap();
    let dl = base.join("dl");
    fs::create_dir_all(&dl).unwrap();
    let p = Arc::new(Progress::new());
    client.download_file("data", "disk.img", &dl.join("disk.img"), false, false, &p, None).await.unwrap();
    let md = fs::metadata(dl.join("disk.img")).unwrap();
    assert_eq!(md.len(), 64 * 1024 * 1024);
    assert!(md.blocks() * 512 < 4 * 1024 * 1024, "{} octets alloués pour 64 Mio", md.blocks() * 512);
    assert!(fs::read(dl.join("disk.img")).unwrap() == content);
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Transfert différentiel : une version existe déjà de l'autre côté, seules
/// les parties modifiées voyagent ; le résultat est identique octet par octet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delta_sends_only_what_changed() {
    use ferrite_core::copy::ConflictPolicy;
    use std::sync::atomic::Ordering;
    let (base, share_dir, running, client) = server_with_user("delta").await;
    let client = Arc::new(client);
    let v1 = pseudo_random(16 << 20, 11);
    let mut v2 = v1.clone();
    v2[8 << 20..(8 << 20) + 100_000].copy_from_slice(&pseudo_random(100_000, 12));

    // Envoi : v1 est sur le serveur, v2 la remplace.
    fs::create_dir_all(share_dir.join("d")).unwrap();
    fs::write(share_dir.join("d/vm.img"), &v1).unwrap();
    let local = base.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("vm.img"), &v2).unwrap();
    let replace = TransferOptions { conflict: ConflictPolicy::Replace, ..TransferOptions::default() };
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![local.join("vm.img")], "data".into(), "d".into(), replace, false, p.clone()).await.unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(share_dir.join("d/vm.img")).unwrap() == v2);
    assert_eq!(p.done_bytes.load(Ordering::Relaxed), v2.len() as u64, "progression exacte");
    let saved = client.delta_saved();
    assert!(saved > 15 << 20, "seuls ~100 Ko modifiés devaient voyager ({saved} octets épargnés)");

    // Téléchargement : le serveur a une v3 (v2 allongée) ; la v2 locale sert
    // de base, et reste intacte (par défaut, les deux versions sont gardées).
    let v3 = [v2.clone(), pseudo_random(1 << 20, 13)].concat();
    fs::write(share_dir.join("d/vm.img"), &v3).unwrap();
    let dl = base.join("dl");
    fs::create_dir_all(&dl).unwrap();
    fs::write(dl.join("vm.img"), &v2).unwrap();
    let p = Arc::new(Progress::new());
    transfer::download(client.clone(), "data".into(), vec!["d/vm.img".into()], dl.clone(), TransferOptions::default(), false, p.clone())
        .await
        .unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(dl.join("vm.img")).unwrap() == v2, "version locale intacte");
    assert!(fs::read(dl.join("vm 2.img")).unwrap() == v3, "nouvelle version à côté");
    assert_eq!(p.done_bytes.load(Ordering::Relaxed), v3.len() as u64, "progression exacte");
    assert!(client.delta_saved() - saved > 15 << 20, "la v2 locale devait servir de base");
    assert!(!part_path(&dl.join("vm 2.img")).exists());
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// RAM et SSD comme tampons : un gros fichier remplacé est publié sans
/// attendre le disque (Linux), son découpage est gardé en cache dès sa
/// réception, puis sert aux transferts différentiels suivants dans les deux
/// sens. Le contenu reste exact à chaque étape.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ram_and_ssd_buffers() {
    use ferrite_core::copy::ConflictPolicy;
    let (base, share_dir, running, client) = server_with("tampons", |c| {
        c.fsync = false;
        c.signature_precompute_mb = 1;
    })
    .await;
    let client = Arc::new(client);
    let sigs = base.join("server/signatures");
    let count = |d: &Path| fs::read_dir(d).map(|r| r.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "sig")).count()).unwrap_or(0);
    // Jusqu'à 60 s : l'écriture de fond (`fsync`) peut être longue sur une machine chargée.
    let wait_for = |what: &dyn Fn() -> bool| {
        for _ in 0..1200 {
            if what() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    };
    let edit = |data: &[u8], at: usize, seed: u64| {
        let mut v = data.to_vec();
        v[at..at + 70_000].copy_from_slice(&pseudo_random(70_000, seed));
        v
    };
    let v1 = pseudo_random(16 << 20, 31);
    fs::create_dir_all(share_dir.join("d")).unwrap();
    fs::write(share_dir.join("d/vm.img"), &v1).unwrap();
    let local = base.join("local");
    fs::create_dir_all(&local).unwrap();
    let replace = || TransferOptions { conflict: ConflictPolicy::Replace, ..TransferOptions::default() };

    // v2 remplace v1 : publication rapide, puis découpage d'avance en cache.
    let v2 = edit(&v1, 5 << 20, 32);
    fs::write(local.join("vm.img"), &v2).unwrap();
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![local.join("vm.img")], "data".into(), "d".into(), replace(), false, p.clone()).await.unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(share_dir.join("d/vm.img")).unwrap() == v2);
    assert!(wait_for(&|| count(&sigs) >= 1), "découpage de v2 gardé en cache");
    let leftovers = || fs::read_dir(share_dir.join("d")).unwrap().flatten().filter(|e| e.file_name() != "vm.img").count();
    assert!(wait_for(&|| leftovers() == 0), "ni ancienne version ni fichier partiel ne restent");

    // v3 remplace v2 : l'empreinte de v2 vient du cache.
    let saved = client.delta_saved();
    let v3 = edit(&v2, 11 << 20, 33);
    fs::write(local.join("vm.img"), &v3).unwrap();
    let p = Arc::new(Progress::new());
    transfer::upload(client.clone(), vec![local.join("vm.img")], "data".into(), "d".into(), replace(), false, p.clone()).await.unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(share_dir.join("d/vm.img")).unwrap() == v3);
    assert!(client.delta_saved() - saved > 15 << 20);
    assert!(wait_for(&|| count(&sigs) >= 2), "découpage de v3 gardé en cache");

    // Réception de v3 contre une copie locale modifiée : servie depuis le cache.
    let saved = client.delta_saved();
    let dl = base.join("dl");
    fs::create_dir_all(&dl).unwrap();
    fs::write(dl.join("vm.img"), edit(&v3, 1 << 20, 34)).unwrap();
    let p = Arc::new(Progress::new());
    transfer::download(client.clone(), "data".into(), vec!["d/vm.img".into()], dl.clone(), replace(), false, p.clone()).await.unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(fs::read(dl.join("vm.img")).unwrap() == v3);
    assert!(client.delta_saved() - saved > 15 << 20);
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}

/// Redémarre le serveur (même dossier de données, donc même certificat et
/// mêmes utilisateurs) sur la même adresse, dès que le port est libéré.
async fn restart(cfg: Config, data_dir: &Path, old: ferrite_server::Running) -> ferrite_server::Running {
    let addr = old.local_addr;
    old.shutdown();
    drop(old);
    // Le serveur reste absent un moment, comme un NAS qui redémarre.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let cfg = Config { listen: addr.to_string(), ..cfg };
    for _ in 0..100 {
        match ferrite_server::start(cfg.clone(), data_dir).await {
            Ok(r) => return r,
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
    panic!("impossible de relancer le serveur sur {addr}");
}

/// Le serveur redémarre en pleine copie (plantage, mise à jour, NAS qui
/// redémarre) : le client attend son retour, se reconnecte avec la même
/// empreinte et reprend chaque fichier. Aucun fichier perdu ni abîmé, dans les
/// deux sens.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transfers_survive_a_server_restart() {
    let base = tmp("restart");
    let share_dir = base.join("share");
    fs::create_dir_all(&share_dir).unwrap();
    let cfg = Config {
        listen: "127.0.0.1:0".into(),
        require_address_validation: false,
        fsync: false,
        shares: vec![ShareConfig { name: "data".into(), path: share_dir.clone(), read_only: false }],
        ..Config::default()
    };
    let data_dir = base.join("server");
    let mut running = ferrite_server::start(cfg.clone(), &data_dir).await.unwrap();
    let id = Identity::generate().unwrap();
    let mut access = BTreeMap::new();
    access.insert("data".to_string(), Access::Rw);
    users::modify(&data_dir.join("users.toml"), |f| users::add_key(f, "bob", &id.public_key(), "test", &access)).unwrap();
    let client = Arc::new(Client::connect(&running.local_addr.to_string(), Some(running.fingerprint), &id, None, "test").await.unwrap());

    let src = base.join("local/album");
    fs::create_dir_all(&src).unwrap();
    for i in 0..8u64 {
        fs::write(src.join(format!("video{i}.mov")), pseudo_random(16 << 20, 1000 + i)).unwrap();
    }
    for i in 0..40u64 {
        fs::write(src.join(format!("photo{i}.jpg")), pseudo_random(300_000, i + 1)).unwrap();
    }

    // Envoi, coupé au tiers : plusieurs fichiers ont déjà un partiel.
    let p = Arc::new(Progress::new());
    let job = tokio::spawn(transfer::upload(client.clone(), vec![src.clone()], "data".into(), "".into(), TransferOptions::default(), false, p.clone()));
    while p.total_bytes.load(std::sync::atomic::Ordering::Relaxed) == 0
        || p.done_bytes.load(std::sync::atomic::Ordering::Relaxed) < p.total_bytes.load(std::sync::atomic::Ordering::Relaxed) / 3
    {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    let cut_at = p.done_bytes.load(std::sync::atomic::Ordering::Relaxed);
    running = restart(cfg.clone(), &data_dir, running).await;
    job.await.unwrap().unwrap();
    assert!(cut_at < p.total_bytes.load(std::sync::atomic::Ordering::Relaxed), "la coupure doit tomber en pleine copie");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(client.reconnects() >= 1);
    let (done, total) = (p.done_bytes.load(std::sync::atomic::Ordering::Relaxed), p.total_bytes.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(done, total, "progression de l'envoi repris : {done} / {total}");
    for e in fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        assert_eq!(fs::read(e.path()).unwrap(), fs::read(share_dir.join("album").join(e.file_name())).unwrap(), "{:?}", e.file_name());
    }

    // Téléchargement, coupé de la même façon.
    let dest = base.join("retour");
    fs::create_dir_all(&dest).unwrap();
    let before = client.reconnects();
    let p = Arc::new(Progress::new());
    let job = tokio::spawn(transfer::download(client.clone(), "data".into(), vec!["album".into()], dest.clone(), TransferOptions::default(), false, p.clone()));
    // Coupé en plein milieu : plusieurs fichiers ont déjà un partiel.
    while p.total_bytes.load(std::sync::atomic::Ordering::Relaxed) == 0
        || p.done_bytes.load(std::sync::atomic::Ordering::Relaxed) < p.total_bytes.load(std::sync::atomic::Ordering::Relaxed) / 3
    {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    running = restart(cfg, &data_dir, running).await;
    job.await.unwrap().unwrap();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert!(client.reconnects() > before);
    let (done, total) = (p.done_bytes.load(std::sync::atomic::Ordering::Relaxed), p.total_bytes.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(done, total, "progression du téléchargement repris : {done} / {total}");
    for e in fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        assert_eq!(fs::read(e.path()).unwrap(), fs::read(dest.join("album").join(e.file_name())).unwrap(), "{:?}", e.file_name());
    }
    assert!(!fs::read_dir(dest.join("album")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".ferrite-part")));
    running.shutdown();
    let _ = fs::remove_dir_all(&base);
}
