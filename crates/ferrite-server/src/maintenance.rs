//! Ménage périodique : fichiers partiels abandonnés dans les partages.

use cap_std::fs::{Dir, MetadataExt as _};
use ferrite_core::PART_SUFFIX;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt as _;
use std::time::{Duration, SystemTime};

/// Âge au-delà duquel un envoi interrompu n'est plus repris.
pub const PART_MAX_AGE: Duration = Duration::from_secs(7 * 86_400);
/// Profondeur maximale explorée (aucun lien symbolique n'est jamais suivi).
const MAX_DEPTH: usize = 128;

/// Supprime, sous `root`, les fichiers partiels (`.nom.ferrite-part`) plus
/// vieux que `max_age`. Ne suit aucun lien symbolique, ne touche pas un
/// partiel en cours d'écriture (verrouillé). Renvoie le nombre de suppressions.
pub fn cleanup_partials(root: &Dir, max_age: Duration) -> usize {
    let mut removed = 0;
    // Descripteur neuf : la position de lecture du dossier racine partagé
    // avec les requêtes n'est jamais modifiée.
    if let Ok(dir) = root.open_dir(".") {
        visit(&dir, 0, SystemTime::now(), max_age, &mut removed);
    }
    removed
}

fn is_ours(name: &str) -> bool {
    // Exactement le format produit par le serveur et le client : un fichier
    // de l'utilisateur qui se terminerait par « .Ferrite-Part » n'est pas touché.
    name.starts_with('.') && name.ends_with(PART_SUFFIX)
}

fn visit(dir: &Dir, depth: usize, now: SystemTime, max_age: Duration, removed: &mut usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(rd) = dir.entries() else { return };
    let mut subdirs: Vec<(OsString, u64, u64)> = Vec::new();
    let mut candidates: Vec<(OsString, u64, u64)> = Vec::new();
    for e in rd.flatten() {
        // `file_type` et `metadata` ne suivent pas les liens symboliques.
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        if ft.is_dir() {
            if let Ok(md) = e.metadata() {
                subdirs.push((name, md.dev(), md.ino()));
            }
        } else if ft.is_file() && is_ours(&name.to_string_lossy()) {
            let Ok(md) = e.metadata() else { continue };
            let old = md.modified().ok().and_then(|t| now.duration_since(t.into_std()).ok()).is_some_and(|age| age > max_age);
            if old {
                candidates.push((name, md.dev(), md.ino()));
            }
        }
    }
    for (name, dev, ino) in candidates {
        let Ok(f) = dir.open(&name).map(|f| f.into_std()) else { continue };
        // Toujours le même fichier (pas remplacé entre-temps), et aucun envoi
        // en cours dessus (le verrou est libre).
        let same = f.metadata().is_ok_and(|m| m.is_file() && m.dev() == dev && m.ino() == ino);
        if same && crate::fsutil::try_lock_exclusive(&f).unwrap_or(false) && dir.remove_file(&name).is_ok() {
            *removed += 1;
        }
    }
    for (name, dev, ino) in subdirs {
        let Ok(sub) = dir.open_dir(&name) else { continue };
        // L'entrée a pu être remplacée par un lien symbolique : on vérifie
        // qu'on a bien ouvert le dossier vu à l'énumération.
        if sub.dir_metadata().is_ok_and(|m| m.dev() == dev && m.ino() == ino) {
            visit(&sub, depth + 1, now, max_age, removed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_old_unlocked_partials_without_following_links() {
        let base = std::env::temp_dir().join(format!("ferrite-maint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let outside = base.join("dehors");
        let share = base.join("partage");
        std::fs::create_dir_all(share.join("a/b")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let old = SystemTime::now() - Duration::from_secs(8 * 86_400);
        let mk = |p: &std::path::Path, age: SystemTime| {
            std::fs::write(p, b"x").unwrap();
            std::fs::File::options().write(true).open(p).unwrap().set_modified(age).unwrap();
        };
        mk(&share.join("a/b/.vieux.bin.ferrite-part"), old);
        mk(&share.join(".recent.bin.ferrite-part"), SystemTime::now());
        mk(&share.join("a/.verrou.bin.ferrite-part"), old);
        mk(&share.join("a/Notes.Ferrite-Part"), old);
        mk(&outside.join(".dehors.ferrite-part"), old);
        std::os::unix::fs::symlink(&outside, share.join("lien")).unwrap();
        let locked = std::fs::File::open(share.join("a/.verrou.bin.ferrite-part")).unwrap();
        assert!(crate::fsutil::try_lock_exclusive(&locked).unwrap());

        let dir = Dir::open_ambient_dir(&share, cap_std::ambient_authority()).unwrap();
        assert_eq!(cleanup_partials(&dir, PART_MAX_AGE), 1);
        assert!(!share.join("a/b/.vieux.bin.ferrite-part").exists());
        assert!(share.join(".recent.bin.ferrite-part").exists(), "partiel récent conservé");
        assert!(share.join("a/.verrou.bin.ferrite-part").exists(), "envoi en cours conservé");
        assert!(share.join("a/Notes.Ferrite-Part").exists(), "fichier de l'utilisateur conservé");
        assert!(outside.join(".dehors.ferrite-part").exists(), "lien symbolique jamais suivi");
        drop(locked);
        let _ = std::fs::remove_dir_all(&base);
    }
}
