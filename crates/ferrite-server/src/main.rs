use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ferrite_net::Link;
use ferrite_net::crypto::parse_public_key;
use ferrite_server::config::{Config, ShareConfig, valid_share_name};
use ferrite_server::users::{self, Access};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "ferrite-server", version, about = "Serveur de fichiers Ferrite — QUIC, TLS 1.3, clés Ed25519")]
struct Cli {
    /// Dossier de données (config, certificat, utilisateurs). Défaut : ~/.ferrite-server
    #[arg(long, global = true, env = "FERRITE_DIR")]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Crée la configuration et le certificat du serveur.
    Init {
        /// Partage à créer : NOM=CHEMIN (répétable).
        #[arg(long = "share", value_name = "NOM=CHEMIN")]
        shares: Vec<String>,
        /// Adresse d'écoute UDP.
        #[arg(long)]
        listen: Option<String>,
        /// Nom d'hôte public pour les invitations (ex. fichiers.mondomaine.fr).
        #[arg(long)]
        public_host: Option<String>,
    },
    /// Lance le serveur.
    Run,
    /// Affiche l'empreinte du certificat (à comparer côté client).
    Fingerprint,
    /// Crée une invitation à usage unique et affiche le lien à transmettre.
    Invite {
        /// Utilisateur à créer ou à qui ajouter un appareil.
        #[arg(long)]
        user: String,
        /// Accès : NOM[:ro|rw] (répétable ; `*` = tous les partages). Défaut : rw.
        #[arg(long = "share", value_name = "NOM[:ro|rw]", required = true)]
        shares: Vec<String>,
        /// Durée de validité : 30m, 24h, 7d…
        #[arg(long, default_value = "24h")]
        ttl: String,
        /// Nombre d'appareils pouvant utiliser l'invitation.
        #[arg(long, default_value_t = 1)]
        uses: u32,
        /// Hôte à mettre dans le lien (défaut : public_host de la config, sinon IP locale).
        #[arg(long)]
        host: Option<String>,
    },
    /// Liste les invitations en attente.
    Invites,
    /// Révoque une invitation (par son identifiant).
    RevokeInvite { id: String },
    /// Gestion des utilisateurs.
    #[command(subcommand)]
    User(UserCmd),
    /// Gestion des partages.
    #[command(subcommand)]
    Share(ShareCmd),
}

#[derive(Subcommand)]
enum UserCmd {
    /// Autorise une clé d'appareil (affichée par l'app quand l'accès est refusé).
    Add {
        name: String,
        #[arg(long)]
        key: String,
        #[arg(long = "share", value_name = "NOM[:ro|rw]")]
        shares: Vec<String>,
        #[arg(long, default_value = "")]
        device: String,
    },
    /// Liste les utilisateurs et leurs appareils.
    List,
    /// Supprime un utilisateur (effet immédiat, même sur les sessions ouvertes).
    Remove { name: String },
    /// Révoque une clé d'appareil (préfixe suffisant).
    RevokeKey { key: String },
}

#[derive(Subcommand)]
enum ShareCmd {
    /// Ajoute un partage (redémarrage du serveur nécessaire).
    Add {
        name: String,
        path: PathBuf,
        #[arg(long)]
        read_only: bool,
    },
    /// Liste les partages.
    List,
    /// Retire un partage.
    Remove { name: String },
}

fn main() -> Result<()> {
    // Assistant de miniatures (relancé par le serveur lui-même, voir thumb.rs) :
    // avant tout le reste, pour démarrer en ~1 ms.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|a| a == ferrite_server::thumb::HELPER_ARG) {
        std::process::exit(ferrite_server::thumb::helper_main(&args[2..]));
    }
    let cli = Cli::parse();
    let dir = cli.dir.clone().unwrap_or_else(ferrite_server::default_data_dir);
    let cfg_path = dir.join("config.toml");
    let users_path = dir.join("users.toml");

    match cli.cmd {
        Cmd::Init { shares, listen, public_host } => {
            if cfg_path.exists() {
                bail!("{} existe déjà", cfg_path.display());
            }
            std::fs::create_dir_all(&dir)?;
            secure_dir(&dir)?;
            let mut cfg = Config::default();
            if let Some(l) = listen {
                cfg.listen = l;
            }
            cfg.public_host = public_host;
            for s in shares {
                let (name, path) = s.split_once('=').context("format attendu : NOM=CHEMIN")?;
                cfg.shares.push(ShareConfig { name: name.into(), path: absolute(Path::new(path))?, read_only: false });
            }
            cfg.validate()?;
            cfg.save(&cfg_path)?;
            if !users_path.exists() {
                users::modify(&users_path, |_| Ok(()))?;
            }
            let fp = ferrite_server::server::fingerprint(&dir)?;
            println!("✔ Serveur initialisé dans {}", dir.display());
            println!("  Empreinte : {fp}");
            println!("              {}", fp.short());
            println!("\nÉtapes suivantes :");
            println!("  ferrite-server invite --user moi --share '*'");
            println!("  ferrite-server run");
        }
        Cmd::Run => {
            // glibc crée jusqu'à 8 réserves mémoire par cœur (192 ici) et les
            // rend mal au système : 4 suffisent et bornent la mémoire gardée.
            // SAFETY : appelé avant la création de tout autre fil.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            unsafe {
                libc::mallopt(libc::M_ARENA_MAX, 4);
            }
            init_logging();
            let cfg = Config::load(&cfg_path).context("lancez d'abord `ferrite-server init`")?;
            // Assistant de miniatures : ce même exécutable. Sous Linux,
            // /proc/self/exe reste valable même si le binaire est remplacé
            // pendant une mise à jour.
            match if cfg!(target_os = "linux") { Ok(PathBuf::from("/proc/self/exe")) } else { std::env::current_exe() } {
                Ok(exe) => ferrite_server::media::set_thumbnail_helper(exe),
                Err(e) => tracing::warn!("assistant de miniatures indisponible : {e}"),
            }
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(async move {
                let running = ferrite_server::start(cfg.clone(), &dir).await?;
                tracing::info!("Ferrite écoute sur {} (UDP)", running.local_addr);
                tracing::info!("empreinte : {} ({})", running.fingerprint, running.fingerprint.short());
                for s in &cfg.shares {
                    tracing::info!("partage « {} » → {}{}", s.name, s.path.display(), if s.read_only { " (lecture seule)" } else { "" });
                }
                let endpoint = running.endpoint.clone();
                ferrite_server::service::ready();
                ferrite_server::service::spawn_watchdog();
                tokio::select! {
                    r = running.wait() => r,
                    _ = ferrite_server::service::stop_requested() => {
                        // Arrêt propre : les clients sont prévenus tout de suite
                        // (ils se reconnecteront au redémarrage au lieu
                        // d'attendre 30 s qu'une connexion muette expire).
                        tracing::info!("arrêt…");
                        ferrite_server::service::stopping();
                        endpoint.close(0u32.into(), b"arret");
                        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), endpoint.wait_idle()).await;
                        Ok(())
                    }
                }
            })?;
        }
        Cmd::Fingerprint => {
            let fp = ferrite_server::server::fingerprint(&dir)?;
            println!("{fp}\n{}", fp.short());
        }
        Cmd::Invite { user, shares, ttl, uses, host } => {
            let cfg = Config::load(&cfg_path)?;
            let access = parse_shares(&shares, &cfg)?;
            anyhow::ensure!(valid_user_name(&user), "nom d'utilisateur invalide");
            let ttl_secs = parse_ttl(&ttl)?;
            let token = users::modify(&users_path, |file| Ok(users::create_invite(file, &user, access, ttl_secs, uses)))?;
            let host = host.or(cfg.public_host.clone()).unwrap_or_else(local_ip);
            let link = Link {
                host: ferrite_net::link::with_default_port(&format!("{host}:{}", cfg.port())),
                fingerprint: Some(ferrite_server::server::fingerprint(&dir)?),
                invite: Some(token),
                share: None,
                path: String::new(),
            };
            println!("Invitation pour « {user} » (valable {ttl}, {uses} appareil(s)) :\n");
            println!("  {}\n", link.to_url());
            // QR code à scanner avec Ferrite Photos sur iPhone.
            if let Ok(qr) = qrcode::QrCode::new(link.to_url().as_bytes()) {
                use qrcode::render::unicode::Dense1x2;
                let img = qr.render::<Dense1x2>().dark_color(Dense1x2::Light).light_color(Dense1x2::Dark).quiet_zone(true).build();
                println!("{img}\n");
            }
            println!("À coller dans Ferrite → « Se connecter à un serveur ». Transmettez-la par un canal sûr :");
            println!("elle contient l'empreinte du serveur, donc la connexion est authentifiée dès le premier contact.");
        }
        Cmd::Invites => {
            let file = users::load_file(&users_path)?;
            let now = users::now();
            if file.invites.is_empty() {
                println!("Aucune invitation en attente.");
            }
            for i in &file.invites {
                let state = if i.expires <= now { "expirée".to_string() } else { format!("expire dans {}", human_secs(i.expires - now)) };
                println!("{}  {:<16} {} utilisation(s)  {}  {:?}", i.id, i.user, i.uses_left, state, i.shares);
            }
        }
        Cmd::RevokeInvite { id } => {
            users::modify(&users_path, |file| {
                let before = file.invites.len();
                file.invites.retain(|i| i.id != id);
                anyhow::ensure!(file.invites.len() < before, "invitation {id} introuvable");
                Ok(())
            })?;
            println!("Invitation {id} révoquée.");
        }
        Cmd::User(cmd) => user_cmd(cmd, &users_path, &cfg_path)?,
        Cmd::Share(cmd) => share_cmd(cmd, &cfg_path)?,
    }
    Ok(())
}

fn user_cmd(cmd: UserCmd, users_path: &Path, cfg_path: &Path) -> Result<()> {
    // Chaque modification relit users.toml sous le verrou partagé avec le
    // serveur : une invitation consommée entre-temps n'est jamais ressuscitée.
    match cmd {
        UserCmd::Add { name, key, shares, device } => {
            anyhow::ensure!(valid_user_name(&name), "nom d'utilisateur invalide");
            let cfg = Config::load(cfg_path)?;
            let pk = parse_public_key(&key)?;
            let access = parse_shares(&shares, &cfg)?;
            users::modify(users_path, |file| users::add_key(file, &name, &pk, &device, &access))?;
            println!("Clé ajoutée pour « {name} ».");
        }
        UserCmd::List => {
            let file = users::load_file(users_path)?;
            if file.users.is_empty() {
                println!("Aucun utilisateur. Créez une invitation : ferrite-server invite --user NOM --share '*'");
            }
            for u in &file.users {
                println!("{}{}  {:?}", u.name, if u.disabled { " (désactivé)" } else { "" }, u.shares);
                for k in &u.keys {
                    println!("    {}  {}", k.public_key, k.device);
                }
            }
        }
        UserCmd::Remove { name } => {
            users::modify(users_path, |file| {
                let before = file.users.len();
                file.users.retain(|u| u.name != name);
                file.invites.retain(|i| i.user != name);
                anyhow::ensure!(file.users.len() < before, "utilisateur {name} introuvable");
                Ok(())
            })?;
            println!("Utilisateur « {name} » supprimé (sessions ouvertes coupées à la prochaine requête).");
        }
        UserCmd::RevokeKey { key } => {
            let n = users::modify(users_path, |file| {
                let mut n = 0;
                for u in &mut file.users {
                    let before = u.keys.len();
                    u.keys.retain(|k| !k.public_key.starts_with(&key) && !k.public_key.trim_start_matches("ed25519:").starts_with(&key));
                    n += before - u.keys.len();
                }
                anyhow::ensure!(n > 0, "aucune clé ne correspond");
                anyhow::ensure!(n == 1 || key.len() >= 8, "préfixe ambigu");
                Ok(n)
            })?;
            println!("{n} clé(s) révoquée(s).");
        }
    }
    Ok(())
}

fn share_cmd(cmd: ShareCmd, cfg_path: &Path) -> Result<()> {
    let mut cfg = Config::load(cfg_path)?;
    match cmd {
        ShareCmd::Add { name, path, read_only } => {
            anyhow::ensure!(valid_share_name(&name), "nom de partage invalide");
            anyhow::ensure!(!cfg.shares.iter().any(|s| s.name == name), "le partage {name} existe déjà");
            let path = absolute(&path)?;
            anyhow::ensure!(path.is_dir(), "{} n'est pas un dossier", path.display());
            cfg.shares.push(ShareConfig { name: name.clone(), path, read_only });
            cfg.validate()?;
            cfg.save(cfg_path)?;
            println!("Partage « {name} » ajouté. Redémarrez le serveur pour l'activer.");
        }
        ShareCmd::List => {
            for s in &cfg.shares {
                println!("{:<16} {}{}", s.name, s.path.display(), if s.read_only { "  (lecture seule)" } else { "" });
            }
        }
        ShareCmd::Remove { name } => {
            let before = cfg.shares.len();
            cfg.shares.retain(|s| s.name != name);
            anyhow::ensure!(cfg.shares.len() < before, "partage {name} introuvable");
            cfg.save(cfg_path)?;
            println!("Partage « {name} » retiré. Redémarrez le serveur.");
        }
    }
    Ok(())
}

fn parse_shares(specs: &[String], cfg: &Config) -> Result<BTreeMap<String, Access>> {
    let mut out = BTreeMap::new();
    for s in specs {
        let (name, access) = match s.rsplit_once(':') {
            Some((n, a)) => (n, a.parse()?),
            None => (s.as_str(), Access::Rw),
        };
        if name != "*" && !cfg.shares.iter().any(|sh| sh.name == name) {
            bail!("partage inconnu : {name} (voir `ferrite-server share list`)");
        }
        out.insert(name.to_string(), access);
    }
    Ok(out)
}

fn parse_ttl(s: &str) -> Result<i64> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = num.parse().context("durée invalide (ex. 30m, 24h, 7d)")?;
    let mult = match unit {
        "" | "s" => 1,
        "m" | "min" => 60,
        "h" => 3600,
        "d" | "j" => 86_400,
        _ => bail!("unité de durée inconnue : {unit}"),
    };
    anyhow::ensure!(n > 0 && n * mult <= 90 * 86_400, "durée entre 1 s et 90 jours");
    Ok(n * mult)
}

fn human_secs(s: i64) -> String {
    ferrite_core::util::format_duration(s as f64)
}

fn valid_user_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
}

fn absolute(p: &Path) -> Result<PathBuf> {
    let p = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir()?.join(p) };
    Ok(std::fs::canonicalize(&p).unwrap_or(p))
}

fn secure_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// IP locale utilisée pour sortir vers Internet (aucun paquet n'est envoyé).
fn local_ip() -> String {
    let probe = || -> std::io::Result<std::net::IpAddr> {
        let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
        s.connect("192.0.2.1:9")?;
        Ok(s.local_addr()?.ip())
    };
    probe().map(|ip| ip.to_string()).unwrap_or_else(|_| "127.0.0.1".into())
}

fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_target(true).init();
}
