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
}

#[derive(clap::Args)]
struct NetOpts {
    /// Fichiers en parallèle.
    #[arg(long, short = 'j', default_value_t = 32)]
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
    }
    Ok(())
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
