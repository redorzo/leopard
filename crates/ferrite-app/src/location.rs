//! Emplacements affichables dans un panneau : dossier local, résultats de
//! recherche, liste des partages d'un serveur, dossier distant.

use ferrite_net::paths;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Local(PathBuf),
    /// Partages d'un serveur (index dans `App::servers`).
    ServerHome { server: usize },
    Remote { server: usize, share: String, path: String },
    /// Recherche récursive sous `base` (les noms d'entrée sont des chemins relatifs).
    Search { base: Box<Location>, query: String },
}

impl Location {
    pub fn home() -> Self {
        Location::Local(dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
    }

    pub fn is_local(&self) -> bool {
        match self {
            Location::Local(_) => true,
            Location::Search { base, .. } => base.is_local(),
            _ => false,
        }
    }

    pub fn server(&self) -> Option<usize> {
        match self {
            Location::ServerHome { server } | Location::Remote { server, .. } => Some(*server),
            Location::Search { base, .. } => base.server(),
            Location::Local(_) => None,
        }
    }

    /// Peut-on y déposer des fichiers ?
    pub fn is_container(&self) -> bool {
        matches!(self, Location::Local(_) | Location::Remote { .. })
    }

    /// Emplacement d'un enfant (nom simple ou chemin relatif avec `/`).
    pub fn child(&self, name: &str) -> Location {
        match self {
            Location::Local(p) => Location::Local(p.join(name)),
            Location::ServerHome { server } => Location::Remote { server: *server, share: name.to_string(), path: String::new() },
            Location::Remote { server, share, path } => {
                Location::Remote { server: *server, share: share.clone(), path: paths::join(path, name) }
            }
            Location::Search { base, .. } => base.child(name),
        }
    }

    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::Local(p) => p.parent().map(|p| Location::Local(p.to_path_buf())),
            Location::ServerHome { .. } => None,
            Location::Remote { server, path, .. } if path.is_empty() => Some(Location::ServerHome { server: *server }),
            Location::Remote { server, share, path } => {
                Some(Location::Remote { server: *server, share: share.clone(), path: paths::parent(path).to_string() })
            }
            Location::Search { base, .. } => Some((**base).clone()),
        }
    }

    /// Dernier composant, pour les titres et les noms de fichiers.
    pub fn name(&self) -> String {
        match self {
            Location::Local(p) => match p.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => "Macintosh HD".into(),
            },
            Location::ServerHome { .. } => "Partages".into(),
            Location::Remote { share, path, .. } if path.is_empty() => share.clone(),
            Location::Remote { path, .. } => paths::basename(path).to_string(),
            Location::Search { query, .. } => format!("Recherche « {query} »"),
        }
    }

    pub fn local_path(&self) -> Option<&Path> {
        match self {
            Location::Local(p) => Some(p),
            _ => None,
        }
    }

    /// Segments du fil d'Ariane : (libellé, emplacement).
    pub fn breadcrumb(&self, server_name: impl Fn(usize) -> String) -> Vec<(String, Location)> {
        match self {
            Location::Local(p) => {
                let mut out = Vec::new();
                let mut cur = PathBuf::new();
                for comp in p.components() {
                    cur.push(comp);
                    let label = match comp {
                        std::path::Component::RootDir => "Macintosh HD".to_string(),
                        c => c.as_os_str().to_string_lossy().into_owned(),
                    };
                    out.push((label, Location::Local(cur.clone())));
                }
                out
            }
            Location::ServerHome { server } => vec![(server_name(*server), self.clone())],
            Location::Remote { server, share, path } => {
                let mut out = vec![
                    (server_name(*server), Location::ServerHome { server: *server }),
                    (share.clone(), Location::Remote { server: *server, share: share.clone(), path: String::new() }),
                ];
                let mut cur = String::new();
                for comp in path.split('/').filter(|c| !c.is_empty()) {
                    cur = paths::join(&cur, comp);
                    out.push((comp.to_string(), Location::Remote { server: *server, share: share.clone(), path: cur.clone() }));
                }
                out
            }
            Location::Search { base, query } => {
                let mut v = base.breadcrumb(server_name);
                v.push((format!("Recherche « {query} »"), self.clone()));
                v
            }
        }
    }
}
