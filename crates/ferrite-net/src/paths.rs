//! Chemins distants. Côté serveur, c'est la première ligne de défense contre
//! la traversée de répertoires (la seconde est le bac à sable `cap-std`).

use ferrite_core::PART_SUFFIX;
use std::path::PathBuf;

pub const MAX_PATH_LEN: usize = 4096;
pub const MAX_NAME_LEN: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("chemin trop long")]
    TooLong,
    #[error("composant « .. » interdit")]
    ParentDir,
    #[error("caractère interdit dans le chemin")]
    BadChar,
    #[error("nom réservé")]
    Reserved,
}

/// Convertit un chemin distant (`a/b/c`) en chemin relatif sûr.
/// Chemin vide → racine du partage (`.`).
pub fn sanitize(path: &str) -> Result<PathBuf, PathError> {
    if path.len() > MAX_PATH_LEN {
        return Err(PathError::TooLong);
    }
    let mut out = PathBuf::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => continue,
            ".." => return Err(PathError::ParentDir),
            c if c.len() > MAX_NAME_LEN => return Err(PathError::TooLong),
            c if c.contains('\0') => return Err(PathError::BadChar),
            c => out.push(c),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    Ok(out)
}

/// Comme [`sanitize`], mais refuse aussi la racine elle-même et tout composant
/// réservé aux fichiers partiels (pour les écritures, renommages, suppressions).
/// Tous les composants sont contrôlés (`x/.a.ferrite-part/y` créerait sinon un
/// dossier invisible), sans tenir compte de la casse (APFS l'ignore).
pub fn sanitize_target(path: &str) -> Result<PathBuf, PathError> {
    let p = sanitize(path)?;
    if p.as_os_str() == "." {
        return Err(PathError::Reserved);
    }
    if p.components().any(|c| is_part_name(&c.as_os_str().to_string_lossy())) {
        return Err(PathError::Reserved);
    }
    Ok(p)
}

/// Nom réservé à un fichier partiel (`*.ferrite-part`, casse ignorée).
pub fn is_part_name(name: &str) -> bool {
    let (b, s) = (name.as_bytes(), PART_SUFFIX.as_bytes());
    b.len() >= s.len() && b[b.len() - s.len()..].eq_ignore_ascii_case(s)
}

/// Joint deux chemins distants.
pub fn join(base: &str, name: &str) -> String {
    let base = base.trim_matches('/');
    let name = name.trim_matches('/');
    match (base.is_empty(), name.is_empty()) {
        (true, _) => name.to_string(),
        (_, true) => base.to_string(),
        _ => format!("{base}/{name}"),
    }
}

/// Dernier composant d'un chemin distant.
pub fn basename(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// Parent d'un chemin distant (`a/b/c` → `a/b`, `a` → ``).
pub fn parent(path: &str) -> &str {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        Some(i) => &p[..i],
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_is_rejected() {
        assert_eq!(sanitize("../etc/passwd"), Err(PathError::ParentDir));
        assert_eq!(sanitize("a/../../b"), Err(PathError::ParentDir));
        assert_eq!(sanitize("a/\0b"), Err(PathError::BadChar));
        assert_eq!(sanitize("/abs/olu").unwrap(), PathBuf::from("abs/olu"));
        assert_eq!(sanitize("").unwrap(), PathBuf::from("."));
        assert_eq!(sanitize("./a//b/").unwrap(), PathBuf::from("a/b"));
        assert_eq!(sanitize_target(""), Err(PathError::Reserved));
        assert_eq!(sanitize_target("x/.f.ferrite-part"), Err(PathError::Reserved));
        assert_eq!(sanitize_target("x/.f.ferrite-part/y"), Err(PathError::Reserved));
        assert_eq!(sanitize_target("x/.f.FERRITE-PART"), Err(PathError::Reserved));
        assert_eq!(sanitize_target("/Users/x/Library").unwrap(), PathBuf::from("Users/x/Library"));
        assert!(is_part_name(".été.ferrite-part"));
        assert!(!is_part_name("é"));
    }

    #[test]
    fn helpers() {
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("a/b/", "/c"), "a/b/c");
        assert_eq!(basename("a/b/c"), "c");
        assert_eq!(parent("a/b/c"), "a/b");
        assert_eq!(parent("a"), "");
    }
}
