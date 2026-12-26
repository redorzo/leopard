use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ferrite_core::copy::{ConflictPolicy, LocalCopyJob, run_local_copy};
use ferrite_core::util::{format_duration, format_rate, format_size};
use ferrite_core::{EntryKind, Progress};
use ferrite_net::store::{self, KnownServers};
use ferrite_net::transfer::{self, TransferOptions};
use ferrite_net::{Client, Compression, ConnectError, Link};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "ferrite", version, about = "Ferrite — fichiers locaux et distants, en très rapide")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Se connecte à un serveur (lien d'invitation ou hôte) et mémorise son empreinte.
    Connect { link: String },
    /// Liste un dossier distant : ferrite://hôte/partage/chemin
    Ls { url: String },
    /// Télécharge des fichiers/dossiers distants.
    Get {
        url: String,
        #[arg(default_value = ".")]
        dest: PathBuf,
        #[command(flatten)]
        opts: NetOpts,
    },
    /// Envoie des fichiers/dossiers locaux : ferrite put a.txt dossier/ ferrite://hôte/partage/dest
    Put {
        #[arg(required = true, num_args = 2..)]
        args: Vec<String>,
        #[command(flatten)]
        opts: NetOpts,
    },
    /// Supprime un élément distant.
    Rm { url: String },
    /// Crée un dossier distant.
    Mkdir { url: String },
    /// Copie locale ultra-rapide (clonage APFS, parallèle).
    Cp {
        #[arg(required = true, num_args = 2..)]
        args: Vec<PathBuf>,
        #[arg(long, default_value_t = 8)]
        threads: usize,
        #[arg(long = "move")]
        move_items: bool,
    },
    /// Affiche la clé publique de cet appareil.
    Key,
    /// Compare la vitesse de listing (getattrlistbulk vs readdir+lstat).
    BenchList {
        dir: PathBuf,
        #[arg(long, default_value_t = 5)]
        runs: u32,
    },
    /// Mesure les miniatures d'un dossier distant : génération (1er passage) puis cache.
    BenchThumbs {
        url: String,
        /// Côté maximal demandé, en pixels.
        #[arg(long, default_value_t = 256)]
        max: u32,
        /// Miniatures demandées en parallèle (l'app Photos en demande 8).
        #[arg(long, short = 'j', default_value_t = 8)]
        parallel: usize,
        /// Dossier où enregistrer les miniatures reçues (pour les examiner).
        #[arg(long)]
        save: Option<PathBuf>,
        /// Mesure seulement la liste des médias (pas de miniatures).
        #[arg(long)]
        list_only: bool,
    },
}

#[derive(clap::Args)]
struct NetOpts {
    /// Petits fichiers en parallèle (les gros fichiers en ont 8 au plus).
    #[arg(long, short = 'j', default_value_t = 128)]
    parallel: usize,
    /// Compression : auto, on, off.
    #[arg(long, default_value = "auto")]
    compress: String,
    /// Remplacer les fichiers existants (par défaut : ignorer les identiques, garder les deux sinon).
    #[arg(long)]
    replace: bool,
}

impl NetOpts {
    fn to_options(&self) -> Result<TransferOptions> {
        Ok(TransferOptions {
            parallel: self.parallel,
            compression: match self.compress.as_str() {
                "auto" => Compression::Auto,
                "on" => Compression::On,
                "off" => Compression::Off,
                c => bail!("compression inconnue : {c}"),
            },
            conflict: if self.replace { ConflictPolicy::Replace } else { ConflictPolicy::SmartKeepBoth },
            resume: true,
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Connect { link } => {
            let link = Link::parse(&link)?;
            let c = open(&link).await?;
            println!("✔ Connecté à {} en tant que « {} » ({} ms)", c.host, c.user, c.rtt().as_millis());
            for s in &c.shares {
                println!("  {}{}", s.name, if s.writable { "" } else { "  (lecture seule)" });
            }
            c.close();
        }
        Cmd::Ls { url } => {
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            let mut entries = c.list(&share, &link.path).await?;
            entries.sort_by(|a, b| b.is_dir().cmp(&a.is_dir()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            for e in entries {
                let size = if e.kind == EntryKind::Dir { "—".to_string() } else { format_size(e.size) };
                println!("{:>10}  {}{}", size, e.name, if e.is_dir() { "/" } else { "" });
            }
            c.close();
        }
        Cmd::Get { url, dest, opts } => {
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            let p = Arc::new(Progress::new());
            let job = transfer::download(c.clone(), share, vec![link.path.clone()], dest, opts.to_options()?, false, p.clone());
            run_with_progress(job, &p).await?;
            print_stats(&c);
            c.close();
        }
        Cmd::Put { mut args, opts } => {
            let url = args.pop().unwrap();
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            let items: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
            let p = Arc::new(Progress::new());
            let job = transfer::upload(c.clone(), items, share, link.path.clone(), opts.to_options()?, false, p.clone());
            run_with_progress(job, &p).await?;
            print_stats(&c);
            c.close();
        }
        Cmd::Rm { url } => {
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            c.remove(&share, &link.path).await?;
            c.close();
        }
        Cmd::Mkdir { url } => {
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            c.mkdir(&share, &link.path).await?;
            c.close();
        }
        Cmd::Cp { mut args, threads, move_items } => {
            let dest_dir = args.pop().unwrap();
            let job = LocalCopyJob { sources: args, dest_dir, move_items, policy: ConflictPolicy::SmartKeepBoth, threads };
            let p = Arc::new(Progress::new());
            let p2 = p.clone();
            let task = async move { tokio::task::spawn_blocking(move || run_local_copy(&job, &p2)).await? };
            run_with_progress(task, &p).await?;
        }
        Cmd::Key => {
            println!("{}", store::identity()?.public_key_string());
        }
        Cmd::BenchList { dir, runs } => bench_list(&dir, runs)?,
        Cmd::BenchThumbs { url, max, parallel, save, list_only } => {
            let (link, share) = remote(&url)?;
            let c = open(&link).await?;
            bench_thumbs(&c, &share, &link.path, max, if list_only { 0 } else { parallel }, save).await?;
            c.close();
        }
    }
    Ok(())
}

async fn bench_thumbs(c: &Arc<Client>, share: &str, path: &str, max: u32, parallel: usize, save: Option<PathBuf>) -> Result<()> {
    let t = Instant::now();
    let items = c.media(share, path).await?;
    println!("{} médias listés en {}", items.len(), ms(t.elapsed()));
    if parallel == 0 {
        return Ok(());
    }
    if let Some(d) = &save {
        std::fs::create_dir_all(d)?;
    }
    for pass in ["1er passage (génération)", "2e passage (cache)"] {
        let sem = Arc::new(tokio::sync::Semaphore::new(parallel));
        let start = Instant::now();
        let mut set = tokio::task::JoinSet::new();
        for (i, it) in items.iter().enumerate() {
            let permit = sem.clone().acquire_owned().await?;
            let (c, share, p, save) = (c.clone(), share.to_string(), it.path.clone(), save.clone());
            let base = if path.is_empty() { p.clone() } else { format!("{}/{p}", path.trim_end_matches('/')) };
            set.spawn(async move {
                let _permit = permit;
                let t = Instant::now();
                let r = c.thumbnail(&share, &base, max).await;
                let dt = t.elapsed();
                if let (Ok((_, bytes)), Some(d)) = (&r, &save) {
                    let _ = std::fs::write(d.join(format!("{i:04}-{}.jpg", p.replace('/', "_"))), bytes);
                }
                let ext = p.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                (ext, dt, r.map(|(_, b)| b.len()).map_err(|e| format!("{p} : {e:#}")))
            });
        }
        let mut lat = Vec::new();
        let (mut bytes, mut errors) = (0usize, Vec::new());
        // Par type de fichier : latences des réussites, nombre d'échecs.
        let mut by_ext: std::collections::BTreeMap<String, (Vec<Duration>, usize)> = Default::default();
        while let Some(r) = set.join_next().await {
            let (ext, dt, res) = r?;
            let e = by_ext.entry(ext).or_default();
            match res {
                Ok(n) => {
                    lat.push(dt);
                    e.0.push(dt);
                    bytes += n;
                }
                Err(err) => {
                    e.1 += 1;
                    errors.push(err);
                }
            }
        }
        let total = start.elapsed();
        lat.sort();
        let pct = |q: f64| lat.get(((lat.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or_default();
        println!(
            "{pass} : {} miniatures en {} ({:.0}/s), {} en moyenne, latence médiane {} / 95 % {}",
            lat.len(),
            ms(total),
            lat.len() as f64 / total.as_secs_f64().max(1e-9),
            format_size(bytes as u64 / lat.len().max(1) as u64),
            ms(pct(0.5)),
            ms(pct(0.95)),
        );
        for (ext, (l, failed)) in by_ext.iter_mut() {
            l.sort();
            let p50 = l.get(l.len().saturating_sub(1) / 2).copied().unwrap_or_default();
            let p95 = l.get(((l.len() as f64 - 1.0) * 0.95).round().max(0.0) as usize).copied().unwrap_or_default();
            println!("    {ext:>5} : {:>6} ok, {failed:>4} échecs, médiane {:>8}, 95 % {:>8}", l.len(), ms(p50), ms(p95));
        }
        for e in errors.iter().take(5) {
            eprintln!("  ✘ {e}");
        }
    }
    Ok(())
}

/// Durée lisible à la milliseconde près.
fn ms(d: Duration) -> String {
    if d.as_secs_f64() >= 1.0 { format!("{:.2} s", d.as_secs_f64()) } else { format!("{} ms", d.as_millis()) }
}

fn remote(url: &str) -> Result<(Link, String)> {
    let link = Link::parse(url)?;
    let share = link.share.clone().context("URL attendue : ferrite://hôte/partage/chemin")?;
    Ok((link, share))
}

/// Connexion avec épinglage de l'empreinte (TOFU interactif, comme SSH).
async fn open(link: &Link) -> Result<Arc<Client>> {
    let id = store::identity()?;
    let mut known = KnownServers::load();
    // Jamais l'empreinte du lien avant celle déjà épinglée (lien forgé).
    let mut expected = known.expected_for(link, None);
    loop {
        match Client::connect(&link.host, expected, &id, link.invite.as_deref(), &store::device_name()).await {
            Ok(c) => {
                if known.get(&link.host) != Some(c.fingerprint) {
                    known.set(&link.host, c.fingerprint)?;
                }
                return Ok(Arc::new(c));
            }
            Err(ConnectError::UnknownServer(fp)) if expected.is_none() => {
                eprintln!("Serveur inconnu : {}", link.host);
                eprintln!("  Empreinte : {fp}");
                eprintln!("              {}", fp.short());
                eprintln!("Comparez-la avec `ferrite-server fingerprint` sur le serveur.");
                eprint!("Lui faire confiance ? [o/N] ");
                std::io::stderr().flush()?;
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                if !matches!(line.trim(), "o" | "O" | "oui" | "y" | "yes") {
                    bail!("connexion annulée");
                }
                expected = Some(fp);
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// `FERRITE_STATS=1` : statistiques QUIC détaillées après un transfert (diagnostic).
fn print_stats(c: &Client) {
    let saved = c.delta_saved();
    if saved > 0 {
        println!("Transfert différentiel : {} déjà présents de l'autre côté, non renvoyés.", format_size(saved));
    }
    if c.reconnects() > 0 {
        println!("Serveur injoignable en cours de route : {} reconnexion(s) automatique(s), copie reprise.", c.reconnects());
    }
    if c.restarted_files() > 0 {
        println!("{} fichier(s) repris depuis zéro (partiel inutilisable).", c.restarted_files());
    }
    if std::env::var_os("FERRITE_STATS").is_some() {
        eprintln!("{:#?}", c.stats());
    }
}

async fn run_with_progress(job: impl std::future::Future<Output = Result<()>>, p: &Arc<Progress>) -> Result<()> {
    let start = Instant::now();
    let p2 = p.clone();
    let printer = tokio::spawn(async move {
        let mut last = (Instant::now(), 0u64);
        let mut rate = 0.0f64;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let done = p2.done_bytes.load(Relaxed);
            let total = p2.total_bytes.load(Relaxed).max(1);
            let dt = last.0.elapsed().as_secs_f64();
            let inst = (done.saturating_sub(last.1)) as f64 / dt.max(1e-3);
            rate = if rate == 0.0 { inst } else { rate * 0.7 + inst * 0.3 };
            last = (Instant::now(), done);
            let eta = (total.saturating_sub(done)) as f64 / rate.max(1.0);
            eprint!(
                "\r\x1b[2K{:>5.1}%  {} / {}  {}  {}/{} fichiers  reste {}",
                done as f64 * 100.0 / total as f64,
                format_size(done),
                format_size(total),
                format_rate(rate),
                p2.done_files.load(Relaxed),
                p2.total_files.load(Relaxed),
                format_duration(eta)
            );
        }
    });
    // Ctrl-C : annulation propre (les partiels restent pour une reprise) ;
    // un second Ctrl-C quitte tout de suite.
    tokio::pin!(job);
    let res = tokio::select! {
        r = &mut job => r,
        _ = tokio::signal::ctrl_c() => {
            p.cancel();
            eprintln!("\r\x1b[2KAnnulation… (Ctrl-C à nouveau pour quitter immédiatement)");
            tokio::select! {
                r = &mut job => r,
                _ = tokio::signal::ctrl_c() => std::process::exit(130),
            }
        }
    };
    printer.abort();
    let secs = start.elapsed().as_secs_f64();
    let bytes = p.done_bytes.load(Relaxed);
    let errors = p.errors();
    let failed = res.is_err() || !errors.is_empty() || p.is_cancelled();
    eprintln!(
        "\r\x1b[2K{} {} fichiers, {} en {} ({} en moyenne){}",
        if failed { "✘" } else { "✔" },
        p.done_files.load(Relaxed),
        format_size(bytes),
        format_duration(secs),
        format_rate(bytes as f64 / secs.max(1e-3)),
        match p.skipped_files.load(Relaxed) {
            0 => String::new(),
            n => format!(", {n} identiques ignorés"),
        }
    );
    for e in errors.iter().take(20) {
        eprintln!("  ✘ {e}");
    }
    if errors.len() > 20 {
        eprintln!("  … et {} autres erreurs", errors.len() - 20);
    }
    // Code de sortie non nul dès qu'un fichier a échoué : `ferrite cp a b && rm -rf a`
    // ne doit jamais supprimer une source mal copiée.
    if let Err(e) = res {
        let msg = format!("{e:#}");
        if !errors.contains(&msg) {
            eprintln!("  ✘ {msg}");
        }
    }
    if p.is_cancelled() {
        bail!("transfert annulé");
    }
    if failed {
        bail!("{} erreur(s) pendant le transfert", errors.len().max(1));
    }
    Ok(())
}

fn bench_list(dir: &std::path::Path, runs: u32) -> Result<()> {
    let mut best = (f64::MAX, f64::MAX);
    let mut n = 0;
    for _ in 0..runs {
        let t = Instant::now();
        n = ferrite_core::list::list_dir(dir)?.len();
        best.0 = best.0.min(t.elapsed().as_secs_f64());
        let t = Instant::now();
        // readdir + lstat séquentiels : ce que font `ls -l` et la plupart des explorateurs.
        let mut m = 0;
        for de in std::fs::read_dir(dir)? {
            let de = de?;
            let _ = std::fs::symlink_metadata(de.path())?;
            m += 1;
        }
        std::hint::black_box(m);
        best.1 = best.1.min(t.elapsed().as_secs_f64());
    }
    println!("{n} entrées dans {}", dir.display());
    println!("  getattrlistbulk (Ferrite) : {:>8.2} ms", best.0 * 1000.0);
    println!("  readdir + lstat          : {:>8.2} ms", best.1 * 1000.0);
    println!("  → {:.1}× plus rapide", best.1 / best.0.max(1e-9));
    Ok(())
}
